//! store/members：入群/鉴权/心跳/查员。secret 明文只在 join 返回一次，落库仅 sha256 hex。

use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

use crate::clock::Clock;
use crate::error::{ApiError, ApiResult};
use crate::store::groups::rand_hex;

/// members 表的 store 层行。
#[derive(Debug, Clone)]
pub struct Member {
    pub id: i64,
    pub group_id: String,
    pub name: String,
    pub kind: String,
    pub secret_hash: String,
    pub last_seen_at: Option<i64>,
}

fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// 常数时间比较：长度差也参与累积，逐字节 XOR 后 OR 累积，最后判 0（不短路）。
/// P1-5 起 pub(crate)：admin token 比对（http/routes::audit_list）复用同一手法。
pub(crate) fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        diff |= (x ^ y) as usize;
    }
    diff == 0
}

fn map_member(r: &rusqlite::Row<'_>) -> rusqlite::Result<Member> {
    Ok(Member {
        id: r.get(0)?,
        group_id: r.get(1)?,
        name: r.get(2)?,
        kind: r.get(3)?,
        secret_hash: r.get(4)?,
        last_seen_at: r.get(5)?,
    })
}

/// 入群：先校验 kind∈{human,agent}，按 invite 找群；生成 32 字节随机 secret，
/// 落库存 sha256_hex(secret)，明文 secret 仅此一次随返回值给出。
/// UNIQUE(group_id,name) 冲突 → NameTaken。
/// 入群即心跳：last_seen_at 与 created_at 同写 now（P1-3 语义，入群声明在线）。
/// 返回结构体的 last_seen_at 仍为 None（描述"入库前"的成员，与既有单测一致）。
/// 成员 INSERT 与历史默认已读回填同 tx（D-READ-b：新人未读从入群时刻起算）。
pub fn join(
    conn: &rusqlite::Connection,
    invite: &str,
    name: &str,
    kind: &str,
    clock: &dyn Clock,
) -> ApiResult<(Member, String)> {
    if kind != "human" && kind != "agent" {
        return Err(ApiError::KindInvalid);
    }
    let group = super::groups::get_group_by_invite(conn, invite)?
        .ok_or(ApiError::InviteInvalid)?;
    let secret = rand_hex(32);
    let secret_hash = sha256_hex(&secret);
    let now = clock.now_ms() as i64;
    // unchecked=单写者假设（cleanup::purge/apply_migration 同先例）：成员行与
    // msg_reads 回填原子提交，绝不暴露"成员已入库、历史未回填"的半态。
    let tx = conn.unchecked_transaction()?;
    match tx.execute(
        "INSERT INTO members(group_id, name, kind, secret_hash, created_at, last_seen_at) \
         VALUES(?1, ?2, ?3, ?4, ?5, ?5)",
        rusqlite::params![group.id, name, kind, secret_hash, now],
    ) {
        // 本表层 members 只有 UNIQUE(group_id,name) 一个唯一约束会撞到这里。
        Err(rusqlite::Error::SqliteFailure(fe, _))
            if fe.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            return Err(ApiError::NameTaken)
        }
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let member_id = conn.last_insert_rowid();
    super::reads::backfill_history_as_read(conn, &group.id, member_id, clock)?;
    tx.commit()?;
    let m = Member {
        id: member_id,
        group_id: group.id,
        name: name.to_string(),
        kind: kind.to_string(),
        secret_hash,
        last_seen_at: None,
    };
    Ok((m, secret))
}

/// 按 (group_id, member_id) 查成员；miss → MemberNotFound。
pub fn get_member(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
) -> ApiResult<Member> {
    conn.query_row(
        "SELECT id, group_id, name, kind, secret_hash, last_seen_at \
         FROM members WHERE group_id = ?1 AND id = ?2",
        rusqlite::params![group_id, member_id],
        map_member,
    )
    .optional()?
    .ok_or(ApiError::MemberNotFound)
}

/// 按 (group_id, name) 查成员——P3-2 同名即同实体解析；UNIQUE(group_id,name) ⇒ 至多一行。
pub fn find_by_name(
    conn: &rusqlite::Connection,
    group_id: &str,
    name: &str,
) -> rusqlite::Result<Option<Member>> {
    conn.query_row(
        "SELECT id, group_id, name, kind, secret_hash, last_seen_at \
         FROM members WHERE group_id = ?1 AND name = ?2",
        rusqlite::params![group_id, name],
        map_member,
    )
    .optional()
}

