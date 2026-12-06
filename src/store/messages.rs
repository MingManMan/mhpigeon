//! store/messages：位点单调(INV01)、DM 仅参与方可见、尺寸/限流、ack。

use crate::clock::Clock;
use crate::error::{ApiError, ApiResult};
use rusqlite::OptionalExtension;

/// messages 表的 store 层行。
#[derive(Debug, Clone, serde::Serialize)]
pub struct Message {
    pub id: i64,
    pub group_id: String,
    pub from_member_id: i64,
    pub to_member_id: Option<i64>,
    pub level: i64,
    pub body: String,
    pub created_at: i64,
    pub acked_at: Option<i64>,
}

const MSG_COLS: &str =
    "id, group_id, from_member_id, to_member_id, level, body, created_at, acked_at";

fn map_message(r: &rusqlite::Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        id: r.get(0)?,
        group_id: r.get(1)?,
        from_member_id: r.get(2)?,
        to_member_id: r.get(3)?,
        level: r.get(4)?,
        body: r.get(5)?,
        created_at: r.get(6)?,
        acked_at: r.get(7)?,
    })
}

/// 读成员在该群的位点；无行视为 0（从头开始）。
fn cursor_of(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
) -> rusqlite::Result<i64> {
    Ok(conn
        .query_row(
            "SELECT last_msg_id FROM cursors WHERE member_id = ?1 AND group_id = ?2",
            rusqlite::params![member_id, group_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// 发消息：①尺寸上限 ②每分钟限流 ③发方必须存在（member_group 防跨群伪造）
/// ④DM 收件人须属同群 ⑤INSERT created_at=now。返回完整行（acked_at=None）。
pub fn send(
    conn: &rusqlite::Connection,
    from: i64,
    to: Option<i64>,
    level: i64,
    body: String,
    clock: &dyn Clock,
) -> ApiResult<Message> {
    // 限额每次从 settings 表读（P1-7 动态化：PATCH 即生效，无需重启）；
    // 缺键回退出厂默认（终审 Minor⑪），回退值单一来源 = store::DEFAULT_* const。
    let max_bytes =
        crate::store::setting_i64(conn, "message_max_bytes", crate::store::DEFAULT_MESSAGE_MAX_BYTES);
    if body.len() as i64 > max_bytes {
        return Err(ApiError::MessageTooLarge);
    }
    let limit =
        crate::store::setting_i64(conn, "rate_limit_per_min", crate::store::DEFAULT_RATE_LIMIT_PER_MIN);
    let now = clock.now_ms() as i64;
    let since = now - 60_000;
    let recent: i64 = conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE from_member_id = ?1 AND created_at >= ?2",
        rusqlite::params![from, since],
        |r| r.get(0),
    )?;
    if recent >= limit {
        return Err(ApiError::RateLimited);
    }
    let gid = crate::store::members::member_group(conn, from)?;
    if let Some(t) = to {
        crate::store::members::get_member(conn, &gid, t)?;
    }
    conn.execute(
        "INSERT INTO messages(group_id, from_member_id, to_member_id, level, body, created_at) \
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![gid, from, to, level, body, now],
    )?;
    Ok(Message {
        id: conn.last_insert_rowid(),
        group_id: gid,
        from_member_id: from,
        to_member_id: to,
        level,
        body,
        created_at: now,
        acked_at: None,
    })
}

/// P3-2 跨群投递（同名即同实体）：校验序=目标群存在→B 同名实体 M_b→to 属 B（to 语义照旧
/// =按 B 侧成员 id 解释，防静默 DM 落空）→尺寸→限额计 B 桶→INSERT 只落 B→fan-out 同锁段。
/// A 侧零行零游标零未读；target_group 列落 NULL=落地行不再二次转发；审计归 handler。
// 签名 8 参=P3-2 任务书钉死契约，不改形参聚合——仅此豁免 too_many_arguments。
#[allow(clippy::too_many_arguments)]
pub fn send_forwarded(
    conn: &rusqlite::Connection,
    src_gid: &str,
    dst_gid: &str,
    src_member_id: i64,
    to: Option<i64>,
    level: i64,
    body: &str,
    clock: &dyn Clock,
) -> ApiResult<Message> {
    crate::store::groups::get_group(conn, dst_gid)?.ok_or(ApiError::GroupNotFound)?;
    // 同名即同实体：M_a 的 name 在 B 解析出 M_b（UNIQUE(group_id,name) ⇒ 至多一解）
    let name = crate::store::members::get_member(conn, src_gid, src_member_id)?.name;
    let dst = crate::store::members::find_by_name(conn, dst_gid, &name)?.ok_or(ApiError::MemberNotFound)?;
    if let Some(t) = to {
        crate::store::members::get_member(conn, dst_gid, t)?;
    }
    let max_bytes =
        crate::store::setting_i64(conn, "message_max_bytes", crate::store::DEFAULT_MESSAGE_MAX_BYTES);
    if body.len() as i64 > max_bytes {
        return Err(ApiError::MessageTooLarge);
    }
    // 限额计 B 桶：与 send 限额 SQL 同式、成员换 M_b（member id 全局唯一 ⇒ 其消息全部在 B）
    let limit =
        crate::store::setting_i64(conn, "rate_limit_per_min", crate::store::DEFAULT_RATE_LIMIT_PER_MIN);
    let now = clock.now_ms() as i64;
    let since = now - 60_000;
    let recent: i64 = conn.query_row(
        "SELECT COUNT(*) FROM messages WHERE from_member_id = ?1 AND created_at >= ?2",
        rusqlite::params![dst.id, since],
        |r| r.get(0),
    )?;
    if recent >= limit {
        return Err(ApiError::RateLimited);
    }
    // INSERT 不带 target_group 列 ⇒ 落 NULL：转发落地行不再二次转发（任务契约 3）
    conn.execute(
        "INSERT INTO messages(group_id, from_member_id, to_member_id, level, body, created_at) \
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![dst_gid, dst.id, to, level, body, now],
    )?;
    let m = Message {
        id: conn.last_insert_rowid(),
        group_id: dst_gid.to_string(),
        from_member_id: dst.id,
        to_member_id: to,
        level,
        body: body.to_string(),
        created_at: now,
        acked_at: None,
    };
    // INV10：入队与落行同锁段原子；B 侧谓词原生适用，发件人自排除=M_b
    crate::store::notify::enqueue_for_message(conn, dst_gid, m.id, dst.id, to, clock)?;
    Ok(m)
}

/// 拉取：仅返回 id > 本成员该群位点、且对该成员可见（广播 or 本人 DM 收发）的消息，
/// 按 id 升序。ack=true 且结果非空时推进位点——UPSERT 用 MAX 保证只进不退(INV01)；
/// ack=false 绝不写 cursors。
pub fn poll(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
    ack: bool,
    clock: &dyn Clock,
) -> ApiResult<Vec<Message>> {
    let _ = clock; // 位点表不含时间戳，poll 无需 now_ms
    let cur = cursor_of(conn, group_id, member_id)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {MSG_COLS} FROM messages \
         WHERE group_id = ?1 AND id > ?2 \
           AND (to_member_id IS NULL OR to_member_id = ?3 OR from_member_id = ?3) \
         ORDER BY id"
    ))?;
    let rows: Vec<Message> = stmt
        .query_map(rusqlite::params![group_id, cur, member_id], map_message)?
        .collect::<rusqlite::Result<_>>()?;
    if ack && !rows.is_empty() {
        let max_id = rows.iter().map(|m| m.id).max().unwrap();
        conn.execute(
            "INSERT INTO cursors(member_id, group_id, last_msg_id) VALUES(?1, ?2, ?3) \
             ON CONFLICT(member_id, group_id) DO UPDATE \
             SET last_msg_id = MAX(cursors.last_msg_id, excluded.last_msg_id)",
            rusqlite::params![member_id, group_id, max_id],
        )?;
    }
    Ok(rows)
}

/// stream=只读眼睛：不读不写 cursors（D-P2-a）。INV02 全形五处之 stream（INVARIANTS.md L6 序第二），谓词逐字复刻 poll。
/// 与 poll 的差异仅两处：起点用入参 after_id（不查 cursor_of）、无 ack 分支——纯单 SELECT。
pub fn stream(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
    after_id: i64,
) -> ApiResult<Vec<Message>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {MSG_COLS} FROM messages \
         WHERE group_id = ?1 AND id > ?2 \
           AND (to_member_id IS NULL OR to_member_id = ?3 OR from_member_id = ?3) \
         ORDER BY id"
    ))?;
    let rows: Vec<Message> = stmt
        .query_map(rusqlite::params![group_id, after_id, member_id], map_message)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// ack=D-READ-c①：两步——可见性校验（不存在/跨群/非参与者→MessageNotFound，外部 404 行为
