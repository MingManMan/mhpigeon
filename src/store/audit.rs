//! store/audit：全量审计留痕（INV08）。关键动作各落一行 JSON detail，
//! 供人/AI 运维回看"谁在什么时候干了什么"。红线：detail 严禁消息正文——
//! send 事件只记 {"msg_id":N,"to":...,"level":N,"size":N}（size=body 字节数）。

use crate::clock::Clock;
use crate::error::ApiResult;

/// audit 表的 store 层行；detail 为库内 JSON 文本反序列化后的值。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AuditRow {
    pub id: i64,
    pub ts: i64,
    pub gid: String,
    pub member_id: Option<i64>,
    pub action: String,
    pub detail: serde_json::Value,
}

/// action 精确集合（评审逐条核对用；埋点只准引用这里的常量）。
pub mod action {
    pub const GROUP_CREATE: &str = "group_create";
    pub const JOIN: &str = "join";
    pub const SEND: &str = "send";
    pub const ACK: &str = "ack";
    pub const LEASE_ACQUIRE: &str = "lease_acquire";
    pub const LEASE_RELEASE: &str = "lease_release";
    pub const RESOURCE_REGISTER: &str = "resource_register";
    pub const RESOURCE_RELEASE: &str = "resource_release";
    pub const AUDIT_READ: &str = "audit_read";
    pub const SETTING_CHANGE: &str = "setting_change";
    /// P2-2：webhook 注册/注销（detail={"url":u}——url 非消息正文，红线不忌）。
    pub const NOTIFY_SET: &str = "notify_set";
    pub const NOTIFY_CLEAR: &str = "notify_clear";
    /// P2-6：admin 换发邀请码（member_id=null，detail={"by":"admin"}）。
    pub const INVITE_RESET: &str = "invite_reset";
    /// P3-1：时间窗声明设/删（detail={"name"}——spec_json 正文禁入审计，DECISIONS）。
    pub const WINDOW_SET: &str = "window_set";
    pub const WINDOW_DELETE: &str = "window_delete";
    /// P3-2：跨群投递 A 侧行（detail={"target_group","msg_in_target"}——正文禁入审计面，INV08 律）。
    pub const FORWARD: &str = "forward";
    /// P3-4：retention 清理（member_id=NULL=运维动作无成员主体，detail={"deleted","cutoff"}；
    /// 埋点在 store::cleanup::purge 内，非 handler——CLI 无锁段，DECISIONS P3-4）。
    pub const CLEANUP: &str = "cleanup";
    /// 全集清单——新增埋点动作必须同时进这里，评审对照此表核对。
    pub const ALL: &[&str] = &[
        GROUP_CREATE,
        JOIN,
        SEND,
        ACK,
        LEASE_ACQUIRE,
        LEASE_RELEASE,
        RESOURCE_REGISTER,
        RESOURCE_RELEASE,
        AUDIT_READ,
        SETTING_CHANGE,
        NOTIFY_SET,
        NOTIFY_CLEAR,
        INVITE_RESET,
        WINDOW_SET,
        WINDOW_DELETE,
        FORWARD,
        CLEANUP,
    ];
}

/// list 的 limit 上限：审计查询口不得成为拖库慢查询入口。
pub const MAX_LIMIT: i64 = 500;

/// 写一行审计，返回自增 id。ts 取注入 Clock。校验：action 非空；
/// detail 必须 object 或 array（标量=调用方误用，拒 400）。
pub fn record(
    conn: &rusqlite::Connection,
    clock: &dyn Clock,
    gid: &str,
    member_id: Option<i64>,
    action: &str,
    detail: serde_json::Value,
) -> ApiResult<i64> {
    if action.is_empty() {
        return Err(crate::error::ApiError::BadRequest);
    }
    if !(detail.is_object() || detail.is_array()) {
        return Err(crate::error::ApiError::BadRequest);
    }
    conn.execute(
        "INSERT INTO audit(ts, gid, member_id, action, detail) VALUES(?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![clock.now_ms() as i64, gid, member_id, action, detail.to_string()],
    )?;
    Ok(conn.last_insert_rowid())
}

