//! store/leases：一格一哨租约（INV05）。每成员至多一个活跃 watch 持有者；
//! 持有者死亡→TTL 过期→任何人 acquire 直接接管；无 force、无孤儿、无人工判尸。

use rusqlite::OptionalExtension;

use crate::clock::Clock;
use crate::error::{ApiError, ApiResult};

/// 默认租约时长：60s（哨兵心跳断了 1 分钟内可被接管）。
pub const DEFAULT_LEASE_TTL_MS: i64 = 60_000;

/// leases 表的 store 层行（member_id 为主键，不在结构体内重复携带）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Lease {
    pub gid: String,
    pub holder_id: String,
    pub expires_at: i64,
}

fn query_lease(conn: &rusqlite::Connection, member_id: i64) -> ApiResult<Option<Lease>> {
    Ok(conn
        .query_row(
            "SELECT gid, holder_id, expires_at FROM leases WHERE member_id = ?1",
            [member_id],
            |r| Ok(Lease { gid: r.get(0)?, holder_id: r.get(1)?, expires_at: r.get(2)? }),
        )
        .optional()?)
}

/// 取租约：行不存在 ∨ 已过期(expires_at<=now) ∨ holder 相同 → UPSERT(now+ttl_ms) 返回 Ok。
/// 他人未过期活跃 → Err(LeaseHeld)。gid 与库中行不符 → GroupNotFound。
///
/// 单语句原子 UPSERT 防 TOCTOU：DO UPDATE 的 WHERE 限定"同 holder 且同群可续 ∨ 已过期可接管"
/// （同 holder 跨群不放行——防同一 member 异常调用静默改写他群活跃租约，终审 Important-4）；
/// `execute` 返回 0 行 = WHERE 不满足 = 他人活跃持有（行不存在时 INSERT 必成，故 0 行必有行）。
pub fn acquire(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
    holder_id: &str,
    ttl_ms: i64,
    clock: &dyn Clock,
) -> ApiResult<Lease> {
    if holder_id.trim().is_empty() || ttl_ms <= 0 {
        return Err(ApiError::BadRequest);
    }
    let now = clock.now_ms() as i64;
    let n = conn.execute(
        "INSERT INTO leases(member_id, gid, holder_id, expires_at) VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(member_id) DO UPDATE
           SET holder_id = excluded.holder_id, gid = excluded.gid, expires_at = excluded.expires_at
         WHERE (leases.holder_id = excluded.holder_id AND leases.gid = excluded.gid)
            OR leases.expires_at <= ?5",
        rusqlite::params![member_id, gid, holder_id, now + ttl_ms, now],
    )?;
    if n == 0 {
        return Err(match query_lease(conn, member_id)? {
            Some(cur) if cur.gid != gid => ApiError::GroupNotFound,
            _ => ApiError::LeaseHeld,
        });
    }
    // 刚 UPSERT 成功，回读必存在。
    Ok(query_lease(conn, member_id)?.expect("lease row just upserted"))
}

/// 释放：无行/已过期→幂等 Ok(())；holder 不符→Err(LeaseHeld)；匹配→删行 Ok。
/// gid 不符→GroupNotFound。并发排他由 http 层连接锁保证（每 handler 恰一次 db.lock()）。
pub fn release(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
    holder_id: &str,
    clock: &dyn Clock,
) -> ApiResult<()> {
    if holder_id.trim().is_empty() {
        return Err(ApiError::BadRequest);
    }
    let Some(cur) = query_lease(conn, member_id)? else { return Ok(()) };
    if cur.gid != gid {
        return Err(ApiError::GroupNotFound);
    }
    if cur.expires_at <= clock.now_ms() as i64 {
        return Ok(()); // 已过期视同无：幂等
    }
    if cur.holder_id != holder_id {
        return Err(ApiError::LeaseHeld);
    }
    conn.execute("DELETE FROM leases WHERE member_id = ?1", [member_id])?;
    Ok(())
}

