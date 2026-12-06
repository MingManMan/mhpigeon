//! store/resources：资源登记（INV06）。群内"实物占位"账本——一台设备、一个授权位、
//! 一把钥匙：同一时刻同键 (gid, rtype, rvalue) 至多一个活跃持有者（released_at IS NULL），
//! 释放唯一入口=登记人本人；释放后槽位重开，下一个人才能登记。
//! 与租约（leases，一格一哨管值守权）正交：资源管实物归属。
//! 冲突检查走 SELECT WHERE released_at IS NULL——表设计无 UNIQUE 约束，仅有部分索引
//! idx_res_active(002_p1.sql) 加速；并发排他与 leases 同款：http 层连接锁，每 handler
//! 恰一次 db.lock()，SELECT→INSERT 之间无并发窗口。

use rusqlite::OptionalExtension;

use crate::clock::Clock;
use crate::error::{ApiError, ApiResult};

/// resources 表 store 层行。列名以 002_p1.sql 为准映射：表无登记时刻列（无
/// registered_at/created_at）故不出该字段；"owner" 列在表里叫 member_id，
/// 字段名/serde 键名沿用表义。released_at 不入结构体——register/list 出参恒为
/// 活跃行（released_at IS NULL），该列只在 release 时写入。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Resource {
    pub id: i64,
    pub gid: String,
    pub member_id: i64,
    pub rtype: String,
    pub rvalue: String,
    pub note: Option<String>,
}

fn query_resource(conn: &rusqlite::Connection, id: i64) -> ApiResult<Option<Resource>> {
    Ok(conn
        .query_row(
            "SELECT id, gid, member_id, rtype, rvalue, note FROM resources WHERE id = ?1",
            [id],
            |r| Ok(Resource {
                id: r.get(0)?,
                gid: r.get(1)?,
                member_id: r.get(2)?,
                rtype: r.get(3)?,
                rvalue: r.get(4)?,
                note: r.get(5)?,
            }),
        )
        .optional()?)
}

/// 登记：rtype/rvalue 空或全空白 → BadRequest（值原样存储，仅校验时 trim）。
/// 同 (gid, rtype, rvalue) 已有 released_at IS NULL 行 → SlotTaken(409)。
/// clock 未用于写入（表无登记时刻列），签名保留以与 leases 对称、预留列扩展。
pub fn register(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
    rtype: &str,
    rvalue: &str,
    note: Option<&str>,
    _clock: &dyn Clock,
) -> ApiResult<Resource> {
    if rtype.trim().is_empty() || rvalue.trim().is_empty() {
        return Err(ApiError::BadRequest);
    }
    // 冲突检查=部分索引 idx_res_active 前缀查询；与 INSERT 的原子性由 http 层连接锁保证。
    let clash: Option<i64> = conn
        .query_row(
            "SELECT id FROM resources WHERE gid = ?1 AND rtype = ?2 AND rvalue = ?3 \
             AND released_at IS NULL",
            rusqlite::params![gid, rtype, rvalue],
            |r| r.get(0),
        )
        .optional()?;
    if clash.is_some() {
        return Err(ApiError::SlotTaken);
    }
    conn.execute(
        "INSERT INTO resources(gid, member_id, rtype, rvalue, note) VALUES(?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![gid, member_id, rtype, rvalue, note],
    )?;
    let id = conn.last_insert_rowid();
    // 刚 INSERT 回读必存在。
    Ok(query_resource(conn, id)?.expect("resource row just inserted"))
}

/// 释放：id 不存在 / gid 不符 / 已释放（released_at 非空）→ ResourceNotFound(404，
/// 三种"查无活跃此位"统一口径不泄漏细分)；非登记人 → Forbidden(403)；
/// 本人 → UPDATE 置 released_at=now。判定顺序=先查位再验身（404 先于 403）。
pub fn release(
    conn: &rusqlite::Connection,
    gid: &str,
    id: i64,
    member_id: i64,
    clock: &dyn Clock,
) -> ApiResult<()> {
    let row = conn
        .query_row(
            "SELECT member_id, released_at FROM resources WHERE id = ?1 AND gid = ?2",
            rusqlite::params![id, gid],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
        )
        .optional()?;
    let (owner, released_at) = row.ok_or(ApiError::ResourceNotFound)?;
    if released_at.is_some() {
        return Err(ApiError::ResourceNotFound);
    }
    if owner != member_id {
        return Err(ApiError::Forbidden);
    }
    conn.execute(
        "UPDATE resources SET released_at = ?1 WHERE id = ?2",
        rusqlite::params![clock.now_ms() as i64, id],
    )?;
    Ok(())
}

