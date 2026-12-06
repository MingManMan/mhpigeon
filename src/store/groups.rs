//! store/groups：建群与查群。随机 id/invite 手写 hex，时间一律注入 Clock。

use rusqlite::OptionalExtension;

use crate::clock::Clock;

/// groups 表的 store 层行。
#[derive(Debug, Clone)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub invite_token: String,
}

/// 随机 n 字节 → 2n 位小写 hex。后续任务（成员 secret 等）复用。
pub(crate) fn rand_hex(n: usize) -> String {
    let mut buf = vec![0u8; n];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect::<String>()
}

/// 建群：id = 8 字节 hex（16 字符），invite = 16 字节 hex（32 字符），
/// created_at 取注入 Clock 的当前毫秒。
pub fn create_group(
    conn: &rusqlite::Connection,
    name: &str,
    clock: &dyn Clock,
) -> rusqlite::Result<Group> {
    let g = Group {
        id: rand_hex(8),
        name: name.to_string(),
        invite_token: rand_hex(16),
    };
    conn.execute(
        "INSERT INTO groups(id, name, invite_token, created_at) VALUES(?1, ?2, ?3, ?4)",
        rusqlite::params![g.id, g.name, g.invite_token, clock.now_ms() as i64],
    )?;
    Ok(g)
}

fn map_group(r: &rusqlite::Row<'_>) -> rusqlite::Result<Group> {
    Ok(Group {
        id: r.get(0)?,
        name: r.get(1)?,
        invite_token: r.get(2)?,
    })
}

/// 按主键查群；不存在返回 None。
pub fn get_group(conn: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<Group>> {
    conn.query_row(
        "SELECT id, name, invite_token FROM groups WHERE id = ?1",
        [id],
        map_group,
    )
    .optional()
}

/// 按邀请码查群；不存在返回 None。
pub fn get_group_by_invite(
    conn: &rusqlite::Connection,
    invite: &str,
) -> rusqlite::Result<Option<Group>> {
    conn.query_row(
        "SELECT id, name, invite_token FROM groups WHERE invite_token = ?1",
        [invite],
        map_group,
    )
    .optional()
}

/// 换发邀请码（P2-6）：新 16 字节 hex（32 字符，与 create_group invite 同形制）。
/// groups 表无 updated_at 列（001 schema 为准）→ `_clock` 未用，签名按任务书保留
/// （resources::register 同款先例，见 DECISIONS P1-6）。rows=0=群不存在→
/// GroupNotFound（存在性检查与写入合一 UPDATE，单写者连接锁下无竞态窗口）。
pub fn regenerate_invite(
    conn: &rusqlite::Connection,
    gid: &str,
    _clock: &dyn Clock,
) -> crate::error::ApiResult<String> {
    let token = rand_hex(16);
    let n = conn.execute(
        "UPDATE groups SET invite_token = ?2 WHERE id = ?1",
        rusqlite::params![gid, token],
    )?;
    if n == 0 {
        return Err(crate::error::ApiError::GroupNotFound);
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    fn conn() -> rusqlite::Connection {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sqlite");
        std::mem::forget(d);
        crate::db::open(&p).unwrap()
    }
    #[test]
    fn create_group_returns_id_and_32hex_invite() {
        let c = conn();
        let g = create_group(&c, "客厅", &MockClock::new(1000)).unwrap();
        assert!(!g.id.is_empty());
        assert_eq!(g.invite_token.len(), 32);
        assert!(g.invite_token.chars().all(|h| h.is_ascii_hexdigit()));
        assert_eq!(g.name, "客厅");
    }
    #[test]
    fn groups_get_distinct_ids_and_tokens() {
        let c = conn();
        let a = create_group(&c, "g1", &MockClock::new(1)).unwrap();
        let b = create_group(&c, "g2", &MockClock::new(2)).unwrap();
        assert_ne!(a.id, b.id);
        assert_ne!(a.invite_token, b.invite_token);
    }
    #[test]
    fn get_group_roundtrip_miss_and_invite_lookup() {
        let c = conn();
        let g = create_group(&c, "g1", &MockClock::new(1)).unwrap();
        assert_eq!(get_group(&c, &g.id).unwrap().unwrap().id, g.id);
        assert!(get_group(&c, "nope").unwrap().is_none());
        assert_eq!(get_group_by_invite(&c, &g.invite_token).unwrap().unwrap().id, g.id);
        assert!(get_group_by_invite(&c, "bad").unwrap().is_none());
    }
    #[test]
    fn regenerate_invite_rotates_and_persists() {
        let c = conn();
        let g = create_group(&c, "g", &MockClock::new(1)).unwrap();
        let new_t = regenerate_invite(&c, &g.id, &MockClock::new(2)).unwrap();
        assert_eq!(new_t.len(), 32);
        assert!(new_t.chars().all(|h| h.is_ascii_hexdigit()));
        assert_ne!(new_t, g.invite_token, "重置必须换发新码");
        assert_eq!(get_group(&c, &g.id).unwrap().unwrap().invite_token, new_t, "新码须落库");
        assert!(get_group_by_invite(&c, &g.invite_token).unwrap().is_none(), "旧码即失效");
        assert_eq!(get_group_by_invite(&c, &new_t).unwrap().unwrap().id, g.id);
    }
    #[test]
    fn regenerate_invite_missing_group_is_not_found() {
        let c = conn();
        let e = regenerate_invite(&c, "nope", &MockClock::new(1)).unwrap_err();
        assert_eq!(e.code(), "group_not_found");
    }
}