/// 查询（id 倒序）。limit<1→BadRequest；>MAX_LIMIT→钳到 MAX_LIMIT。
/// before_id=Some(x) 只取 id<x（desc 翻页游标）。gid=None→全组（admin 视角）。
/// 库内 detail 反序列化失败→Db 错：损坏大声失败，不静默吞。
pub fn list(
    conn: &rusqlite::Connection,
    gid: Option<&str>,
    limit: i64,
    before_id: Option<i64>,
) -> ApiResult<Vec<AuditRow>> {
    if limit < 1 {
        return Err(crate::error::ApiError::BadRequest);
    }
    let limit = limit.min(MAX_LIMIT);
    // 双 None 条件恒真=全组；bind Option→NULL，`?n IS NULL` 短路掉过滤分支。
    let mut stmt = conn.prepare(
        "SELECT id, ts, gid, member_id, action, detail FROM audit \
         WHERE (?1 IS NULL OR gid = ?1) AND (?2 IS NULL OR id < ?2) \
         ORDER BY id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(rusqlite::params![gid, before_id, limit], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<i64>>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, ts, g, member_id, action, raw) = row?;
        let detail = serde_json::from_str(&raw).map_err(|e| {
            crate::error::ApiError::Db(format!("audit id={id} detail corrupt: {e}"))
        })?;
        out.push(AuditRow { id, ts, gid: g, member_id, action, detail });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    use serde_json::json;

    fn conn() -> rusqlite::Connection {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sqlite");
        std::mem::forget(d);
        crate::db::open(&p).unwrap()
    }

    #[test]
    fn audit_record_then_list_desc_and_paging() {
        let c = conn();
        let ck = MockClock::new(1000);
        let i1 = record(&c, &ck, "g1", None, action::GROUP_CREATE, json!({"n": 1})).unwrap();
        let i2 = record(&c, &ck, "g1", Some(2), action::SEND, json!({"msg_id": 9})).unwrap();
        let i3 = record(&c, &ck, "g2", Some(3), action::ACK, json!({"msg_ids": [9], "mode": "one"}))
            .unwrap();
        assert!(i1 < i2 && i2 < i3, "自增 id 递增: {i1} {i2} {i3}");
        let all = list(&c, None, 10, None).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].id, i3, "id 倒序最新在前");
        assert_eq!(all[2].id, i1);
        assert_eq!(all[0].detail, json!({"msg_ids": [9], "mode": "one"}), "detail 以 JSON 值返回");
        assert_eq!(all[0].member_id, Some(3));
        assert_eq!(all[0].ts, 1000, "ts 走注入 Clock");
        // 翻页游标：before_id=desc 第 2 行 id → 只剩 desc 末行
        let page = list(&c, None, 10, Some(all[1].id)).unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].id, all[2].id);
        // limit=1 钳位生效
        assert_eq!(list(&c, None, 1, None).unwrap().len(), 1);
    }

    #[test]
    fn audit_list_limit_clamped() {
        let c = conn();
        let ck = MockClock::new(0);
        assert_eq!(list(&c, None, 0, None).unwrap_err().code(), "bad_request");
        assert_eq!(list(&c, None, -5, None).unwrap_err().code(), "bad_request");
        for i in 0..502 {
            record(&c, &ck, "g", Some(1), action::SEND, json!({"i": i})).unwrap();
        }
        let rows = list(&c, None, 99_999, None).unwrap();
        assert_eq!(rows.len(), 500, ">500 钳到 500");
        assert_eq!(rows[0].detail["i"], 501, "desc 最新在前");
    }

    #[test]
    fn audit_record_rejects_scalar_detail_and_empty_action() {
        let c = conn();
        let ck = MockClock::new(0);
        let e = record(&c, &ck, "g", None, "", json!({"a": 1})).unwrap_err();
        assert_eq!(e.code(), "bad_request");
        for scalar in [json!("s"), json!(1), json!(null), json!(true)] {
            let e = record(&c, &ck, "g", None, action::SEND, scalar.clone()).unwrap_err();
            assert_eq!(e.code(), "bad_request", "标量 detail 必拒: {scalar}");
        }
        record(&c, &ck, "g", None, action::SEND, json!([1, 2])).unwrap(); // array 放行
        assert_eq!(list(&c, None, 10, None).unwrap().len(), 1, "被拒写入不得落库");
    }

    #[test]
    fn audit_gid_filter_isolates() {
        let c = conn();
        let ck = MockClock::new(0);
        record(&c, &ck, "g1", None, action::SEND, json!({})).unwrap();
        record(&c, &ck, "g2", None, action::SEND, json!({})).unwrap();
        record(&c, &ck, "g1", None, action::ACK, json!({})).unwrap();
        let only1 = list(&c, Some("g1"), 10, None).unwrap();
        assert_eq!(only1.len(), 2);
        assert!(only1.iter().all(|r| r.gid == "g1"));
    }

    #[test]
    fn audit_list_corrupt_detail_is_db_error() {
        let c = conn();
        let ck = MockClock::new(0);
        record(&c, &ck, "g", None, action::SEND, json!({})).unwrap();
        c.execute("UPDATE audit SET detail='not json{{'", []).unwrap();
        let e = list(&c, None, 10, None).unwrap_err();
        assert_eq!(e.code(), "db_error", "库内损坏大声失败不静默");
    }
}
