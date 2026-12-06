//! store 层：纯 SQLite 逻辑（无 HTTP 知识），时间一律注入 Clock。
pub mod groups;
pub mod members;

/// 读 settings 表整数值；键不存在返回 0。
/// 本任务仅测试在用；http/后续 store 任务接入前对 lib 目标暂为未用。
#[allow(dead_code)]
pub(crate) fn setting_i64(conn: &rusqlite::Connection, key: &str) -> i64 {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| v.parse().ok())
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setting_reads_known_key_and_miss_is_zero() {
        let d = tempfile::tempdir().unwrap();
        let c = crate::db::open(&d.path().join("t.sqlite")).unwrap();
        assert_eq!(setting_i64(&c, "message_max_bytes"), 65536);
        assert_eq!(setting_i64(&c, "no_such_key"), 0);
    }
}
