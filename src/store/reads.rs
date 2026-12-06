//! store/reads（F1，D-READ-a/b）：per-成员已读事实表 msg_reads 的写读原语。
//! 本模块=唯一已读事实源的 store 入口；ack_one/unread_count/blocks 谓词改造=F2，
//! 在此之前 messages.acked_at 仍是 block/status 的现行字段（冻结但不本任务停读）。

use crate::clock::Clock;
use rusqlite::Connection;

/// 标记一条消息已被某成员读：INSERT OR IGNORE 幂等——同 (msg,member) 重复标记
/// 保留首次 read_at，不报错不更新。
pub fn mark_read(
    conn: &Connection,
    message_id: i64,
    member_id: i64,
    clock: &dyn Clock,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO msg_reads(message_id, member_id, read_at) VALUES(?1, ?2, ?3)",
        rusqlite::params![message_id, member_id, clock.now_ms() as i64],
    )?;
    Ok(())
}

/// 该成员是否已读该消息（存在本人行即已读）。
pub fn has_read(conn: &Connection, message_id: i64, member_id: i64) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM msg_reads WHERE message_id = ?1 AND member_id = ?2",
        rusqlite::params![message_id, member_id],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// 入群历史默认已读回填（D-READ-b）：把该群中该成员**可见且非自发**的全部历史
/// 消息按 INSERT OR IGNORE 灌入 msg_reads，返回实际插入行数（已有本人行不重复、
/// 不覆盖首次 read_at）。
/// 改全形五处时同步本处（INV02 站点全集见 docs/INVARIANTS.md）。
// INV02 谓词站点（reads.rs）
pub fn backfill_history_as_read(
    conn: &Connection,
    group_id: &str,
    member_id: i64,
    clock: &dyn Clock,
) -> rusqlite::Result<u64> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO msg_reads(message_id, member_id, read_at) \
         SELECT id, ?2, ?3 FROM messages \
         WHERE group_id = ?1 AND from_member_id != ?2 \
           AND (to_member_id IS NULL OR to_member_id = ?2 OR from_member_id = ?2)",
        rusqlite::params![group_id, member_id, clock.now_ms() as i64],
    )?;
    Ok(n as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    use crate::store::groups::create_group;
    use crate::store::members::join;
    use crate::store::messages::send;

    fn setup() -> (Connection, String, String, MockClock) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sqlite");
        std::mem::forget(d);
        let c = crate::db::open(&p).unwrap();
        let g = create_group(&c, "g", &MockClock::new(0)).unwrap();
        (c, g.id, g.invite_token, MockClock::new(1000))
    }
    fn rows_for(c: &Connection, member: i64) -> i64 {
        c.query_row(
            "SELECT COUNT(*) FROM msg_reads WHERE member_id = ?1",
            [member],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn migration_v5_creates_msg_reads() {
        let (c, _gid, _inv, _ck) = setup();
        assert_eq!(crate::db::SCHEMA_VERSION, 5, "005 应已进迁移终点");
        assert_eq!(crate::db::user_version(&c).unwrap(), 5, "新库 user_version 应为 5");
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='msg_reads'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "msg_reads 表应实存");
    }

    #[test]
    fn mark_read_idempotent() {
        let (c, _gid, inv, ck) = setup();
        let a = join(&c, &inv, "a", "agent", &ck).unwrap().0.id;
        let b = join(&c, &inv, "b", "agent", &ck).unwrap().0.id;
        let m = send(&c, a, None, 0, "hello".into(), &ck).unwrap();
        ck.set(2000);
        mark_read(&c, m.id, b, &ck).unwrap();
        ck.set(3000);
        mark_read(&c, m.id, b, &ck).unwrap();
        let (n, first_read_at): (i64, i64) = c
            .query_row(
                "SELECT COUNT(*), MIN(read_at) FROM msg_reads \
                 WHERE message_id = ?1 AND member_id = ?2",
                rusqlite::params![m.id, b],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(n, 1, "同 (msg,member) 重复 mark 仍须 1 行");
        assert_eq!(first_read_at, 2000, "INSERT OR IGNORE：首次 read_at 不被二次 mark 覆盖");
        assert!(has_read(&c, m.id, b).unwrap(), "b 已读须为 true");
        assert!(!has_read(&c, m.id, a).unwrap(), "a 未读须为 false");
    }

    #[test]
    fn backfill_visible_only() {
        // 三人群：a 广播对 b 可见且非自发（唯一回填对象）；b 自发 b→c 私信、
        // a↔c 私信（对 b 不可见）均不得进 b 的 msg_reads（INV02 谓词隔离）。
        let (c, gid, inv, ck) = setup();
        let a = join(&c, &inv, "a", "agent", &ck).unwrap().0.id;
        let b = join(&c, &inv, "b", "agent", &ck).unwrap().0.id;
        let e = join(&c, &inv, "c", "agent", &ck).unwrap().0.id;
        send(&c, a, None, 0, "bcast".into(), &ck).unwrap();
        send(&c, b, Some(e), 0, "b-to-c".into(), &ck).unwrap();
        send(&c, a, Some(e), 0, "a-to-c".into(), &ck).unwrap();
        ck.set(5000);
        let n = backfill_history_as_read(&c, &gid, b, &ck).unwrap();
        assert_eq!(n, 1, "回填数=可见且非自发=1（自发排除+DM 谓词隔离）");
        assert_eq!(rows_for(&c, b), 1);
    }

    #[test]
    fn join_backfills_history() {
        // D-READ-b：新人入群=历史默认已读。F2 未做前 unread_count 仍是旧 acked_at
        // 谓词，故断言口径=msg_reads 该成员行数 == 可见非自发历史数（2 条广播）。
        let (c, gid, inv, ck) = setup();
        let a = join(&c, &inv, "a", "agent", &ck).unwrap().0.id;
        let b = join(&c, &inv, "b", "agent", &ck).unwrap().0.id;
        send(&c, a, None, 0, "m1".into(), &ck).unwrap();
        send(&c, a, None, 0, "m2".into(), &ck).unwrap();
        send(&c, a, Some(b), 0, "dm-a-b".into(), &ck).unwrap();
        send(&c, b, Some(a), 0, "dm-b-a".into(), &ck).unwrap();
        let (new, _secret) = join(&c, &inv, "newcomer", "agent", &ck).unwrap();
        let expected: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE group_id = ?1 \
                 AND (to_member_id IS NULL OR to_member_id = ?2 OR from_member_id = ?2) \
                 AND from_member_id != ?2",
                rusqlite::params![gid, new.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(expected, 2, "数据集可见非自发历史=2 条广播");
        assert_eq!(rows_for(&c, new.id), expected, "join 后该成员 msg_reads 行数=可见非自发历史数");
    }
}
