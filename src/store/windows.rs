//! store/windows（P3-1，spec R1 最小语义）：时间窗值守声明表 CRUD。
//! 纯声明面零行为耦合——服务器不据窗做任何自动静音/放行，窗只是成员自述的
//! 值守时段声明（消费方=GUI/他端成员，P3 后续任务再谈）。

use rusqlite::OptionalExtension;

use crate::clock::Clock;
use crate::error::{ApiError, ApiResult};

/// windows 表 store 行。kind 由 LEFT JOIN members 带出（human/agent）；成员退群
/// 行没了 kind=None——窗独立于成员生命周期，join 不级联删（DECISIONS P3-1）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct WindowRow {
    pub name: String,
    pub spec_json: String,
    pub updated_at: i64,
    pub kind: Option<String>,
}

/// 成员在本群校验并带出本人 name（同 progress::report 反查手法——单查兼作归属校验）。
fn own_name(conn: &rusqlite::Connection, gid: &str, member_id: i64) -> ApiResult<String> {
    conn.query_row(
        "SELECT name FROM members WHERE id = ?1 AND group_id = ?2",
        rusqlite::params![member_id, gid],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(ApiError::MemberNotFound)
}

/// set=UPSERT（同名覆盖=更新）。成员须在本群否则 MemberNotFound；name 存原样、
/// trim 仅校验非空（承 resources register 律）；spec_json 必须是可 parse 的合法
/// JSON Value（无形状要求——声明面最小校验，拒烂数据入库）。
pub fn set(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
    name: &str,
    spec_json: &str,
    clock: &dyn Clock,
) -> ApiResult<()> {
    own_name(conn, gid, member_id)?;
    if name.trim().is_empty() {
        return Err(ApiError::BadRequest);
    }
    if serde_json::from_str::<serde_json::Value>(spec_json).is_err() {
        return Err(ApiError::BadRequest);
    }
    conn.execute(
        "INSERT INTO windows(group_id, name, spec_json, updated_at) VALUES(?1, ?2, ?3, ?4) \
         ON CONFLICT(group_id, name) DO UPDATE SET spec_json = excluded.spec_json, \
         updated_at = excluded.updated_at",
        rusqlite::params![gid, name, spec_json, clock.now_ms() as i64],
    )?;
    Ok(())
}

/// 全群窗清单，ORDER BY name 确定性（PK 内 name 唯一，序全定）。
/// members 有 UNIQUE(group_id,name)，JOIN 至多带出一行不倍增。
pub fn list(conn: &rusqlite::Connection, gid: &str) -> ApiResult<Vec<WindowRow>> {
    let mut stmt = conn.prepare(
        "SELECT w.name, w.spec_json, w.updated_at, m.kind \
         FROM windows w \
         LEFT JOIN members m ON m.group_id = w.group_id AND m.name = w.name \
         WHERE w.group_id = ?1 ORDER BY w.name",
    )?;
    let rows = stmt
        .query_map([gid], |r| {
            Ok(WindowRow {
                name: r.get(0)?,
                spec_json: r.get(1)?,
                updated_at: r.get(2)?,
                kind: r.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// delete=仅本人窗：name != 本人 name → Forbidden(403)。删无行=Ok 幂等
/// （与 lease release 同律，DECISIONS P3-1）。群不存在 → GroupNotFound
/// （先查群再查人——错误码面按任务书钉死，不存在群的删除不当 MemberNotFound）。
pub fn delete(conn: &rusqlite::Connection, gid: &str, member_id: i64, name: &str) -> ApiResult<()> {
    let g: i64 =
        conn.query_row("SELECT COUNT(*) FROM groups WHERE id = ?1", [gid], |r| r.get(0))?;
    if g == 0 {
        return Err(ApiError::GroupNotFound);
    }
    let own = own_name(conn, gid, member_id)?;
    if name != own {
        return Err(ApiError::Forbidden);
    }
    conn.execute(
        "DELETE FROM windows WHERE group_id = ?1 AND name = ?2",
        rusqlite::params![gid, name],
    )?;
    Ok(())
}