/// 当前活跃持有（仅 expires_at>now 时 Some；过期视同无）。gid 与行不符→GroupNotFound。
pub fn held_by(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
    clock: &dyn Clock,
) -> ApiResult<Option<Lease>> {
    let Some(cur) = query_lease(conn, member_id)? else { return Ok(None) };
    if cur.gid != gid {
        return Err(ApiError::GroupNotFound);
    }
    Ok(if cur.expires_at > clock.now_ms() as i64 { Some(cur) } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;

    const T0: i64 = 1_000_000;
    const TTL: i64 = 60_000;

    fn conn() -> rusqlite::Connection {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sqlite");
        std::mem::forget(d);
        crate::db::open(&p).unwrap()
    }

    #[test]
    fn inv05_first_acquire_ok_and_held_by() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        let l = acquire(&c, "g1", 7, "h1", TTL, &clock).unwrap();
        assert_eq!(
            l,
            Lease { gid: "g1".into(), holder_id: "h1".into(), expires_at: T0 + TTL }
        );
        let h = held_by(&c, "g1", 7, &clock).unwrap();
        assert_eq!(h, Some(Lease { gid: "g1".into(), holder_id: "h1".into(), expires_at: T0 + TTL }));
        assert!(held_by(&c, "g1", 999, &clock).unwrap().is_none(), "无租约成员 held_by=None");
    }

    #[test]
    fn inv05_same_holder_reacquire_extends() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        let a = acquire(&c, "g1", 1, "h1", TTL, &clock).unwrap();
        clock.advance(500);
        let b = acquire(&c, "g1", 1, "h1", TTL, &clock).unwrap();
        assert!(b.expires_at > a.expires_at, "同 holder 续约必须延长: {a:?} -> {b:?}");
        assert_eq!(b.holder_id, "h1");
    }

    #[test]
    fn inv05_other_holder_rejected_while_active() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        acquire(&c, "g1", 1, "h1", TTL, &clock).unwrap();
        let e = acquire(&c, "g1", 1, "h2", TTL, &clock).unwrap_err();
        assert_eq!(e.code(), "lease_held");
        assert_eq!(e.status(), 409);
        assert_eq!(held_by(&c, "g1", 1, &clock).unwrap().unwrap().holder_id, "h1");
    }

    #[test]
    fn inv05_takeover_after_expiry() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        acquire(&c, "g1", 1, "h1", DEFAULT_LEASE_TTL_MS, &clock).unwrap();
        clock.advance(60_001);
        // 过期即接管：无 force 参数、无人工判尸。
        let l = acquire(&c, "g1", 1, "h2", TTL, &clock).unwrap();
        assert_eq!(l.holder_id, "h2");
        assert_eq!(l.expires_at, T0 + 60_001 + TTL);
        assert_eq!(held_by(&c, "g1", 1, &clock).unwrap().unwrap().holder_id, "h2");
    }

    #[test]
    fn inv05_release_then_other_can_take() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        acquire(&c, "g1", 1, "h1", TTL, &clock).unwrap();
        release(&c, "g1", 1, "h1", &clock).unwrap();
        assert!(held_by(&c, "g1", 1, &clock).unwrap().is_none());
        let l = acquire(&c, "g1", 1, "h2", TTL, &clock).unwrap();
        assert_eq!(l.holder_id, "h2");
    }

    #[test]
    fn inv05_release_wrong_holder_rejected() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        acquire(&c, "g1", 1, "h1", TTL, &clock).unwrap();
        let e = release(&c, "g1", 1, "h2", &clock).unwrap_err();
        assert_eq!(e.code(), "lease_held");
        assert_eq!(held_by(&c, "g1", 1, &clock).unwrap().unwrap().holder_id, "h1", "误放不得动租约");
        release(&c, "g1", 1, "h1", &clock).unwrap();
        release(&c, "g1", 1, "h1", &clock).unwrap(); // 行已删，二次释放幂等 Ok
    }

    #[test]
    fn inv05_expired_lease_invisible_to_held_by() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        acquire(&c, "g1", 1, "h1", TTL, &clock).unwrap();
        clock.advance(60_000); // expires_at == now 边界：已过期（>now 才算活跃）
        assert!(held_by(&c, "g1", 1, &clock).unwrap().is_none());
        // 过期行对 release 也视同无：幂等 Ok，不得 LeaseHeld。
        release(&c, "g1", 1, "h1", &clock).unwrap();
    }

    #[test]
    fn inv05_bad_params() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        assert_eq!(acquire(&c, "g1", 1, "", TTL, &clock).unwrap_err().code(), "bad_request");
        assert_eq!(acquire(&c, "g1", 1, "   ", TTL, &clock).unwrap_err().code(), "bad_request");
        assert_eq!(acquire(&c, "g1", 1, "h1", 0, &clock).unwrap_err().code(), "bad_request");
        assert_eq!(acquire(&c, "g1", 1, "h1", -5, &clock).unwrap_err().code(), "bad_request");
        assert_eq!(release(&c, "g1", 1, "", &clock).unwrap_err().code(), "bad_request");
        assert!(held_by(&c, "g1", 1, &clock).unwrap().is_none(), "非法参数不得写入任何行");
    }

    #[test]
    fn inv05_same_holder_cross_group_no_clobber() {
        // 终审 Important-4：同 member 同 holder 对另一群的 acquire
        // 不得静默改写本群活跃租约的 gid（自我串扰防御）。
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        acquire(&c, "A", 1, "h1", TTL, &clock).unwrap();
        let e = acquire(&c, "B", 1, "h1", TTL, &clock).unwrap_err();
        assert_eq!(e.code(), "group_not_found");
        let cur = held_by(&c, "A", 1, &clock).unwrap().expect("A 群租约不得被串扰清除");
        assert_eq!(cur.gid, "A", "A 群租约 gid 必须原样");
        assert_eq!(cur.holder_id, "h1");
        // A 群同 holder 续租链路不断（MockClock 冻结，到期时间同值即"未被串扰改写"）。
        let l = acquire(&c, "A", 1, "h1", TTL, &clock).unwrap();
        assert_eq!(l.gid, "A");
        assert_eq!(l.expires_at, T0 + TTL, "冻结时钟下续租=同值覆盖，链路完好");
    }

    #[test]
    fn inv05_member_gid_mismatch() {
        let c = conn();
        let clock = MockClock::new(T0 as u64);
        acquire(&c, "A", 1, "h1", TTL, &clock).unwrap();
        // 同 member 携不同 gid（防御：member 换群理论不发生）→ GroupNotFound。
        let e = acquire(&c, "B", 1, "h2", TTL, &clock).unwrap_err();
        assert_eq!(e.code(), "group_not_found");
        let e = release(&c, "B", 1, "h1", &clock).unwrap_err();
        assert_eq!(e.code(), "group_not_found");
    }
}
