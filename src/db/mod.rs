//! db 打开 + 内嵌迁移（版本 = PRAGMA user_version）+ 迁移前热备。

use std::fs;
use std::path::Path;

use rusqlite::{Connection, Result};

const MIG_1: &str = include_str!("migrations/001_init.sql");

/// 读库 schema 版本（PRAGMA user_version）。
pub fn user_version(conn: &Connection) -> Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

/// 迁移前热备：库文件已存在、user_version=0 且 sqlite_master 中有任何表
/// （即"存在但未经本迁移体系的旧库"）→ 在任何写入之前复制到 `<path>.bak-pre1`。
/// 垃圾文件在第一条 PRAGMA 查询即报错上抛（Connection::open 是惰性的）。
fn hot_backup_if_unmigrated(path: &Path) -> Result<()> {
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
    drop(conn); // 备份与后续写入之前释放临时连接
    if ver == 0 && tables > 0 {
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

/// 内嵌迁移：v0 → v1 执行 001_init.sql 并写 user_version=1；>=1 时 no-op。
fn migrate(conn: &Connection) -> Result<()> {
    if user_version(conn)? == 0 {
        conn.execute_batch(MIG_1)?;
        conn.pragma_update(None, "user_version", 1)?;
    }
    Ok(())
}

/// 打开（或创建）数据库：迁移前热备 → WAL + foreign_keys → 迁移。
pub fn open(path: &Path) -> Result<Connection> {
    hot_backup_if_unmigrated(path)?;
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
    fn fresh_db_migrates_to_v1_and_reopen_is_idempotent() {
        let (_d, p) = tmp();
        let conn = open(&p).unwrap();
        assert_eq!(user_version(&conn).unwrap(), 1);
        drop(conn);
        let conn2 = open(&p).unwrap();
        assert_eq!(user_version(&conn2).unwrap(), 1);
    }
    #[test]
    fn corrupt_db_fails_loudly() {
        let (_d, p) = tmp();
        std::fs::write(&p, b"not a sqlite file at all").unwrap();
        assert!(open(&p).is_err());
    }
    #[test]
    fn backup_created_before_first_migrate() {
        let (_d, p) = tmp();
        {   // 伪造一个"存在但未经迁移"的旧库（user_version=0 且有表）
            let c = rusqlite::Connection::open(&p).unwrap();
            c.execute_batch("CREATE TABLE legacy(x); INSERT INTO legacy VALUES(1);").unwrap();
        }
        let conn = open(&p).unwrap();
        assert_eq!(user_version(&conn).unwrap(), 1);
        assert!(p.with_extension("bak-pre1").exists(), "迁移前应自动生成 .bak-pre1 热备");
    }
}
