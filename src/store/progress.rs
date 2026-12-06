//! store/progress（P2-3，D-P2-d）：进度上报/查询（GUI 进度视图数据源）。
//! 不审计——高频低危，承 poll/watch 律（DECISIONS P2-3 行）。

use rusqlite::OptionalExtension;

use crate::clock::Clock;
use crate::error::{ApiError, ApiResult};

/// 进度行；字段名=JSON 键。member_name 由查询/上报时 JOIN/查表 members 带出。
#[derive(serde::Serialize)]
pub struct ProgressRow {
    pub id: i64,
    pub gid: String,
    pub member_id: i64,
    pub member_name: String,
    pub text: String,
    pub pct: Option<i64>,
    pub created_at: i64,
}

/// 上报一条进度。成员须在本群（否则 MemberNotFound，同 set_notify 校验手法——
/// 单查 SELECT name 兼得校验与回显 member_name）。
/// text.trim() 空→BadRequest；pct Some(n)∉0..=100→BadRequest；存 trim 值。
pub fn report(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
    text: &str,
    pct: Option<i64>,
    clock: &dyn Clock,
) -> ApiResult<ProgressRow> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ApiError::BadRequest);
    }
    if matches!(pct, Some(n) if !(0..=100).contains(&n)) {
        return Err(ApiError::BadRequest);
    }
    let member_name: String = conn
        .query_row(
            "SELECT name FROM members WHERE id = ?1 AND group_id = ?2",
            rusqlite::params![member_id, gid],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(ApiError::MemberNotFound)?;
    let now = clock.now_ms();
    conn.execute(
        "INSERT INTO progress(gid, member_id, text, pct, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![gid, member_id, text, pct, now as i64],
    )?;
    Ok(ProgressRow {
        id: conn.last_insert_rowid(),
        gid: gid.to_string(),
        member_id,
        member_name,
        text: text.to_string(),
        pct,
        created_at: now as i64,
    })
}

/// 群内每成员最新一条（MAX(id) 即最新——AUTOINCREMENT 单调），按 p.id 升序。
pub fn latest_per_member(conn: &rusqlite::Connection, gid: &str) -> ApiResult<Vec<ProgressRow>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.gid, p.member_id, m.name, p.text, p.pct, p.created_at \
         FROM progress p JOIN members m ON m.id = p.member_id \
         WHERE p.gid = ?1 AND p.id IN \
           (SELECT MAX(id) FROM progress WHERE gid = ?1 GROUP BY member_id) \
         ORDER BY p.id",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![gid], |r| {
            Ok(ProgressRow {
                id: r.get(0)?,
                gid: r.get(1)?,
                member_id: r.get(2)?,
                member_name: r.get(3)?,
                text: r.get(4)?,
                pct: r.get(5)?,
                created_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}
