//! db 打开 + 内嵌迁移（版本 = PRAGMA user_version）+ 迁移前热备。

use std::fs;
use std::path::Path;

use rusqlite::{Connection, Result};

/// 当前 schema 版本（内嵌迁移列表的终点）。
pub const SCHEMA_VERSION: i64 = 5;

const MIG_1: &str = include_str!("migrations/001_init.sql");
const MIG_2: &str = include_str!("migrations/002_p1.sql");
const MIG_3: &str = include_str!("migrations/003_p2.sql");
const MIG_4: &str = include_str!("migrations/004_p3.sql");
const MIG_5: &str = include_str!("migrations/005_p4.sql");

/// 内嵌迁移列表：(目标版本号, SQL)，必须按版本升序。
const MIGRATIONS: &[(&str, &str)] =
    &[("1", MIG_1), ("2", MIG_2), ("3", MIG_3), ("4", MIG_4), ("5", MIG_5)];

/// 读库 schema 版本（PRAGMA user_version）。
pub fn user_version(conn: &Connection) -> Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

/// 迁移前热备：库文件已存在、user_version < SCHEMA_VERSION 且 sqlite_master 中有
/// 任何表 → 在任何写入之前复制到 `<stem>.bak-pre1`。保护对象=一切待升级的既有库，
/// **含 ver=0 的陌生库**（终审裁定 15bcdf5/DECISIONS：`0<` 系控制者笔误已纠正）。
/// 垃圾文件在第一条 PRAGMA 查询即报错上抛（Connection::open 是惰性的）。
fn hot_backup_if_upgrade_pending(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let conn = Connection::open(path)?;
    let ver = user_version(&conn)?;
    let tables: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
        [],
        |r| r.get(0),
    )?;
    let need_backup = ver < SCHEMA_VERSION && tables > 0;
    // P3-3 热备时序：崩溃残留 -wal 中的已提交页不在主 db 文件里——copy 前 TRUNCATE
    // checkpoint 折回，快照才完整。错误吞掉继续 copy：非 WAL/只读文件系统下 checkpoint
    // 报错不应阻断备份路径本身（=旧行为，防御语义 DECISIONS P3-3）。
    if need_backup {
        let _ = conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
    }
    drop(conn); // 备份与后续写入之前释放临时连接
    if need_backup {
        // rusqlite 0.32 无 From<std::io::Error>，手工映射为 SQLITE_IOERR 失败。
        fs::copy(path, path.with_extension("bak-pre1")).map_err(|e| {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
                Some(format!("pre-migration backup copy failed: {e}")),
            )
        })?;
    }
    Ok(())
}

/// 应用单条迁移：一条迁移 = 一个事务，**user_version 推进同 tx 原子提交**
/// （P3-3：断电不再能造出"SQL 已落但版本未进"的坏状态——重跑非幂等迁移即红）。
/// user_version 写在事务内可回滚=SQLite 保证；半途失败 → drop 自动 ROLLBACK，
/// 零半成品残留。失败上抛。
fn apply_migration(conn: &Connection, sql: &str, to: i64) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(sql)?;
    tx.execute_batch(&format!("PRAGMA user_version={to}"))?;
    tx.commit()?;
    Ok(())
}

/// 迁移主循环：按列表版本序，对 user_version < 目标版本 的每条迁移
/// 逐条 apply_migration（版本推进已在迁移事务内，无后置 pragma）。
fn migrate_with(conn: &Connection, list: &[(&'static str, &'static str)]) -> Result<()> {
    for (to, sql) in list {
        let to: i64 = to.parse().map_err(|_| {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISUSE),
                Some(format!("invalid migration version {to:?}")),
            )
        })?;
        if user_version(conn)? < to {
            apply_migration(conn, sql, to)?;
        }
    }
    Ok(())
}

/// 内嵌迁移：v0 → SCHEMA_VERSION，逐条事务化。
fn migrate(conn: &Connection) -> Result<()> {
    migrate_with(conn, MIGRATIONS)
}

/// 测试钩子：以注入的迁移列表跑主循环（红测试验证半途失败回滚）。
#[cfg(test)]
pub(crate) fn migrate_for_test(
    conn: &Connection,
    list: &[(&'static str, &'static str)],
) -> Result<()> {
    migrate_with(conn, list)
}