/// 活跃清单：仅 released_at IS NULL，id 升序（登记先后序）。
pub fn list(conn: &rusqlite::Connection, gid: &str) -> ApiResult<Vec<Resource>> {
    let mut stmt = conn.prepare(
        "SELECT id, gid, member_id, rtype, rvalue, note FROM resources \
         WHERE gid = ?1 AND released_at IS NULL ORDER BY id ASC",
    )?;
    let rows = stmt.query_map([gid], |r| {
        Ok(Resource {
            id: r.get(0)?,
            gid: r.get(1)?,
            member_id: r.get(2)?,
            rtype: r.get(3)?,
            rvalue: r.get(4)?,
            note: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;

    const T0: i64 = 1_000_000;
    const A: i64 = 10;
    const B: i64 = 11;

    fn conn() -> rusqlite::Connection {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sqlite");
        std::mem::forget(d);
        crate::db::open(&p).unwrap()
    }

    #[test]
    fn inv06_register_returns_row() {
        let c = conn();
        let ck = MockClock::new(T0 as u64);
        let r = register(&c, "g1", A, "device", "macbook-01", Some("front desk"), &ck).unwrap();
        assert_eq!(
            r,
            Resource {
                id: 1,
                gid: "g1".into(),
                member_id: A,
                rtype: "device".into(),
                rvalue: "macbook-01".into(),
                note: Some("front desk".into()),
            }
        );
        // note 缺省 None；id 自增
        let r2 = register(&c, "g1", B, "device", "macbook-02", None, &ck).unwrap();
        assert_eq!(r2.id, 2);
        assert_eq!(r2.note, None);
    }

    #[test]
    fn inv06_same_key_active_conflict_slot_taken() {
        let c = conn();
        let ck = MockClock::new(T0 as u64);
        register(&c, "g1", A, "device", "macbook-01", None, &ck).unwrap();
        let e = register(&c, "g1", B, "device", "macbook-01", None, &ck).unwrap_err();
        assert_eq!(e.code(), "slot_taken");
        assert_eq!(e.status(), 409);
        // 换值/换型/换组=不同键，互不冲突
        register(&c, "g1", B, "device", "macbook-02", None, &ck).unwrap();
        register(&c, "g1", B, "license", "macbook-01", None, &ck).unwrap();
        register(&c, "g2", B, "device", "macbook-01", None, &ck).unwrap();
    }

    #[test]
    fn inv06_release_then_slot_reopens() {
        let c = conn();
        let ck = MockClock::new(T0 as u64);
        let r = register(&c, "g1", A, "device", "macbook-01", None, &ck).unwrap();
        release(&c, "g1", r.id, A, &ck).unwrap();
        // 释放后不再拒：B 登记同三元组 Ok——新行新 id，历史行保留
        let r2 = register(&c, "g1", B, "device", "macbook-01", None, &ck).unwrap();
        assert_eq!(r2.id, 2);
        assert_eq!(r2.member_id, B);
        // 槽位又被新持有者占住：再来一个照旧拒
        assert_eq!(
            register(&c, "g1", A, "device", "macbook-01", None, &ck).unwrap_err().code(),
            "slot_taken"
        );
    }

    #[test]
    fn inv06_release_requires_owner() {
        let c = conn();
        let ck = MockClock::new(T0 as u64);
        let r = register(&c, "g1", A, "device", "macbook-01", None, &ck).unwrap();
        let e = release(&c, "g1", r.id, B, &ck).unwrap_err();
        assert_eq!(e.code(), "forbidden");
        assert_eq!(e.status(), 403);
        // 被拒的释放不得动行：仍活跃、仍占位，本人随后可放
        assert_eq!(list(&c, "g1").unwrap().len(), 1);
        assert_eq!(
            register(&c, "g1", B, "device", "macbook-01", None, &ck).unwrap_err().code(),
            "slot_taken"
        );
        release(&c, "g1", r.id, A, &ck).unwrap();
    }

    #[test]
    fn inv06_release_unknown_wrong_gid_or_released_is_not_found() {
        let c = conn();
        let ck = MockClock::new(T0 as u64);
        let r = register(&c, "g1", A, "device", "macbook-01", None, &ck).unwrap();
        // 不存在 id / gid 不符 / 已释放（二次释放）→ 统一 404 resource_not_found
        assert_eq!(release(&c, "g1", 999, A, &ck).unwrap_err().code(), "resource_not_found");
        assert_eq!(release(&c, "g2", r.id, A, &ck).unwrap_err().code(), "resource_not_found");
        release(&c, "g1", r.id, A, &ck).unwrap();
        let e = release(&c, "g1", r.id, A, &ck).unwrap_err();
        assert_eq!(e.code(), "resource_not_found");
        assert_eq!(e.status(), 404);
    }

    #[test]
    fn inv06_register_rejects_blank_type_value() {
        let c = conn();
        let ck = MockClock::new(T0 as u64);
        for (t, v) in [("", "x"), ("   ", "x"), ("device", ""), ("device", " \t ")] {
            let e = register(&c, "g1", A, t, v, None, &ck).unwrap_err();
            assert_eq!(e.code(), "bad_request", "空/空白 type={t:?} value={v:?} 必拒");
        }
        assert!(list(&c, "g1").unwrap().is_empty(), "被拒写入不得落库");
    }

    #[test]
    fn inv06_list_only_active_id_asc() {
        let c = conn();
        let ck = MockClock::new(T0 as u64);
        let r1 = register(&c, "g1", A, "device", "d1", None, &ck).unwrap();
        register(&c, "g1", A, "device", "d2", None, &ck).unwrap();
        let r3 = register(&c, "g1", B, "key", "k1", None, &ck).unwrap();
        register(&c, "g2", A, "device", "other-group", None, &ck).unwrap();
        release(&c, "g1", r1.id, A, &ck).unwrap(); // 放掉一条 → 不再出现
        let l = list(&c, "g1").unwrap();
        assert_eq!(
            l.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![2, r3.id],
            "仅 active、id asc、按组过滤"
        );
    }
}
