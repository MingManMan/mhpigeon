//! webhook（P2-2，D-P2-b）：outbox worker——at-least-once 投递执行体。
//! tick=真实 tokio sleep 1s；到期判定=注入 Clock；绝不持锁跨网络。
//! 不写 audit（D-P2-b 锁序考虑）；死信可观测性=本人 GET /notify/outbox。

use std::sync::Arc;

use crate::state::AppState;

/// 线格式单行文本（D-P2-c）：body 空白压缩为单空格。
pub fn format_hook_line(
    group_name: &str,
    from_name: &str,
    to_name: Option<&str>,
    body: &str,
) -> String {
    let compact = body.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("mhpigeon[{group_name}]: {from_name}→{} {compact}", to_name.unwrap_or("all"))
}

/// 到期 pending 行（JOIN 一次读齐投递所需全部字段）。
struct DueRow {
    id: i64,
    url: String,
    msg_id: i64,
    attempts: i64,
    gid: String,
    body: String,
    level: i64,
    from_member_id: i64,
    from_name: String,
    gname: String,
    to_name: Option<String>,
}

const DUE_SQL: &str = "SELECT o.id, o.member_id, o.url, o.msg_id, o.attempts, o.gid, \
    m.body, m.level, m.from_member_id, \
    f.name AS from_name, g.name AS gname, \
    (SELECT name FROM members WHERE id = m.to_member_id) AS to_name \
    FROM webhook_outbox o \
    JOIN messages m ON m.id = o.msg_id \
    JOIN members f ON f.id = m.from_member_id \
    JOIN groups g ON g.id = o.gid \
    WHERE o.status = 'pending' AND o.next_try_at <= ?1 \
    ORDER BY o.next_try_at LIMIT 20";

/// 起 outbox worker：1s tick 扫到期（LIMIT 20）→spawn_blocking 投递→回写。
/// Ok→sent；Err→attempts+1 退避 `5000·2^{旧 attempts}` 封顶 300s，新值>=5→dead（终态）。
pub fn spawn_outbox_worker(
    state: Arc<AppState>,
    mut shutdown: tokio::sync::oneshot::Receiver<()>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown => return,
                _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
            }
            // 锁段一：拷出到期行即放锁（扫描错误=跳过本 tick，下 tick 自愈）
            let due: Vec<DueRow> = {
                let db = state.db.lock().await;
                let now = state.clock.now_ms();
                let mut out: Vec<DueRow> = Vec::new();
                if let Ok(mut stmt) = db.prepare(DUE_SQL) {
                    if let Ok(mut rs) = stmt.query_map([now], row_to_due) {
                        while let Some(x) = rs.next() {
                            if let Ok(d) = x {
                                out.push(d);
                            }
                        }
                    }
                }
                out
            };
            for row in due {
                let line = format_hook_line(&row.gname, &row.from_name, row.to_name.as_deref(), &row.body);
                let mid_s = row.msg_id.to_string();
                let fid_s = row.from_member_id.to_string();
                let lvl_s = row.level.to_string();
                let headers: Vec<(String, String)> = [
                    ("X-Pigeon-Event", "message"),
                    ("X-Pigeon-Group", row.gid.as_str()),
                    ("X-Pigeon-Msg-Id", mid_s.as_str()),
                    ("X-Pigeon-From", fid_s.as_str()),
                    ("X-Pigeon-Level", lvl_s.as_str()),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
                let hook = state.hook.clone();
                let (url, body) = (row.url.clone(), line);
                // 绝不持锁跨网络：投递进 blocking 池，rt 不阻塞
                let res = tokio::task::spawn_blocking(move || {
                    let refs: Vec<(&str, &str)> =
                        headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                    hook.post(&url, &body, &refs)
                })
                .await;
                // JoinError（hook panic）与投递 Err 同路退避
                let outcome = match res {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(e)) => Err(e),
                    Err(_) => Err("hook_panic".to_string()),
                };
                // 锁段二：回写
                let db = state.db.lock().await;
                let now = state.clock.now_ms();
                let wr = match outcome {
                    Ok(()) => db.execute(
                        "UPDATE webhook_outbox SET status = 'sent' WHERE id = ?1",
                        [row.id],
                    ),
                    Err(e) => {
                        let new_att = row.attempts + 1;
                        // 退避指数=增前旧 attempts（5000·2^旧，首败后 +5s——测试钉死）
                        let delay = (5_000i64 * 2i64.pow(row.attempts.min(16) as u32)).min(300_000);
                        let status = if new_att >= 5 { "dead" } else { "pending" };
                        db.execute(
                            "UPDATE webhook_outbox SET attempts = ?1, last_error = ?2, \
                             next_try_at = ?3, status = ?4 WHERE id = ?5",
                            rusqlite::params![new_att, e, now as i64 + delay, status, row.id],
                        )
                    }
                };
                drop(wr); // 回写失败=下 tick 重扫自愈（at-least-once 容许重投）
                drop(db);
            }
        }
    })
}

fn row_to_due(r: &rusqlite::Row<'_>) -> rusqlite::Result<DueRow> {
    Ok(DueRow {
        id: r.get(0)?,
        url: r.get(2)?, // 列 1=o.member_id 不回写不读，跳
        msg_id: r.get(3)?,
        attempts: r.get(4)?,
        gid: r.get(5)?,
        body: r.get(6)?,
        level: r.get(7)?,
        from_member_id: r.get(8)?,
        from_name: r.get(9)?,
        gname: r.get(10)?,
        to_name: r.get(11)?,
    })
}