/// 与旧一致）→ mark_read 写 msg_reads（INSERT OR IGNORE 幂等，重复 ack 恒 Ok）。acked_at 列
/// 冻结不再写（D-READ-d）。不推进位点（INV01：回执≠消费）。
pub fn ack_one(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
    msg_id: i64,
    clock: &dyn Clock,
) -> ApiResult<()> {
    let visible: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM messages \
             WHERE id = ?1 AND group_id = ?2 \
               AND (to_member_id IS NULL OR to_member_id = ?3 OR from_member_id = ?3)",
            rusqlite::params![msg_id, group_id, member_id],
            |_| Ok(1),
        )
        .optional()?;
    if visible.is_none() {
        return Err(ApiError::MessageNotFound);
    }
    crate::store::reads::mark_read(conn, msg_id, member_id, clock)?;
    Ok(())
}

/// 未读数=D-READ-c②：位点之后、该成员可见、非自发、且本人无 msg_reads 行的条数。
/// 位点条件保留（INV01 poll 语义不动）；自发排除修 bug2；INV02 全形三谓词逐字不变。
pub fn unread_count(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
) -> rusqlite::Result<i64> {
    let cur = cursor_of(conn, group_id, member_id)?;
    conn.query_row(
        "SELECT COUNT(*) FROM messages \
         WHERE group_id = ?1 AND id > ?2 AND from_member_id != ?3 \
           AND NOT EXISTS(SELECT 1 FROM msg_reads r \
                          WHERE r.message_id = messages.id AND r.member_id = ?3) \
           AND (to_member_id IS NULL OR to_member_id = ?3 OR from_member_id = ?3)",
        rusqlite::params![group_id, cur, member_id],
        |r| r.get(0),
    )
}

