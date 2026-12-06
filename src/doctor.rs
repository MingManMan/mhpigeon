//! doctor 离线体检（R4-M3：结构化输出，AI 可自助排障）。
//! 5 项检查：integrity_check / schema_current / tables_present / settings_seeded / leases_live。
//! 打开库失败时 run_cli 兜底为单条 db_openable 失败报告（不 panic）。

use rusqlite::Connection;
use serde::Serialize;

/// 迁移 001..005 应建的真实表（sqlite_sequence 为 AUTOINCREMENT 系统表，不计）。
const EXPECTED_TABLES: [&str; 10] = [
    "groups", "members", "messages", "cursors", "settings", "leases", "audit", "resources",
    "windows", "msg_reads",
];
/// 迁移 001 随表种入的已知设置键。
const EXPECTED_SETTINGS: [&str; 3] =
    ["message_max_bytes", "rate_limit_per_min", "retention_days"];

#[derive(Debug, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

#[derive(Serialize)]
pub struct DoctorReport {
    pub all_pass: bool,
    pub checks: Vec<Check>,
}

impl DoctorReport {
    pub fn all_pass(&self) -> bool {
        self.checks.iter().all(|c| c.ok)
    }
}

fn new_report(checks: Vec<Check>) -> DoctorReport {
    let all_pass = checks.iter().all(|c| c.ok);
    DoctorReport { all_pass, checks }
}

/// 对已打开的连接跑 5 项检查：integrity_check / schema_current / tables_present /
/// settings_seeded / leases_live。时间一律走注入 Clock（红线 3）。
pub fn run_checks(conn: &Connection, clock: &dyn crate::clock::Clock) -> DoctorReport {
    let mut checks: Vec<Check> = Vec::new();

    // 1) PRAGMA integrity_check：首行应为 "ok"。
    let (ok, detail) = match conn.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)) {
        Ok(s) => (s == "ok", s),
        Err(e) => (false, e.to_string()),
    };
    checks.push(Check { name: "integrity_check", ok, detail });

    // 2) schema 版本：PRAGMA user_version 应为当前 SCHEMA_VERSION。
    let sv = crate::db::SCHEMA_VERSION;
    let (ok, detail) = match crate::db::user_version(conn) {
        Ok(v) if v == sv => (true, format!("user_version={v}")),
        Ok(v) => (false, format!("user_version={v}, expected {sv}")),
        Err(e) => (false, e.to_string()),
    };
    checks.push(Check { name: "schema_current", ok, detail });

    // 3) 10 张真实表全在 sqlite_master（EXPECTED_TABLES）；detail 列出缺失名。
    let mut missing: Vec<&str> = Vec::new();
    let mut query_err: Option<String> = None;
    for t in EXPECTED_TABLES {
        match conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [t],
            |r| r.get::<_, i64>(0),
        ) {
            Ok(n) if n > 0 => {}
            Ok(_) => missing.push(t),
            Err(e) => {
                query_err = Some(e.to_string());
                break;
            }
        }
    }
    let detail = match query_err {
        Some(e) => e,
        None if missing.is_empty() => "all present".to_string(),
        None => format!("missing: {}", missing.join(",")),
    };
    checks.push(Check { name: "tables_present", ok: detail == "all present", detail });

    // 4) 3 个已知设置键齐全；detail 列出缺失键。
    let mut missing: Vec<&str> = Vec::new();
    let mut query_err: Option<String> = None;
    for k in EXPECTED_SETTINGS {
        match conn.query_row("SELECT COUNT(*) FROM settings WHERE key=?1", [k], |r| r.get::<_, i64>(0)) {
            Ok(n) if n > 0 => {}
            Ok(_) => missing.push(k),
            Err(e) => {
                query_err = Some(e.to_string());
                break;
            }
        }
    }
    let detail = match query_err {
        Some(e) => e,
        None if missing.is_empty() => "all seeded".to_string(),
        None => format!("missing: {}", missing.join(",")),
    };
    checks.push(Check { name: "settings_seeded", ok: detail == "all seeded", detail });

    // 5) leases_live：未过期租约数（信息项，恒 ok；表不存在=v1 旧库 → fail 记错误）。
    let (ok, detail) = match conn.query_row(
        "SELECT COUNT(*) FROM leases WHERE expires_at > ?1",
        [clock.now_ms() as i64],
        |r| r.get::<_, i64>(0),
    ) {
        Ok(n) => (true, format!("live_leases={n}")),
        Err(e) => (false, e.to_string()),
    };
    checks.push(Check { name: "leases_live", ok, detail });

    new_report(checks)
}

