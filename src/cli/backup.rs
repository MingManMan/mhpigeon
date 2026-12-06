//! backup/restore 子命令：纯文件操作零 HTTP（单实例纪律——活库先停 serve，help 注明）。
//! 快照一致性=copy 前 wal_checkpoint(TRUNCATE)；checkpoint 失败吞掉继续（非 WAL/只读
//! 文件系统下报错不应阻断备份路径本身=旧行为，防御语义 DECISIONS P3-3）。

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

/// 文件名尾缀拼接（`X-wal` 形态）——with_extension 会替换既有扩展名，不可用。
fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// rw 连接 → wal_checkpoint(TRUNCATE) 把 -wal 中已提交页折回主 db → close 释放连接。
/// 打开失败/checkpoint 失败均吞掉继续 copy（同 db::hot_backup 的防御语义）。
fn checkpoint_before_copy(db: &Path) {
    if let Ok(conn) = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE) {
        let _ = conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
        drop(conn); // copy 之前必须释放（单实例纪律）
    }
}

/// `backup --db X --out Y [--force]`：X→Y 快照副本。返回 exit code（0=成功）。
pub fn cmd_backup(db: &Path, out: &Path, force: bool) -> i32 {
    if !db.exists() {
        eprintln!("error: no database at {}", db.display());
        return 1;
    }
    if out.exists() && !force {
        eprintln!(
            "error: {} already exists (use --force to overwrite)",
            out.display()
        );
        return 1;
    }
    checkpoint_before_copy(db);
    match fs::copy(db, out) {
        Ok(n) => {
            println!("backed up {} ({n} bytes) -> {}", db.display(), out.display());
            0
        }
        Err(e) => {
            eprintln!("error: backup copy failed: {e}");
            1
        }
    }
}

/// `restore --db Y --into X [--force]`：Y→X，`<Y>-wal` 存在且非空则连带复制到 `<X>-wal`
/// （防御"备份自活库现场"；checkpoint 后的标准备份无 wal——空/无则不管，DECISIONS P3-3）。
/// 完成后对 X 跑 doctor 检查路径（复用 run_cli，非子进程），fail 时 exit 1 绝不静默。
pub fn cmd_restore(src: &Path, into: &Path, force: bool) -> i32 {
    if !src.exists() {
        eprintln!("error: no backup file at {}", src.display());
        return 1;
    }
    if into.exists() && !force {
        eprintln!(
            "error: {} already exists (use --force to overwrite)",
            into.display()
        );
        return 1;
    }
    let n = match fs::copy(src, into) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("error: restore copy failed: {e}");
            return 1;
        }
    };
    let src_wal = with_suffix(src, "-wal");
    if src_wal.metadata().map(|m| m.len() > 0).unwrap_or(false) {
        if let Err(e) = fs::copy(&src_wal, with_suffix(into, "-wal")) {
            eprintln!("error: wal sidecar copy failed: {e}");
            return 1;
        }
    }
    let report = crate::doctor::run_cli(into);
    if report.all_pass() {
        println!(
            "restored {} ({n} bytes) -> {} doctor: ok",
            src.display(),
            into.display()
        );
        return 0;
    }
    let fails: Vec<String> = report
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| format!("{}={}", c.name, c.detail.replace(['\n', '\r'], " ")))
        .collect();
    println!(
        "restored {} ({n} bytes) -> {} doctor: fail({})",
        src.display(),
        into.display(),
        fails.join("; ")
    );
    1
}