/// INV07 发方视角=D-READ-c④：我发出的、level=2、账未结的消息。闭环条件：
/// DM=收件人必须有 msg_reads 行；广播=任一他人（≠from）有行即清账（承 P1-4 裁定）；
/// 自发/第三人 ack 不清 sender 账。"与我相关"谓词取 INV02 三谓词的自发支 `from_member_id = ?m`
/// （列名/形制与全形五处逐字同源，本函数=sender 半形非全形站点，全形名录见 INVARIANTS.md L6）。无时间条件；ORDER BY id 确定性。
pub fn blocks_awaited_as_sender(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
) -> ApiResult<Vec<(i64, Option<i64>)>> {
    let mut stmt = conn.prepare(
        "SELECT id, to_member_id FROM messages \
         WHERE group_id = ?1 AND level = 2 AND from_member_id = ?2 \
           AND NOT EXISTS(SELECT 1 FROM msg_reads r WHERE r.message_id = messages.id AND \
             (CASE WHEN messages.to_member_id IS NULL \
                   THEN r.member_id != messages.from_member_id \
                   ELSE r.member_id = messages.to_member_id END)) \
         ORDER BY id ASC",
    )?;
    let rows: Vec<(i64, Option<i64>)> = stmt
        .query_map(rusqlite::params![gid, member_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// INV07 收方视角=D-READ-c③：发给我（含广播）、level=2、本人无 msg_reads 行、且非自发。
/// 接收人本人的行才算数（发送者/第三人 ack 偷不清账=bug1 根治）。
/// 可见性复刻 INV02 谓词逐字原形（第五处），外加 `from_member_id != ?2` 显式排除自发
/// （防自己给自己造的 block 挂账）。无时间条件；ORDER BY id 确定性。
pub fn blocks_pending_as_receiver(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
) -> ApiResult<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM messages \
         WHERE group_id = ?1 AND level = 2 \
           AND NOT EXISTS(SELECT 1 FROM msg_reads r \
                          WHERE r.message_id = messages.id AND r.member_id = ?2) \
           AND (to_member_id IS NULL OR to_member_id = ?2 OR from_member_id = ?2) \
           AND from_member_id != ?2 \
         ORDER BY id ASC",
    )?;
    let rows: Vec<i64> = stmt
        .query_map(rusqlite::params![gid, member_id], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    use crate::store::groups::create_group;
    use crate::store::members::join;
    fn setup() -> (rusqlite::Connection, String, String, MockClock) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sqlite");
        std::mem::forget(d);
        let c = crate::db::open(&p).unwrap();
        let g = create_group(&c, "g", &MockClock::new(0)).unwrap();
        (c, g.id, g.invite_token, MockClock::new(1000))
    }
    fn member(c: &rusqlite::Connection, inv: &str, n: &str, ck: &MockClock) -> i64 {
        join(c, inv, n, "agent", ck).unwrap().0.id
    }
    #[test]
    fn broadcast_poll_advances_and_second_poll_empty() {
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        ck.set(2000);
        send(&c, a, None, 0, "hello".into(), &ck).unwrap();
        let got = poll(&c, &gid, b, true, &ck).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].body, "hello");
        assert_eq!(got[0].level, 0);
        assert!(poll(&c, &gid, b, true, &ck).unwrap().is_empty(), "位点推进后不得重发(INV01)");
        // 发方也能看到群广播
        assert_eq!(poll(&c, &gid, a, true, &ck).unwrap().len(), 1);
    }
    #[test]
    fn poll_without_ack_does_not_advance() {
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        send(&c, a, None, 0, "x".into(), &ck).unwrap();
        assert_eq!(poll(&c, &gid, b, false, &ck).unwrap().len(), 1);
        assert_eq!(poll(&c, &gid, b, false, &ck).unwrap().len(), 1, "ack=false 不得推进位点");
        assert_eq!(poll(&c, &gid, b, true, &ck).unwrap().len(), 1);
        assert!(poll(&c, &gid, b, false, &ck).unwrap().is_empty());
    }
    #[test]
    fn dm_visible_only_to_participants() {
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let e = member(&c, &inv, "eve", &ck);
        send(&c, a, Some(b), 0, "secret".into(), &ck).unwrap();
        assert_eq!(poll(&c, &gid, b, true, &ck).unwrap().len(), 1);
        assert!(poll(&c, &gid, e, true, &ck).unwrap().is_empty(), "DM 对局外人不可见");
        assert_eq!(poll(&c, &gid, a, true, &ck).unwrap().len(), 1, "发方可见自己发出的 DM");
    }
    #[test]
    fn cursor_monotonic_no_redelivery() {
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        send(&c, a, None, 0, "m1".into(), &ck).unwrap();
        assert_eq!(poll(&c, &gid, b, true, &ck).unwrap().len(), 1);
        send(&c, a, None, 0, "m2".into(), &ck).unwrap();
        let got = poll(&c, &gid, b, true, &ck).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].body, "m2", "位点只进不退(INV01)");
    }
    #[test]
    fn dm_rejects_unknown_recipient() {
        let (c, _gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let e = send(&c, a, Some(9999), 0, "hi".into(), &ck).unwrap_err();
        assert_eq!(e.code(), "member_not_found");
    }
    #[test]
    fn oversize_body_is_message_too_large() {
        let (c, _gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let big = "x".repeat(65537);
        let e = send(&c, a, None, 0, big, &ck).unwrap_err();
        assert_eq!(e.code(), "message_too_large");
        send(&c, a, None, 0, "x".repeat(65536), &ck).unwrap(); // 边界内通过
    }
    #[test]
    fn rate_limit_60_per_min_then_recovery() {
        let (c, _gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        for _ in 0..60 {
            send(&c, a, None, 0, "m".into(), &ck).unwrap();
        }
        let e = send(&c, a, None, 0, "m".into(), &ck).unwrap_err();
        assert_eq!(e.code(), "rate_limited");
        ck.advance(61_000);
        send(&c, a, None, 0, "m".into(), &ck).unwrap();
    }
    #[test]
    fn settings_seed_defaults_or_fallback() {
        // 限额生效值两条路都对（终审 Minor⑪ 钉死为行为）：
        // ①seed 路——fresh 库两键由 001_init.sql 灌入 60/65536；②回退路——删键模拟
        // settings 缺键，send 仍须按出厂默认生效（而不是 0 一律拒收）。
        let (c, _gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let mut st = c
            .prepare(
                "SELECT key, value FROM settings \
                 WHERE key IN ('rate_limit_per_min','message_max_bytes') ORDER BY key",
            )
            .unwrap();
        let rows: Vec<(String, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                ("message_max_bytes".to_string(), "65536".to_string()),
                ("rate_limit_per_min".to_string(), "60".to_string()),
            ],
            "001 seed 值必须是 60/65536"
        );
        // seed 路生效：小 body、窗内远未到 60 条 → 放行
        send(&c, a, None, 0, "x".into(), &ck).unwrap();
        // 回退路生效：删两键后 send 仍须按出厂默认放行（现状缺键→0 → 必红）
        c.execute(
            "DELETE FROM settings WHERE key IN ('rate_limit_per_min','message_max_bytes')",
            [],
        )
        .unwrap();
        send(&c, a, None, 0, "y".into(), &ck)
            .expect("缺键必须回退出厂默认 60/65536，而不是 0 一律拒收");
    }

    #[test]
    fn send_uses_tuned_limit() {
        // 限额动态读取：UPDATE settings rate=3 后同窗第 4 条 Err(RateLimited)、第 3 条 Ok。
        // MockClock 冻结=窗口永在当下；setup 不发信，窗内计数=仅本循环（61 条基线教训）。
        let (c, _gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        c.execute("UPDATE settings SET value='3' WHERE key='rate_limit_per_min'", []).unwrap();
        for i in 1..=3 {
            send(&c, a, None, 0, format!("m{i}"), &ck)
                .unwrap_or_else(|e| panic!("第 {i} 条应 Ok，实际 Err({e:?})"));
        }
        let e = send(&c, a, None, 0, "m4".into(), &ck).unwrap_err();
        assert_eq!(e.code(), "rate_limited", "第 4 条必 RateLimited（settings 改 3 即生效）");
    }

    #[test]
    fn level_passthrough_and_ack_one_marks_read() {
        // 翻新（D-READ-c/d）：原断言 acked_at=Some(8888)→改 msg_reads 口径+acked_at 列冻结恒 null。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let m = send(&c, a, Some(b), 2, "block msg".into(), &ck).unwrap();
        assert_eq!(m.level, 2);
        assert_eq!(unread_count(&c, &gid, b).unwrap(), 1);
        ck.set(8888);
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        let got = poll(&c, &gid, b, false, &ck).unwrap();
        assert_eq!(got[0].acked_at, None, "acked_at 列冻结恒 null（D-READ-d）");
        assert!(crate::store::reads::has_read(&c, m.id, b).unwrap(), "ack 事实=msg_reads 有行");
        let read_at: i64 = c
            .query_row(
                "SELECT read_at FROM msg_reads WHERE message_id = ?1 AND member_id = ?2",
                rusqlite::params![m.id, b],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(read_at, 8888, "read_at=ack 时刻（Clock 注入）");
        assert_eq!(unread_count(&c, &gid, b).unwrap(), 0);
    }
    #[test]
    fn ack_one_broadcast_msg_sets_acked_at() {
        // 回归：ack_one 的 WHERE 曾漏掉 to_member_id IS NULL 分支，广播消息 ack 报 404。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let m = send(&c, a, None, 0, "broadcast".into(), &ck).unwrap();
        assert_eq!(unread_count(&c, &gid, b).unwrap(), 1);
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        assert_eq!(unread_count(&c, &gid, b).unwrap(), 0);
    }
    #[test]
    fn inv07_block_chain_closes_on_ack() {
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let m = send(&c, a, Some(b), 2, "block".into(), &ck).unwrap();
        assert_eq!(blocks_awaited_as_sender(&c, &gid, a).unwrap(), vec![(m.id, Some(b))]);
        assert_eq!(blocks_pending_as_receiver(&c, &gid, b).unwrap(), vec![m.id]);
        assert!(blocks_pending_as_receiver(&c, &gid, a).unwrap().is_empty(), "自发 block 不得给自己挂账");
        assert!(blocks_awaited_as_sender(&c, &gid, b).unwrap().is_empty(), "b 没发过消息");
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        assert!(blocks_awaited_as_sender(&c, &gid, a).unwrap().is_empty(), "ack 后发方挂账清空");
        assert!(blocks_pending_as_receiver(&c, &gid, b).unwrap().is_empty(), "ack 后收方欠账清空");
        assert!(blocks_pending_as_receiver(&c, &gid, a).unwrap().is_empty());
    }
    #[test]
    fn inv07_broadcast_block_closes_on_any_ack() {
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let e = member(&c, &inv, "c", &ck);
        let m = send(&c, a, None, 2, "bcast block".into(), &ck).unwrap();
        assert_eq!(blocks_awaited_as_sender(&c, &gid, a).unwrap(), vec![(m.id, None)]);
        assert_eq!(blocks_pending_as_receiver(&c, &gid, b).unwrap(), vec![m.id]);
        // 翻新（D-READ-c）：c ack 清发方 a 挂账（广播=任一他人读，承 P1-4），但 b 欠账 per-成员
        // 自己读才清（原"全局单点两侧同时消失"断言即 bug1 温床）——b 自 ack 后才清。
        ack_one(&c, &gid, e, m.id, &ck).unwrap();
        assert!(blocks_awaited_as_sender(&c, &gid, a).unwrap().is_empty(), "广播 block 任一他人 ack 即清发方账");
        assert_eq!(blocks_pending_as_receiver(&c, &gid, b).unwrap(), vec![m.id], "第三人读不清 b 欠账");
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        assert!(blocks_pending_as_receiver(&c, &gid, b).unwrap().is_empty(), "b 自读才清");
    }
    #[test]
    fn inv07_normal_level_never_blocks() {
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        send(&c, a, Some(b), 1, "normal dm".into(), &ck).unwrap();
        send(&c, a, None, 1, "normal bcast".into(), &ck).unwrap();
        send(&c, a, None, 0, "default level".into(), &ck).unwrap();
        assert!(blocks_awaited_as_sender(&c, &gid, a).unwrap().is_empty(), "level!=2 永不入发方挂账");
        assert!(blocks_pending_as_receiver(&c, &gid, b).unwrap().is_empty(), "level!=2 永不入收方欠账");
    }
    #[test]
    fn stream_no_cursor_write() {
        // D-P2-a：stream 是只读眼睛，调用后 cursors 必须零行（不读不写位点）。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        send(&c, a, None, 0, "hello".into(), &ck).unwrap();
        let got = stream(&c, &gid, b, 0).unwrap();
        assert_eq!(got.len(), 1);
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM cursors WHERE member_id = ?1",
                rusqlite::params![b],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0, "stream 绝不写 cursors（D-P2-a）");
    }
    // ---- D-READ-c per-成员已读账（F2 新增，TDD 红先）----
    #[test]
    fn inv_three_member_read_independence() {
        // a 发广播 block→b ack：c 欠账仍挂账（b 读不替 c 清）、b 清、a 挂账清（广播=任一他人读即清账）。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let e = member(&c, &inv, "c", &ck);
        let m = send(&c, a, None, 2, "bcast".into(), &ck).unwrap();
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        assert_eq!(blocks_pending_as_receiver(&c, &gid, e).unwrap(), vec![m.id], "c 未亲读→c 欠账必挂账");
        assert!(blocks_pending_as_receiver(&c, &gid, b).unwrap().is_empty(), "b 亲读→b 欠账清");
        assert!(blocks_awaited_as_sender(&c, &gid, a).unwrap().is_empty(), "广播=任一他人读发方清账");
        ack_one(&c, &gid, e, m.id, &ck).unwrap();
        assert!(blocks_pending_as_receiver(&c, &gid, e).unwrap().is_empty(), "c 亲读后亦清");
    }
    #[test]
    fn self_msg_never_counts_own_unread() {
        // bug2 实锤：自发广播不计自己未读；他人消息照常计。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        send(&c, a, None, 0, "b1".into(), &ck).unwrap();
        send(&c, a, None, 0, "b2".into(), &ck).unwrap();
        assert_eq!(unread_count(&c, &gid, a).unwrap(), 0, "自发不计自己未读");
        assert_eq!(unread_count(&c, &gid, b).unwrap(), 2, "他人两条照常计");
        send(&c, b, Some(a), 0, "dm".into(), &ck).unwrap();
        assert_eq!(unread_count(&c, &gid, a).unwrap(), 1, "只计 b 来的 DM");
    }
    #[test]
    fn sender_ack_does_not_clear_receiver_pending() {
        // bug1 实锤：a→b DM block，a ack 自己消息不得偷清 b 的欠账；DM 发方挂账须收件人亲读才结。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let m = send(&c, a, Some(b), 2, "block".into(), &ck).unwrap();
        ack_one(&c, &gid, a, m.id, &ck).unwrap();
        assert_eq!(blocks_pending_as_receiver(&c, &gid, b).unwrap(), vec![m.id], "发送者 ack 不清接收方账");
        assert_eq!(unread_count(&c, &gid, b).unwrap(), 1, "b 未读亦不受影响");
        assert_eq!(blocks_awaited_as_sender(&c, &gid, a).unwrap(), vec![(m.id, Some(b))], "DM 收件人未读发方挂账仍在");
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        assert!(blocks_pending_as_receiver(&c, &gid, b).unwrap().is_empty());
        assert!(blocks_awaited_as_sender(&c, &gid, a).unwrap().is_empty(), "收件人读=发方账结");
    }
    #[test]
    fn broadcast_block_cleared_by_anyone_read() {
        // DM 站点的广播对照（承 P1-4 裁定）：任一他人读=发方挂账清；各成员欠账仍 per-成员自己清。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let e = member(&c, &inv, "c", &ck);
        let m = send(&c, a, None, 2, "bcast".into(), &ck).unwrap();
        ack_one(&c, &gid, e, m.id, &ck).unwrap();
        assert!(blocks_awaited_as_sender(&c, &gid, a).unwrap().is_empty(), "广播任一他人读即清发方账");
        assert_eq!(blocks_pending_as_receiver(&c, &gid, b).unwrap(), vec![m.id], "b 未亲读→欠账仍在");
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        assert!(blocks_pending_as_receiver(&c, &gid, b).unwrap().is_empty());
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM msg_reads WHERE message_id = ?1", [m.id], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2, "两读者各一行 msg_reads");
    }
    #[test]
    fn ack_one_idempotent_no_404_on_repeat() {
        // 幂等：同成员重复 ack 恒 Ok 且 msg_reads 单行首值；非参与者 ack 仍 404（旧外部行为保持）。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let m = send(&c, a, Some(b), 2, "dm".into(), &ck).unwrap();
        ck.set(7000);
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        ck.set(8000);
        ack_one(&c, &gid, b, m.id, &ck).unwrap();
        let e = member(&c, &inv, "eve", &ck);
        let err = ack_one(&c, &gid, e, m.id, &ck).unwrap_err();
        assert_eq!(err.code(), "message_not_found", "非参与者 ack 仍 404");
        let (n, first): (i64, i64) = c
            .query_row(
                "SELECT COUNT(*), MIN(read_at) FROM msg_reads WHERE message_id = ?1 AND member_id = ?2",
                rusqlite::params![m.id, b],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(n, 1, "重复 ack 不多行");
        assert_eq!(first, 7000, "首 read_at 不被覆盖");
    }
    #[test]
    fn acked_at_column_frozen_null() {
        // D-READ-d 冻结：任何 ack 序列都不再写 acked_at 列；MessageOut.acked_at 恒 null。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let m1 = send(&c, a, Some(b), 2, "dm".into(), &ck).unwrap();
        let m2 = send(&c, b, None, 0, "bcast".into(), &ck).unwrap();
        ack_one(&c, &gid, b, m1.id, &ck).unwrap();
        ack_one(&c, &gid, a, m2.id, &ck).unwrap();
        ack_one(&c, &gid, b, m2.id, &ck).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM messages WHERE acked_at IS NOT NULL", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "acked_at 列冻结：无人再写");
        let got = poll(&c, &gid, b, false, &ck).unwrap();
        assert!(!got.is_empty());
        assert!(got.iter().all(|m| m.acked_at.is_none()), "响应面 acked_at 恒 null");
    }
    #[test]
    fn stream_matches_poll_visible_set() {
        // 同一数据集（广播+双向 DM）：stream(after=0) 对每个成员的可见集 == poll(ack=false) 首次全量集。
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let e = member(&c, &inv, "eve", &ck);
        send(&c, a, None, 0, "bcast".into(), &ck).unwrap();
        send(&c, a, Some(b), 0, "a-to-b".into(), &ck).unwrap();
        send(&c, b, Some(a), 0, "b-to-a".into(), &ck).unwrap();
        send(&c, e, Some(b), 0, "e-to-b".into(), &ck).unwrap();
        for mid in [a, b, e] {
            let s: Vec<i64> = stream(&c, &gid, mid, 0).unwrap().into_iter().map(|m| m.id).collect();
            let p: Vec<i64> = poll(&c, &gid, mid, false, &ck).unwrap().into_iter().map(|m| m.id).collect();
            assert_eq!(s, p, "成员 {mid} 的 stream 可见集必须与 poll(ack=false) 一致(INV02)");
        }
    }
}
