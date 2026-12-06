//! store 层：纯 SQLite 逻辑（无 HTTP 知识），时间一律注入 Clock。
pub mod audit;
pub mod cleanup;
pub mod groups;
pub mod leases;
pub mod members;
pub mod messages;
pub mod notify;
pub mod progress;
pub mod reads;
pub mod resources;
pub mod windows;

/// 限额出厂默认的回退单一来源（P1-7）。001_init.sql 的 seed 行与这两个 const
/// 必须相等——守卫测试 settings_seed_matches_rust_defaults 钉死，漂移即红；
/// 除 seed/const 外禁止第三处手写这两个数。
pub const DEFAULT_RATE_LIMIT_PER_MIN: i64 = 60;
pub const DEFAULT_MESSAGE_MAX_BYTES: i64 = 65536;

/// online 窗缺键回退默认（P2-5：settings.online_window_s 动态化，无 seed 行——
/// 缺键回退即出厂语义，与 webhook_allow_private 的 "1" 回退同裁定）。
pub const DEFAULT_ONLINE_WINDOW_S: i64 = 90;

/// 读 settings 表整数值；缺键/不可解析 → 回退传入默认（终审 Minor⑪ 钉死为行为：
/// 限额键缺键回 0=服务自杀式拒收，不允许 0 吞异常）。
pub(crate) fn setting_i64(conn: &rusqlite::Connection, key: &str, default: i64) -> i64 {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| v.parse().ok())
    .unwrap_or(default)
}

/// settings UPSERT（P1-7：PATCH 限额写入）。主键=key（001 定义），value 存字符串
/// （与 seed/admin_token 同形制）；ON CONFLICT 覆盖旧值。
pub(crate) fn set_setting_i64(
    conn: &rusqlite::Connection,
    key: &str,
    value: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings(key, value) VALUES(?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value.to_string()],
    )?;
    Ok(())
}

/// 读 settings 表字符串值；键不存在返回 None（P1-5：admin_token 探测）。
/// INV12：admin_token 经此读的明文仅供 require_admin 比对，禁入任何响应/审计面。
pub(crate) fn setting_str(conn: &rusqlite::Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
}

/// settings UPSERT 字符串版（P2-6.5：admin_token 写入站点，与 set_setting_i64 同 SQL 形制）。
pub(crate) fn set_setting_str(
    conn: &rusqlite::Connection,
    key: &str,
    value: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings(key, value) VALUES(?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )?;
    Ok(())
}

/// 删键（P2-6.5：admin_token 清除站点）。清除=DELETE 而非写空值——空值行会被
/// 无 Authorization 头的请求（Bearer 缺省 ""）在 constant_time_eq 处穿透（INV12 站点）。
pub(crate) fn delete_setting(conn: &rusqlite::Connection, key: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM settings WHERE key = ?1", [key])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setting_reads_known_key_and_miss_is_default() {
        let d = tempfile::tempdir().unwrap();
        let c = crate::db::open(&d.path().join("t.sqlite")).unwrap();
        assert_eq!(setting_i64(&c, "message_max_bytes", -1), 65536, "已知键压过默认");
        assert_eq!(setting_i64(&c, "no_such_key", 42), 42, "缺键→回退默认（不再是 0 吞异常）");
        assert_eq!(setting_str(&c, "message_max_bytes").as_deref(), Some("65536"));
        assert_eq!(setting_str(&c, "no_such_key"), None);
        // UPSERT：已有键覆盖、缺键插入，读回即新值
        set_setting_i64(&c, "rate_limit_per_min", 7).unwrap();
        assert_eq!(setting_i64(&c, "rate_limit_per_min", -1), 7);
        set_setting_i64(&c, "brand_new_key", 9).unwrap();
        assert_eq!(setting_i64(&c, "brand_new_key", -1), 9);
        assert_eq!(setting_str(&c, "brand_new_key").as_deref(), Some("9"));
        // P2-6.5：字符串 UPSERT 覆盖 + DELETE 清除回 None（admin_token 生命周期）。
        set_setting_str(&c, "admin_token", "abc123def456ghij").unwrap();
        assert_eq!(setting_str(&c, "admin_token").as_deref(), Some("abc123def456ghij"));
        set_setting_str(&c, "admin_token", "second-value-ok!!").unwrap();
        assert_eq!(setting_str(&c, "admin_token").as_deref(), Some("second-value-ok!!"));
        delete_setting(&c, "admin_token").unwrap();
        assert_eq!(setting_str(&c, "admin_token"), None, "清除=行不存在");
        delete_setting(&c, "admin_token").unwrap(); // 幂等：再删 0 行不报错
    }

    #[test]
    fn settings_seed_matches_rust_defaults() {
        // 单一来源守卫：001 seed 行与 Rust 回退 const 必须逐键相等——两处手写值一漂移即红。
        let d = tempfile::tempdir().unwrap();
        let c = crate::db::open(&d.path().join("t.sqlite")).unwrap();
        assert_eq!(
            setting_i64(&c, "rate_limit_per_min", -1),
            DEFAULT_RATE_LIMIT_PER_MIN,
            "seed 的 rate_limit_per_min 必须等于 Rust const"
        );
        assert_eq!(
            setting_i64(&c, "message_max_bytes", -1),
            DEFAULT_MESSAGE_MAX_BYTES,
            "seed 的 message_max_bytes 必须等于 Rust const"
        );
    }
}