/// 打开（或创建）数据库：迁移前热备 → WAL + foreign_keys → 迁移。
pub fn open(path: &Path) -> Result<Connection> {
    hot_backup_if_upgrade_pending(path)?;
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&conn)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp() -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("db.sqlite");
        (d, p)
    }
    #[test]
    fn fresh_db_migrates_to_schema_version_and_reopen_is_idempotent() {
        let (_d, p) = tmp();
        let conn = open(&p).unwrap();
        assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION);
        drop(conn);
        let conn2 = open(&p).unwrap();
        assert_eq!(user_version(&conn2).unwrap(), SCHEMA_VERSION);
    }
    #[test]
    fn corrupt_db_fails_loudly() {
        let (_d, p) = tmp();
        std::fs::write(&p, b"not a sqlite file at all").unwrap();
        assert!(open(&p).is_err());
    }
    #[test]
    fn legacy_v0_db_migrated_with_backup() {
        // 控制者裁定（终审语义）：热备保护对象=一切待升级的既有库，
        // 与版本号无关——ver=0 陌生库同样先 .bak-pre1 再迁移。
        let (_d, p) = tmp();
        {   // 伪造一个"存在但未经迁移"的旧库（user_version=0 且有表）
            let c = rusqlite::Connection::open(&p).unwrap();
            c.execute_batch("CREATE TABLE legacy(x); INSERT INTO legacy VALUES(1);").unwrap();
        }
        let conn = open(&p).unwrap();
        assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION);
        let legacy: i64 = conn
            .query_row("SELECT COUNT(*) FROM legacy WHERE x=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(legacy, 1, "迁移不得动旧表数据");
        assert!(
            p.with_extension("bak-pre1").exists(),
            "ver=0 陌生库必须热备后才迁移"
        );
    }
    #[test]
    fn migration_failure_leaves_no_partial_state() {
        // 终审 Minor②：一条迁移=一个事务，半途失败零残留。
        let conn = Connection::open_in_memory().unwrap();
        migrate_for_test(&conn, &[("1", MIG_1)]).unwrap();
        assert_eq!(user_version(&conn).unwrap(), 1);
        let r = migrate_for_test(&conn, &[("2", "CREATE TABLE t1(a); THIS IS BROKEN;")]);
        assert!(r.is_err(), "坏迁移必须上抛");
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='t1'",
            [],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(n, 0, "半途失败的事务应整体回滚，不得残留 t1");
        assert_eq!(user_version(&conn).unwrap(), 1, "失败迁移不得推进 user_version");
    }
    #[test]
    fn pragma_in_tx_failed_migration_rolls_back_all_committed_migrations_keep_data() {
        // P3-3 回归钉死（行为面修复前后皆绿，防后续回归）：注入迁移 1 成功、迁移 2 半途
        // 失败 → 失败迁移原子无残留（t2 不存在、ver 不进 2），已提交的迁移 1 数据保留、
        // ver==1。崩溃窗口（commit~pragma_update）本身由 SQLite tx 原子性消除——不合成
        // kill 级测试（裁定 DECISIONS P3-3：测试复杂度>收益，单实例纪律在案）。
        let conn = Connection::open_in_memory().unwrap();
        let r = migrate_for_test(
            &conn,
            &[
                ("1", "CREATE TABLE t1(x); INSERT INTO t1 VALUES(1)"),
                ("2", "CREATE TABLE t2(x); SELECT no_such_fn()"),
            ],
        );
        assert!(r.is_err(), "坏迁移必须上抛");
        assert_eq!(user_version(&conn).unwrap(), 1, "失败迁移不推进版本，成功迁移 1 已推进");
        let n1: i64 = conn.query_row("SELECT COUNT(*) FROM t1", [], |r| r.get(0)).unwrap();
        assert_eq!(n1, 1, "已提交迁移 1 的数据须在场");
        let n2: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='t2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
        assert_eq!(n2, 0, "失败迁移的事务应整体回滚，不得残留 t2");
    }
    #[test]
    fn open_migrates_v1_db_to_v2_with_backup() {
        let (_d, p) = tmp();
        {   // 手工建 v1 库（001 已灌、user_version=1）
            let c = Connection::open(&p).unwrap();
            migrate_for_test(&c, &[("1", MIG_1)]).unwrap();
        }
        let conn = open(&p).unwrap();
        // P2-2 版本推进：open 一路迁到 SCHEMA_VERSION，断言只用常量防硬编码漂移。
        assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION);
        for t in ["leases", "audit", "resources", "webhook_outbox", "progress"] {
            let n: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [t],
                |r| r.get(0),
            ).unwrap();
            assert_eq!(n, 1, "002 表 {t} 应存在");
        }
        assert!(p.with_extension("bak-pre1").exists(), "v1→v2 升级前应热备");
    }
    #[test]
    fn open_migrates_v3_db_to_v4_with_windows_table() {
        // P3-1（004）：001→004 逐级迁移后 windows 表实存；热备面回归=ver<SV 判定
        // 不变，v3 库升 v4 仍触发 .bak-pre1。
        let (_d, p) = tmp();
        {   // 手工建 v3 库（001..003 已灌、user_version=3）
            let c = Connection::open(&p).unwrap();
            migrate_for_test(&c, &[("1", MIG_1), ("2", MIG_2), ("3", MIG_3)]).unwrap();
        }
        let conn = open(&p).unwrap();
        assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION);
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='windows'",
            [],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(n, 1, "004 迁移后 windows 表应实存");
        let pk: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('windows') WHERE pk > 0",
            [],
            |r| r.get(0),
        ).unwrap();
        assert_eq!(pk, 2, "windows 主键应为 (group_id,name) 复合两列");
        assert!(p.with_extension("bak-pre1").exists(), "v3→v4 升级前应热备（热备面回归）");
    }
}
