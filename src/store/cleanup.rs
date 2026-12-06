//! store/cleanup（P3-4）：retention 清理的纯 SQL 面。INV14：未回执 level=2 block
//! 永不删、cursors 绝不触碰（INV01 poll 用 id>last_id 比较，位点指已删行无害）。
//! 审计在 store 函数内自埋（CLI 无 handler 锁段，埋点与 handler 系不同位=纯 store
//! 函数自带，DECISIONS P3-4）；purge 计数+DELETE+审计同 tx 原子。

use crate::clock::Clock;
use crate::error::{ApiError, ApiResult};

/// INV14 候选谓词唯一文本源（plan/purge 两处同函数生成=逐字同源，承 INV02 纪律类比；
/// 改一处必同步）。表别名限定是 JOIN 下消歧必需（groups 同有 created_at，裸列=ambiguous，
/// VM 实测）。D2 裁定（D-READ-c 延伸）：block 保护账=per-成员目标集——广播=存在未读的
/// 非发送者成员；DM=收件人无读行；solo 群广播目标集空=vacuous 可删。与
/// blocks_awaited/pending 谓词同源 CASE 形制（blocks.rs 镜像）。
fn candidate_where(alias: &str) -> String {
    format!(
        "{alias}.created_at < ?1 AND NOT ({alias}.level = 2 AND CASE \
         WHEN {alias}.to_member_id IS NULL THEN EXISTS \
         (SELECT 1 FROM members mm WHERE mm.group_id = {alias}.group_id AND mm.id != {alias}.from_member_id \
          AND NOT EXISTS (SELECT 1 FROM msg_reads r WHERE r.message_id = {alias}.id AND r.member_id = mm.id)) \
         ELSE NOT EXISTS (SELECT 1 FROM msg_reads r WHERE r.message_id = {alias}.id AND r.member_id = {alias}.to_member_id) \
         END)"
    )
}

/// 删除候选分组视图：per_group=(gid, 群名, 候选数, 最老 created_at)，total=全体候选数。
/// 群已删的孤儿消息行也在清理面（LEFT JOIN，无匹配 gname=空串）。
#[derive(Debug, Clone, PartialEq)]
pub struct CleanupPlan {
    pub per_group: Vec<(String, String, u64, Option<i64>)>,
    pub total: u64,
}

/// 分组统计候选（不删）。GROUP BY 后 ORDER BY gid 确定性；IFNULL 兜孤儿群名。
pub fn plan(conn: &rusqlite::Connection, cutoff_ms: i64) -> ApiResult<CleanupPlan> {
    let mut stmt = conn.prepare(&format!(
        "SELECT m.group_id, IFNULL(g.name, ''), COUNT(*), MIN(m.created_at) \
         FROM messages m LEFT JOIN groups g ON g.id = m.group_id \
         WHERE {} GROUP BY m.group_id ORDER BY m.group_id",
        candidate_where("m")
    ))?;
    let rows = stmt.query_map([cutoff_ms], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<i64>>(3)?,
        ))
    })?;
    let mut per_group = Vec::new();
    let mut total = 0u64;
    for row in rows {
        let (gid, gname, n, oldest) = row?;
        let n = u64::try_from(n).map_err(|_| ApiError::Db(format!("negative count for {gid}")))?;
        total += n;
        per_group.push((gid, gname, n, oldest));
    }
    Ok(CleanupPlan { per_group, total })
}

/// 执行删除：同谓词先分组计数→DELETE→每删量>0 群记 audit CLEANUP（member_id=NULL，
/// detail={"deleted":n,"cutoff":ms}；0 删群不记）→返回 (gid, 删量) 序=gid 升序。
/// cursors 表零引用（INV14 后句）；计数+删除+审计同 tx，审计写失败整体回滚
/// （承 INV08 宁过报不漏报精神——删了没留痕=漏报，宁可都不发生）。
pub fn purge(
    conn: &rusqlite::Connection,
    cutoff_ms: i64,
    clock: &dyn Clock,
) -> ApiResult<Vec<(String, u64)>> {
    // unchecked=单写者假设（同 db::apply_migration 先例）：&Connection 签名下的事务形态。
    let tx = conn.unchecked_transaction()?;
    let counts: Vec<(String, u64)> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT group_id, COUNT(*) FROM messages WHERE {} \
             GROUP BY group_id ORDER BY group_id",
            candidate_where("messages")
        ))?;
        let rows = stmt.query_map([cutoff_ms], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        rows.map(|r| r.map(|(g, n)| (g, n.max(0) as u64))).collect::<rusqlite::Result<_>>()?
    };
    tx.execute(&format!("DELETE FROM messages WHERE {}", candidate_where("messages")), [cutoff_ms])?;
    let mut out = Vec::new();
    for (gid, n) in counts {
        if n > 0 {
            crate::store::audit::record(
                &tx,
                clock,
                &gid,
                None,
                crate::store::audit::action::CLEANUP,
                serde_json::json!({ "deleted": n, "cutoff": cutoff_ms }),
            )?;
            out.push((gid, n));
        }
    }
    tx.commit()?;
    Ok(out)
}