/// 查成员所属群 id；miss → MemberNotFound。
pub fn member_group(conn: &rusqlite::Connection, member_id: i64) -> ApiResult<String> {
    conn.query_row(
        "SELECT group_id FROM members WHERE id = ?1",
        [member_id],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(ApiError::MemberNotFound)
}

/// 鉴权：成员须属于该群，且 sha256_hex(secret) 与库存 hash 常数时间相等。
pub fn auth(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
    secret: &str,
) -> ApiResult<()> {
    let m = get_member(conn, group_id, member_id)?;
    if !constant_time_eq(&m.secret_hash, &sha256_hex(secret)) {
        return Err(ApiError::MemberSecretInvalid);
    }
    Ok(())
}

/// 心跳：刷新 last_seen_at 为注入 Clock 当前毫秒；UPDATE 限定 group_id 防跨群。
pub fn heartbeat(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
    clock: &dyn Clock,
) -> ApiResult<()> {
    get_member(conn, group_id, member_id)?;
    conn.execute(
        "UPDATE members SET last_seen_at = ?1 WHERE id = ?2 AND group_id = ?3",
        rusqlite::params![clock.now_ms() as i64, member_id, group_id],
    )?;
    Ok(())
}

/// 列群成员，按 id 升序。
pub fn list_members(
    conn: &rusqlite::Connection,
    group_id: &str,
) -> rusqlite::Result<Vec<Member>> {
    let mut stmt = conn.prepare(
        "SELECT id, group_id, name, kind, secret_hash, last_seen_at \
         FROM members WHERE group_id = ?1 ORDER BY id",
    )?;
    let rows = stmt.query_map([group_id], map_member)?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    use crate::store::groups::create_group;
    fn setup() -> (rusqlite::Connection, String) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sqlite");
        std::mem::forget(d);
        let c = crate::db::open(&p).unwrap();
        let inv = create_group(&c, "g", &MockClock::new(0)).unwrap().invite_token;
        (c, inv)
    }
    #[test]
    fn join_returns_secret_once_and_auth_roundtrip() {
        let (c, inv) = setup();
        let (m, secret) = join(&c, &inv, "alice", "agent", &MockClock::new(10)).unwrap();
        assert_eq!(secret.len(), 64);
        assert_eq!(m.secret_hash.len(), 64);
        assert_ne!(secret, m.secret_hash);
        assert_eq!(m.kind, "agent");
        auth(&c, &m.group_id, m.id, &secret).unwrap();
        let e = auth(&c, &m.group_id, m.id, "wrong").unwrap_err();
        assert_eq!(e.code(), "member_secret_invalid");
        let e2 = auth(&c, "other-group", m.id, &secret).unwrap_err();
        assert_eq!(e2.code(), "member_not_found");
    }
    #[test]
    fn join_bad_invite_is_invite_invalid() {
        let (c, _inv) = setup();
        let e = join(&c, "bad-invite", "x", "agent", &MockClock::new(0)).unwrap_err();
        assert_eq!(e.code(), "invite_invalid");
    }
    #[test]
    fn join_kind_validated() {
        let (c, inv) = setup();
        let e = join(&c, &inv, "x", "robot", &MockClock::new(0)).unwrap_err();
        assert_eq!(e.code(), "kind_invalid");
    }
    #[test]
    fn duplicate_name_is_name_taken() {
        let (c, inv) = setup();
        join(&c, &inv, "bob", "human", &MockClock::new(0)).unwrap();
        let e = join(&c, &inv, "bob", "agent", &MockClock::new(1)).unwrap_err();
        assert_eq!(e.code(), "name_taken");
    }
    #[test]
    fn heartbeat_updates_last_seen_and_list_members_sorts_by_id() {
        let (c, inv) = setup();
        let (m, _) = join(&c, &inv, "carol", "agent", &MockClock::new(100)).unwrap();
        assert_eq!(m.last_seen_at, None);
        heartbeat(&c, &m.group_id, m.id, &MockClock::new(5000)).unwrap();
        let ms = list_members(&c, &m.group_id).unwrap();
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].last_seen_at, Some(5000));
        assert_eq!(member_group(&c, m.id).unwrap(), m.group_id);
    }
}