/// CLI 入口：打开库（失败→单条 db_openable 失败报告，不 panic），成功则跑 run_checks。
pub fn run_cli(db_path: &std::path::Path) -> DoctorReport {
    if !db_path.exists() {
        return new_report(vec![Check {
            name: "db_exists",
            ok: false,
            detail: format!("no database at {}", db_path.display()),
        }]);
    }
    // 只读打开：doctor 承诺零写入——不触发迁移/WAL/热备，缺库不凭空创建。
    match rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(conn) => run_checks(&conn, &crate::clock::SystemClock),
        Err(e) => new_report(vec![Check {
            name: "db_openable",
            ok: false,
            detail: e.to_string(),
        }]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_db_all_pass() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("db.sqlite");
        let conn = crate::db::open(&p).unwrap();
        let report = run_checks(&conn, &crate::clock::MockClock::new(1_000_000));
        assert!(report.all_pass(), "checks={:?}", report.checks);
        assert_eq!(report.checks.len(), 5);
    }
    #[test]
    fn doctor_tables_ten() {
        // F1：v5 库十张真实表（005 增 msg_reads），tables 检查过且基线名录含 msg_reads。
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("db.sqlite");
        let conn = crate::db::open(&p).unwrap();
        let report = run_checks(&conn, &crate::clock::MockClock::new(1_000_000));
        let t = report.checks.iter().find(|c| c.name == "tables_present").unwrap();
        assert!(t.ok, "v5 新库 tables 检查应 ok：{}", t.detail);
        assert_eq!(EXPECTED_TABLES.len(), 10, "doctor 表基线=10 张（005 起含 msg_reads）");
        assert!(EXPECTED_TABLES.contains(&"msg_reads"), "EXPECTED_TABLES 须含 msg_reads");
    }
    #[test]
    fn missing_tables_detected() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("half.sqlite");
        {
            let c = rusqlite::Connection::open(&p).unwrap();
            c.execute_batch("CREATE TABLE groups(id TEXT PRIMARY KEY);").unwrap();
        }
        let conn = rusqlite::Connection::open(&p).unwrap();
        let report = run_checks(&conn, &crate::clock::MockClock::new(1_000_000));
        assert!(!report.all_pass());
        assert!(report.checks.iter().any(|c| c.name == "tables_present" && !c.ok));
    }
    #[test]
    fn run_cli_unopenable_db_is_single_failed_check() {
        // 回归：垃圾文件走 run_cli——不 panic，全检查项失败（只读打开惰性读取头，
        // 错误在各 PRAGMA/查询点显现，报告逐项失败并含 sqlite 错误 detail）。
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("bad.sqlite");
        std::fs::write(&p, b"junk not sqlite").unwrap();
        let report = run_cli(&p);
        assert!(!report.all_pass());
        assert!(report.checks.iter().all(|c| !c.ok), "垃圾库应逐项全失败: {:?}", report.checks);
        assert!(!report.checks[0].detail.is_empty());
    }
    #[test]
    fn doctor_fails_on_missing_file() {
        let d = tempfile::tempdir().unwrap();
        let missing = d.path().join("nope.sqlite");
        let report = run_cli(&missing);
        assert!(!report.all_pass());
        assert!(!missing.exists(), "doctor 不得创建数据库文件");
    }
    #[test]
    fn doctor_reads_existing_db_without_side_effects() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("db.sqlite");
        drop(crate::db::open(&p).unwrap());
        let report = run_cli(&p);
        assert!(report.all_pass(), "checks={:?}", report.checks);
        assert!(!p.with_extension("bak-pre1").exists(), "doctor 只读，不得产生热备写入");
    }
}
