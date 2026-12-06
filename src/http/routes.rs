//! 25 个 handler：全部 Json 进出；DB 一律经 `state.db.lock().await`（单写者 by design）。
//! 例外：watch/stream 长轮询按轮次取锁（每轮 lock→读→drop→sleep），绝不持锁跨 sleep。
//! store 错误经 ApiError 的 IntoResponse 自动输出 {"error": code}。
use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::http::auth::MemberCtx;
// P2-5：同名 Json 包装收编 422 旁路（crate::http::json），import 即全端点生效。
use crate::http::json::Json;
use crate::state::AppState;

#[derive(Deserialize)]
pub struct CreateGroupReq {
    pub name: String,
}

#[derive(Deserialize)]
pub struct JoinReq {
    pub invite: String,
    pub name: String,
    pub kind: String,
}

#[derive(Deserialize)]
pub struct MsgReq {
    pub body: String,
    #[serde(default)]
    pub to: Option<i64>,
    #[serde(default)]
    pub level: i64,
    /// P3-2 跨群投递：Some(目标群 gid)=同名即同实体 forward；缺省=普通 send（零行为变化）。
    #[serde(default)]
    pub target_group: Option<String>,
}

#[derive(Deserialize)]
pub struct AckReq {
    pub message_id: i64,
}

#[derive(Deserialize)]
pub struct LeaseReq {
    pub holder_id: String,
    #[serde(default)]
    pub ttl_ms: Option<i64>,
}

#[derive(Deserialize)]
pub struct ReleaseReq {
    pub holder_id: String,
}

pub async fn healthz() -> Json<Value> {
    Json(json!("ok"))
}

pub async fn create_group(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateGroupReq>,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let g = crate::store::groups::create_group(&db, &req.name, &*state.clock)?;
    // 埋点失败语义（P1-5 定案）：主操作成功而审计写失败 → 整体 500（宁过报不漏报）。
    crate::store::audit::record(
        &db,
        &*state.clock,
        &g.id,
        None,
        crate::store::audit::action::GROUP_CREATE,
        json!({"name": req.name}),
    )?;
    Ok(Json(json!({ "group_id": g.id, "invite_token": g.invite_token })))
}

pub async fn join(
    State(state): State<Arc<AppState>>,
    Json(req): Json<JoinReq>,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let (m, secret) = crate::store::members::join(
        &db,
        &req.invite,
        &req.name,
        &req.kind,
        &*state.clock,
    )?;
    crate::store::audit::record(
        &db,
        &*state.clock,
        &m.group_id,
        Some(m.id),
        crate::store::audit::action::JOIN,
        json!({"name": req.name, "kind": req.kind}),
    )?;
    Ok(Json(json!({ "member_id": m.id, "secret": secret, "group_id": m.group_id })))
}

pub async fn post_message(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<MsgReq>,
) -> ApiResult<Json<Value>> {
    // 红线（INV08）：审计只记 body 字节数，正文一字不进 audit 表——先取 size 再 move body。
    let size = req.body.len() as i64;
    let db = state.db.lock().await;
    // P3-2 跨群分支：独立代码路径（store::send_forwarded 校验+落行+fan-out），普通 send 零改动。
    if let Some(dst) = &req.target_group {
        let m = crate::store::messages::send_forwarded(
            &db,
            &ctx.gid,
            dst,
            ctx.member_id,
            req.to,
            req.level,
            &req.body,
            &*state.clock,
        )?;
        // 审计成对（契约 5）：A=forward 锚 B 行 id，B=send 与普通埋点同形制；上面 `?` 早退 ⇒ 404/400/429 零留痕。
        crate::store::audit::record(
            &db,
            &*state.clock,
            &ctx.gid,
            Some(ctx.member_id),
            crate::store::audit::action::FORWARD,
            json!({"target_group": dst, "msg_in_target": m.id}),
        )?;
        crate::store::audit::record(
            &db,
            &*state.clock,
            dst,
            Some(m.from_member_id),
            crate::store::audit::action::SEND,
            json!({"msg_id": m.id, "to": m.to_member_id, "level": m.level, "size": size}),
        )?;
        return Ok(Json(json!({ "message_id": m.id, "forwarded_to": dst })));
    }
    let m = crate::store::messages::send(
        &db,
        ctx.member_id,
        req.to,
        req.level,
        req.body,
        &*state.clock,
    )?;
    crate::store::audit::record(
        &db,
        &*state.clock,
        &m.group_id,
        Some(ctx.member_id),
        crate::store::audit::action::SEND,
        json!({"msg_id": m.id, "to": m.to_member_id, "level": m.level, "size": size}),
    )?;
    // P2-2（D-P2-b）：webhook 入队与 send **同一临界区**（db guard 至此未释放）——
    // enqueue 失败经 `?` 上抛，send 整体 500：outbox 账本与 messages 账本一致，
    // 不存在"消息已落库但通知永久失踪"的窗口。
    crate::store::notify::enqueue_for_message(
        &db,
        &m.group_id,
        m.id,
        ctx.member_id,
        m.to_member_id,
        &*state.clock,
    )?;
    Ok(Json(json!({ "message_id": m.id })))
}

pub async fn get_messages(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    // ack 缺省 true；仅认 "true"/"false"，其余值一律 400——静默消费位点（INV01 语境）危险。
    let ack = match q.get("ack").map(String::as_str) {
        None | Some("true") => true,
        Some("false") => false,
        _ => return Err(ApiError::BadRequest),
    };
    let db = state.db.lock().await;
    let msgs = crate::store::messages::poll(&db, &ctx.gid, ctx.member_id, ack, &*state.clock)?;
    Ok(Json(json!({ "messages": msgs })))
}

pub async fn post_ack(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<AckReq>,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    crate::store::messages::ack_one(&db, &ctx.gid, ctx.member_id, req.message_id, &*state.clock)?;
    // mode 现只有 "one"（单条 ack 端点）；"all" 为批量 ack 预留值（当前无端点，见 DECISIONS）。
    crate::store::audit::record(
        &db,
        &*state.clock,
        &ctx.gid,
        Some(ctx.member_id),
        crate::store::audit::action::ACK,
        json!({"msg_ids": [req.message_id], "mode": "one"}),
    )?;
    Ok(Json(json!({})))
}

pub async fn lease_acquire(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<LeaseReq>,
) -> ApiResult<Json<Value>> {
    let ttl = req.ttl_ms.unwrap_or(crate::store::leases::DEFAULT_LEASE_TTL_MS);
    let db = state.db.lock().await;
    let l = crate::store::leases::acquire(&db, &ctx.gid, ctx.member_id, &req.holder_id, ttl, &*state.clock)?;
    // 409 被拒不审计：失败路径经 `?` 直接返回，动作痕只留给真正发生过的操作。
    crate::store::audit::record(
        &db,
        &*state.clock,
        &ctx.gid,
        Some(ctx.member_id),
        crate::store::audit::action::LEASE_ACQUIRE,
        json!({"holder_id": req.holder_id}),
    )?;
    Ok(Json(json!({ "expires_at": l.expires_at })))
}

pub async fn lease_release(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<ReleaseReq>,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    crate::store::leases::release(&db, &ctx.gid, ctx.member_id, &req.holder_id, &*state.clock)?;
    crate::store::audit::record(
        &db,
        &*state.clock,
        &ctx.gid,
        Some(ctx.member_id),
        crate::store::audit::action::LEASE_RELEASE,
        json!({"holder_id": req.holder_id}),
    )?;
    Ok(Json(json!({})))
}

/// watch 长轮询（CLI/服务器 agent 收信主通道）：以租约实现"一格一哨"排队——
/// 同一成员并发 watch，第二个 holder 直接 409 lease_held，客户端退避重试。
/// 每轮自续租（同 holder 恒 Ok）：持有者死亡→停止续租→TTL 过期→他人可接管。
/// 等待预算用 std::time::Instant 墙钟 deadline，仅作循环退出条件，非业务时间源
/// （业务时间——lease/last_seen——全程走注入 Clock）。
/// 锁纪律：每轮迭代 lock→poll→drop 块结束自动释放，绝不持锁跨 sleep。
pub async fn watch(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let holder = q.get("holder").map(String::as_str).unwrap_or("");
    if holder.is_empty() {
        return Err(ApiError::BadRequest); // 缺/空 holder 必填（trim 空由 store 再拦一层）
    }
    // timeout 严格解析：沿用 ?ack 纪律，乱值一律 400；有限性必查——NaN/inf 进
    // Duration::from_secs_f64 会 panic。缺省 20s，clamp 0.05..60。
    let timeout = match q.get("timeout") {
        None => 20.0,
        Some(s) => s.parse::<f64>().map_err(|_| ApiError::BadRequest)?,
    };
    if !timeout.is_finite() {
        return Err(ApiError::BadRequest);
    }
    let timeout = timeout.clamp(0.05, 60.0);
    let timeout_ms = (timeout * 1000.0) as i64;
    // TTL 盖住整段预算：循环最跑 timeout 秒 + 尾部迭代余量，2×timeout（≥5s）后必过期。
    let ttl = (timeout_ms * 2).max(5_000);
    {
        let db = state.db.lock().await;
        crate::store::leases::acquire(&db, &ctx.gid, ctx.member_id, holder, ttl, &*state.clock)?;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(timeout);
    loop {
        let got = {
            let db = state.db.lock().await;
            crate::store::messages::poll(&db, &ctx.gid, ctx.member_id, true, &*state.clock)?
        }; // db 在此 drop——下面要 sleep
        if !got.is_empty() {
            return Ok(Json(json!({ "messages": got })));
        }
        if std::time::Instant::now() >= deadline {
            return Ok(Json(json!({ "messages": [] })));
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        {
            let db = state.db.lock().await;
            crate::store::leases::acquire(&db, &ctx.gid, ctx.member_id, holder, ttl, &*state.clock)?;
        }
    }
}

/// stream 长轮询（P2-1 D-P2-a，GUI 实时底座）：免租约只读流——store::stream 不碰
/// cursors，与 poll 位点（INV01）完全隔离，也无 watch 的"一格一哨"排队。
/// after 必填（缺失/非数字/负数→400）且每轮取同一入参值——无位点漂移，客户端自持游标。
/// timeout 缺省 25s，严格解析同 watch（非数字/非有限→400），clamp 0.05..=60。
/// 等待预算用 std::time::Instant 墙钟 deadline，仅作循环退出条件，非业务时间源。
/// 锁纪律：每轮 lock→stream→drop，绝不持锁跨 sleep（承 watch 同款注释）。
pub async fn stream_messages(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let after = q
        .get("after")
        .ok_or(ApiError::BadRequest)?
        .parse::<i64>()
        .map_err(|_| ApiError::BadRequest)?;
    if after < 0 {
        return Err(ApiError::BadRequest);
    }
    // timeout 严格解析：同 watch——乱值一律 400；有限性必查，NaN/inf 进
    // Duration::from_secs_f64 会 panic。缺省 25s，clamp 0.05..=60。
    let timeout = match q.get("timeout") {
        None => 25.0,
        Some(s) => s.parse::<f64>().map_err(|_| ApiError::BadRequest)?,
    };
    if !timeout.is_finite() {
        return Err(ApiError::BadRequest);
    }
    let timeout = timeout.clamp(0.05, 60.0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(timeout);
    loop {
        let got = {
            let db = state.db.lock().await;
            crate::store::messages::stream(&db, &ctx.gid, ctx.member_id, after)?
        }; // db 在此 drop——下面要 sleep
        if !got.is_empty() {
            return Ok(Json(json!({ "messages": got })));
        }
        if std::time::Instant::now() >= deadline {
            return Ok(Json(json!({ "messages": [] })));
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

pub async fn status(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
) -> ApiResult<Json<Value>> {
    // 心跳已在 require_member 完成（鉴权即活动）。
    let db = state.db.lock().await;
    let now_ms = state.clock.now_ms() as i64;
    // P2-5：online 窗动态化（settings.online_window_s 秒，缺键回退 90）；
    // 判定在既有取锁段内完成，不新增取锁。`<=` 含端点承硬编码期语义不变。
    let window_ms = crate::store::setting_i64(
        &db,
        "online_window_s",
        crate::store::DEFAULT_ONLINE_WINDOW_S,
    ) * 1000;
    // INV07：请求者自己的 block 挂账（我发出未闭环），与每成员欠账共用本次锁。
    let awaiting = crate::store::messages::blocks_awaited_as_sender(&db, &ctx.gid, ctx.member_id)?
        .into_iter()
        .map(|(id, to)| json!({ "msg_id": id, "to": to }))
        .collect::<Vec<_>>();
    let mut arr = Vec::new();
    for m in crate::store::members::list_members(&db, &ctx.gid)? {
        let unread = crate::store::messages::unread_count(&db, &ctx.gid, m.id)?;
        // N+1 查询（成员数十级）by design，不优化成 JOIN；复用同一次 db.lock()。
        let lease = crate::store::leases::held_by(&db, &ctx.gid, m.id, &*state.clock)?;
        // INV07：该成员作为接收者的 block 欠账——同款 N+1，请求者视角看全组欠账。
        let pending_blocks = crate::store::messages::blocks_pending_as_receiver(&db, &ctx.gid, m.id)?;
        let mut row = json!({
            "id": m.id,
            "name": m.name,
            "kind": m.kind,
            "online": m.last_seen_at.is_some_and(|t| now_ms - t <= window_ms),
            "unread": unread,
            "last_seen": m.last_seen_at,
            "watching": lease.is_some(),
            "watch_holder": lease.as_ref().map(|l| l.holder_id.clone()),
            "pending_blocks": pending_blocks,
        });
        // D-READ-e（B 裁定终形）：他人行加 my_unread_by_them=我发的、对方**可见**且无
        // msg_reads 行的条数——可见性过滤 `(to IS NULL OR to=them)` 排除他人间 DM，
        // 根治新成员/局外成员"不可见却永久挂账且无法 ack"死账（与 D-READ-b 回填域统一）。
        if m.id != ctx.member_id {
            let mu: i64 = db.query_row(
                "SELECT COUNT(*) FROM messages m WHERE m.group_id=?1 AND m.from_member_id=?2 \
                 AND (m.to_member_id IS NULL OR m.to_member_id = ?3) AND NOT EXISTS \
                 (SELECT 1 FROM msg_reads r WHERE r.message_id=m.id AND r.member_id=?3)",
                rusqlite::params![&ctx.gid, ctx.member_id, m.id],
                |r| r.get(0),
            )?;
            row["my_unread_by_them"] = json!(mu);
        }
        arr.push(row);
    }
    Ok(Json(json!({ "group_id": ctx.gid, "members": arr, "awaiting_reply": awaiting })))
}

/// admin 鉴权（P1-5 定案，P2-6 起两 admin 端点共用唯一入口）：settings 键
/// `admin_token` 未配置→503 admin_not_configured（先于比对）；Bearer 常数时间
/// 比对不符→401 admin_unauthorized。调用方须已持 db 锁。
/// INV12：此函数是 admin_token 明文唯一消费点，读值禁转写响应/审计。
fn require_admin(db: &rusqlite::Connection, headers: &axum::http::HeaderMap) -> ApiResult<()> {
    let stored = crate::store::setting_str(db, "admin_token").ok_or(ApiError::AdminNotConfigured)?;
    let bearer = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !crate::store::members::constant_time_eq(&stored, bearer) {
        return Err(ApiError::AdminUnauthorized);
    }
    Ok(())
}

/// GET /v1/audit（P1-5）：管理查询端点，**不走 MemberCtx**——admin 是独立鉴权路径。
/// 凭据 = settings 键 `admin_token`（本任务新增键；未配置→503 admin_not_configured）。
/// Bearer token 常数时间比对（复用 store::members::constant_time_eq 手法）→ 401 admin_unauthorized。
/// 读取成功本身追加一行 audit_read（gid 特例记 "*"，见 DECISIONS），**在响应数据读取之后写入**：
/// 首次查询的返回里不含自己的 audit_read 行。
pub async fn audit_list(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    // 参数校验先于取锁/鉴权（400 与 401/503 各自独立可测）。
    let limit = match q.get("limit") {
        None => 50,
        Some(raw) => {
            let v: i64 = raw
                .parse()
                .map_err(|_| ApiError::BadRequest)?;
            if v < 1 {
                return Err(ApiError::BadRequest);
            }
            v.min(crate::store::audit::MAX_LIMIT)
        }
    };
    let before_id = match q.get("before_id") {
        None => None,
        Some(raw) => Some(raw.parse::<i64>().map_err(|_| ApiError::BadRequest)?),
    };
    let gid = q.get("gid").map(String::as_str);

    let db = state.db.lock().await;
    require_admin(&db, &headers)?;
    let entries = crate::store::audit::list(&db, gid, limit, before_id)?;
    // 读后写入（钉死语义）：全组查询 gid=None → 审计行记 "*"（audit.gid NOT NULL 特例约定）。
    crate::store::audit::record(
        &db,
        &*state.clock,
        gid.unwrap_or("*"),
        None,
        crate::store::audit::action::AUDIT_READ,
        json!({"limit": limit}),
    )?;
    Ok(Json(json!({ "entries": entries })))
}

/// POST /v1/groups/{gid}/invite/reset（P2-6）：admin 换发邀请码，旧码即刻失效。
/// 鉴权= require_admin 唯一路线；鉴权先于群存在性检查（401 与 404 分离可测）。
/// 审计埋点：member_id=null（admin 动作无成员主体），主体记 detail.by。
pub async fn invite_reset(
    State(state): State<Arc<AppState>>,
    Path(gid): Path<String>,
    headers: axum::http::HeaderMap,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    require_admin(&db, &headers)?;
    let token = crate::store::groups::regenerate_invite(&db, &gid, &*state.clock)?;
    crate::store::audit::record(
        &db,
        &*state.clock,
        &gid,
        None,
        crate::store::audit::action::INVITE_RESET,
        json!({"by": "admin"}),
    )?;
    Ok(Json(json!({ "invite_token": token })))
}

/// P1-6 资源登记请求体：{"type":str,"value":str,"note"?:str}。type 是关键字故 r#type。
#[derive(Deserialize)]
pub struct LockReq {
    pub r#type: String,
    pub value: String,
    #[serde(default)]
    pub note: Option<String>,
}

/// 释放端点路径参数：只声明 id 字段（serde 忽略 gid——组归属校验在 store 里做）。
/// 用 String 再手工 parse 而非 Path<i64>：非数字须走 ApiError → 400 bad_request
/// （axum 默认 rejection 不过我们的错误契约）。
#[derive(Deserialize)]
pub struct LockPath {
    id: String,
}

/// POST /v1/groups/{gid}/locks（P1-6 INV06）：登记实物资源，同键活跃即 409。
/// 成功留痕 detail={id,type,value}——value 是资源标识符非消息正文，可入审计
/// （裁定见 DECISIONS）；400/409 被拒经 `?` 早返回，与 lease 同律不留痕。
pub async fn lock_register(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<LockReq>,
) -> ApiResult<Json<crate::store::resources::Resource>> {
    let db = state.db.lock().await;
    let res = crate::store::resources::register(
        &db,
        &ctx.gid,
        ctx.member_id,
        &req.r#type,
        &req.value,
        req.note.as_deref(),
        &*state.clock,
    )?;
    crate::store::audit::record(
        &db,
        &*state.clock,
        &ctx.gid,
        Some(ctx.member_id),
        crate::store::audit::action::RESOURCE_REGISTER,
        json!({"id": res.id, "type": res.rtype, "value": res.rvalue}),
    )?;
    Ok(Json(res))
}

/// GET /v1/groups/{gid}/locks：活跃资源清单（released_at IS NULL，id 升序）。
pub async fn lock_list(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let resources = crate::store::resources::list(&db, &ctx.gid)?;
    Ok(Json(json!({ "resources": resources })))
}

/// POST /v1/groups/{gid}/locks/{id}/release（P1-6 INV06）：释放唯一入口=登记人本人。
/// 404（不存在/gid 不符/已释放）与 403（非本人）被拒不留痕；成功留痕 {id}，响应 {}。
pub async fn lock_release(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Path(p): Path<LockPath>,
) -> ApiResult<Json<Value>> {
    let id: i64 = p.id.parse().map_err(|_| ApiError::BadRequest)?;
    let db = state.db.lock().await;
    crate::store::resources::release(&db, &ctx.gid, id, ctx.member_id, &*state.clock)?;
    crate::store::audit::record(
        &db,
        &*state.clock,
        &ctx.gid,
        Some(ctx.member_id),
        crate::store::audit::action::RESOURCE_RELEASE,
        json!({"id": id}),
    )?;
    Ok(Json(json!({})))
}

/// P1-7 限额修改请求体：至少含一键（`{}`→400）。P2-2 扩 webhook_allow_private
/// （值仅 "0"/"1"，SSRF 私网闸开关，读取端回退 "1"=放行，不加 001 seed 行——见 DECISIONS）；
/// P2-5 收编双债：未知键经 flatten 收集、非空即 400（原静默忽略）+ online_window_s 第四限额键；
/// P2-6.5 第五键 admin_token=write-only 秘密键（INV12，语义见 patch_settings doc）。
/// P3-6 第六键 allow_invite_share="0"/"1"（邀请码展示策略闸，缺键回退 "1"=开，
/// 缺键形态同 webhook_allow_private；遮蔽语义与"无成员回显面"实态见 DECISIONS）。
#[derive(Deserialize)]
pub struct PatchSettingsReq {
    #[serde(default)]
    pub rate_limit_per_min: Option<i64>,
    #[serde(default)]
    pub message_max_bytes: Option<i64>,
    #[serde(default)]
    pub webhook_allow_private: Option<String>,
    #[serde(default)]
    pub online_window_s: Option<i64>,
    #[serde(default)]
    pub allow_invite_share: Option<String>,
    #[serde(default, deserialize_with = "de_admin_token_field")]
    pub admin_token: Option<Option<String>>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}
/// serde 律同 de_url_field（键存在才被调）：缺键=None（不动），显式 null=Some(None)
/// （清除），串=Some(Some(s))；其余类型 Err→json.rs 统一折 400 bad_request。
fn de_admin_token_field<'de, D>(d: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => Ok(Some(None)),
        serde_json::Value::String(s) => Ok(Some(Some(s))),
        _ => Err(serde::de::Error::custom("admin_token must be string or null")),
    }
}

/// PATCH /v1/groups/{gid}/settings（P1-7）：运行时改限额。**全局限额语义**——
/// settings 表无 gid 列，所有群共用（路由挂组域仅为 MemberCtx 鉴权 + 审计定位，
/// per-group 拆分留 P2，见 DECISIONS）；P1 任何成员可改，audit 留痕即控。
/// 校验先于写入（INV09）：空 body 或任一越界→400 且一个键都不写（无半改动态）；
/// 范围钉死 rate 1..=10000、bytes 1024..=1048576、online_window_s 5..=3600（闭区间）。
/// 成功每键一行
/// setting_change 审计（old=写入前生效值，缺键时=回退默认），写入序固定
/// rate→bytes→wap→online_window_s→allow_invite_share→admin_token（审计行序确定，场景测试钉死）。被拒 400 不留痕（承 P1-5 律）。
/// 响应=六键完整生效快照（含未改键）。admin_token 为 write-only 秘密键（P2-6.5/INV12）：
/// 空串或显式 null=清除（DELETE 行），非空=设置（字符数 16..=256），快照回显恒 "***"/null，
/// 该键审计 detail 只记 {"key","changed":true} 无 old/new。
/// P3-6 第六键 allow_invite_share：邀请码展示策略闸（"0"/"1"，缺键回退 "1"）。实态=成员响应面
/// 本无 invite_token 回显点（仅建群一次性+admin reset，见 DECISIONS）——键 0 下 join 不受闸
/// （遮蔽非作废），reset 不受闸（admin 功能前提）；闸=未来任何 invite 展示面的强制遮蔽点。
pub async fn patch_settings(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<PatchSettingsReq>,
) -> ApiResult<Json<Value>> {
    // 校验为纯函数判定，先于取锁——拒绝不占写锁。
    // P2-5 严格白名单：未知键（flatten 落 extra）非空即 400，整体零写痕（INV09 同律）。
    if !req.extra.is_empty() {
        return Err(ApiError::BadRequest);
    }
    if req.rate_limit_per_min.is_none()
        && req.message_max_bytes.is_none()
        && req.webhook_allow_private.is_none()
        && req.online_window_s.is_none()
        && req.allow_invite_share.is_none()
        && req.admin_token.is_none()
    {
        return Err(ApiError::BadRequest); // 至少含一键
    }
    if req.rate_limit_per_min.is_some_and(|v| !(1..=10_000).contains(&v)) {
        return Err(ApiError::BadRequest);
    }
    if req.message_max_bytes.is_some_and(|v| !(1024..=1_048_576).contains(&v)) {
        return Err(ApiError::BadRequest);
    }
    // P2-2 第三键：值域钉死 "0"/"1"，其余 400 且零写痕（校验先于写入=INV09 同律）
    if req.webhook_allow_private.as_deref().is_some_and(|v| v != "0" && v != "1") {
        return Err(ApiError::BadRequest);
    }
    // P2-5 第四键：online 窗口秒数，闭区间 5..=3600（下限防 1s 抖动闪断，上限 1h）
    if req.online_window_s.is_some_and(|v| !(5..=3600).contains(&v)) {
        return Err(ApiError::BadRequest);
    }
    // P3-6 第六键：值域钉死 "0"/"1"，其余 400 零写痕（INV09 同律）
    if req.allow_invite_share.as_deref().is_some_and(|v| v != "0" && v != "1") {
        return Err(ApiError::BadRequest);
    }
    // P2-6.5 第五键：清除路（显式 null/空串）无长度校验；非空=字符数 16..=256 闭区间，
    // 越界 400 整体零写痕（校验先于取锁，INV09 同律）。
    if let Some(Some(s)) = &req.admin_token {
        if !s.is_empty() && !(16..=256).contains(&s.chars().count()) {
            return Err(ApiError::BadRequest);
        }
    }
    let db = state.db.lock().await;
    if let Some(new) = req.rate_limit_per_min {
        let old = crate::store::setting_i64(
            &db,
            "rate_limit_per_min",
            crate::store::DEFAULT_RATE_LIMIT_PER_MIN,
        );
        crate::store::set_setting_i64(&db, "rate_limit_per_min", new)?;
        crate::store::audit::record(
            &db,
            &*state.clock,
            &ctx.gid,
            Some(ctx.member_id),
            crate::store::audit::action::SETTING_CHANGE,
            json!({"key": "rate_limit_per_min", "old": old, "new": new}),
        )?;
    }
    if let Some(new) = req.message_max_bytes {
        let old = crate::store::setting_i64(
            &db,
            "message_max_bytes",
            crate::store::DEFAULT_MESSAGE_MAX_BYTES,
        );
        crate::store::set_setting_i64(&db, "message_max_bytes", new)?;
        crate::store::audit::record(
            &db,
            &*state.clock,
            &ctx.gid,
            Some(ctx.member_id),
            crate::store::audit::action::SETTING_CHANGE,
            json!({"key": "message_max_bytes", "old": old, "new": new}),
        )?;
    }
    if let Some(new) = req.webhook_allow_private.as_deref() {
        // 缺键时 old=回退默认 "1"（与 set_notify 读取端同路；无 seed 行，见 DECISIONS）
        let old = crate::store::setting_str(&db, "webhook_allow_private")
            .unwrap_or_else(|| "1".to_string());
        crate::store::notify::put_setting_str(&db, "webhook_allow_private", new)?;
        crate::store::audit::record(
            &db,
            &*state.clock,
            &ctx.gid,
            Some(ctx.member_id),
            crate::store::audit::action::SETTING_CHANGE,
            json!({"key": "webhook_allow_private", "old": old, "new": new}),
        )?;
    }
    if let Some(new) = req.online_window_s {
        // P2-5 第四键：写入/审计与前键同形；缺键 old=回退默认 90（无 seed 行，同 wap 裁定）
        let old = crate::store::setting_i64(
            &db,
            "online_window_s",
            crate::store::DEFAULT_ONLINE_WINDOW_S,
        );
        crate::store::set_setting_i64(&db, "online_window_s", new)?;
        crate::store::audit::record(
            &db,
            &*state.clock,
            &ctx.gid,
            Some(ctx.member_id),
            crate::store::audit::action::SETTING_CHANGE,
            json!({"key": "online_window_s", "old": old, "new": new}),
        )?;
    }
    if let Some(new) = req.allow_invite_share.as_deref() {
        // P3-6 第六键：缺键 old=回退默认 "1"（无 seed 行，同 wap 裁定）；写入序第四限额键后、admin_token 前
        let old = crate::store::setting_str(&db, "allow_invite_share")
            .unwrap_or_else(|| "1".to_string());
        crate::store::notify::put_setting_str(&db, "allow_invite_share", new)?;
        crate::store::audit::record(
            &db,
            &*state.clock,
            &ctx.gid,
            Some(ctx.member_id),
            crate::store::audit::action::SETTING_CHANGE,
            json!({"key": "allow_invite_share", "old": old, "new": new}),
        )?;
    }
    // P2-6.5 第五键 admin_token（写入序固定第五，审计行序确定承四键律）：
    // INV12 站点——audit detail 无 old/new（明文禁入审计）；清除=DELETE 行而非写
    // 空值（空值行会被空 Bearer 在 constant_time_eq 穿透，见 store::delete_setting）。
    if let Some(at) = &req.admin_token {
        match at.as_deref().filter(|s| !s.is_empty()) {
            Some(v) => crate::store::set_setting_str(&db, "admin_token", v)?,
            None => crate::store::delete_setting(&db, "admin_token")?,
        }
        crate::store::audit::record(
            &db,
            &*state.clock,
            &ctx.gid,
            Some(ctx.member_id),
            crate::store::audit::action::SETTING_CHANGE,
            json!({"key": "admin_token", "changed": true}),
        )?;
    }
    // 完整生效快照：读回（缺键时=回退默认，与 send 实际执行值同路）。
    // INV12：admin_token 不回显明文——已配置恒 "***"、未配置 null（明文唯一读端=require_admin）。
    Ok(Json(json!({
        "rate_limit_per_min": crate::store::setting_i64(
            &db,
            "rate_limit_per_min",
            crate::store::DEFAULT_RATE_LIMIT_PER_MIN
        ),
        "message_max_bytes": crate::store::setting_i64(
            &db,
            "message_max_bytes",
            crate::store::DEFAULT_MESSAGE_MAX_BYTES
        ),
        "webhook_allow_private": crate::store::setting_str(&db, "webhook_allow_private")
            .unwrap_or_else(|| "1".to_string()),
        "online_window_s": crate::store::setting_i64(
            &db,
            "online_window_s",
            crate::store::DEFAULT_ONLINE_WINDOW_S
        ),
        "allow_invite_share": crate::store::setting_str(&db, "allow_invite_share")
            .unwrap_or_else(|| "1".to_string()),
        "admin_token": crate::store::setting_str(&db, "admin_token").map(|_| "***"),
    })))
}

// ── P2-2（D-P2-b/c）：webhook 通知注册 + 死信可观测 ──────────────────────────

/// 注册请求体：url 键**必填**（显式 null=注销）。双 Option 区分"缺键"
/// （serde default→外层 None→400）与"显式 null"（Some(None)→注销路径）。
#[derive(Deserialize)]
pub struct NotifyReq {
    #[serde(default, deserialize_with = "de_url_field")]
    pub url: Option<Option<String>>,
}
/// serde 律：Option 字段遇 null 一律吞成 None（缺键/显式 null 不可辨）。
/// deserialize_with 仅在键存在时被调→自管 null 语义：缺键=None，null=Some(None)，串=Some(Some(s))。
fn de_url_field<'de, D>(d: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => Ok(Some(None)),
        serde_json::Value::String(s) => Ok(Some(Some(s))),
        _ => Err(serde::de::Error::custom("url must be string or null")),
    }
}

/// POST /v1/groups/{gid}/notify：注册/注销本人 webhook → {"notify_url": 存值|null}。
pub async fn notify_set(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<NotifyReq>,
) -> ApiResult<Json<Value>> {
    // url 键必填（可显式 null）；缺键 400（de_url_field 判键存在性）。
    let Some(url) = req.url else { return Err(ApiError::BadRequest) };
    let db = state.db.lock().await;
    let stored =
        crate::store::notify::set_notify(&db, &ctx.gid, ctx.member_id, url.as_deref(), &*state.clock)?;
    Ok(Json(json!({ "notify_url": stored })))
}

/// GET /v1/groups/{gid}/notify：回显本人当前注册值（未注册=null）。
pub async fn notify_get(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let url: Option<String> = db
        .query_row(
            "SELECT notify_url FROM members WHERE group_id = ?1 AND id = ?2",
            rusqlite::params![&ctx.gid, ctx.member_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .ok_or(ApiError::MemberNotFound)?;
    Ok(Json(json!({ "notify_url": url })))
}

/// outbox 行的响应结构（本人死信/重试可观测口）。
#[derive(serde::Serialize)]
pub struct OutboxEntry {
    pub msg_id: i64,
    pub status: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub next_try_at: i64,
    pub url: String,
    pub created_at: i64,
}

/// GET /v1/groups/{gid}/notify/outbox?limit=20：本人 outbox 行 created desc（同刻按 id desc）。
/// limit 非数字→400；数值 clamp 1..=100。
pub async fn notify_outbox(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let limit = match q.get("limit") {
        None => 20,
        Some(raw) => raw.parse::<i64>().map_err(|_| ApiError::BadRequest)?.clamp(1, 100),
    };
    let db = state.db.lock().await;
    let mut stmt = db.prepare(
        "SELECT msg_id, status, attempts, last_error, next_try_at, url, created_at \
         FROM webhook_outbox WHERE gid = ?1 AND member_id = ?2 \
         ORDER BY created_at DESC, id DESC LIMIT ?3",
    )?;
    let rows: Vec<OutboxEntry> = stmt
        .query_map(rusqlite::params![&ctx.gid, ctx.member_id, limit], |r| {
            Ok(OutboxEntry {
                msg_id: r.get(0)?,
                status: r.get(1)?,
                attempts: r.get(2)?,
                last_error: r.get(3)?,
                next_try_at: r.get(4)?,
                url: r.get(5)?,
                created_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Json(json!({ "entries": rows })))
}

#[derive(Deserialize)]
pub struct ProgressReq {
    pub text: String,
    #[serde(default)]
    pub pct: Option<i64>,
}

/// POST /v1/groups/{gid}/progress：本人上报 → ProgressRow JSON（200 平惯例，非 201）。
/// 不审计（D-P2-d：高频低危承 poll/watch 律）。
pub async fn progress_report(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<ProgressReq>,
) -> ApiResult<Json<crate::store::progress::ProgressRow>> {
    let db = state.db.lock().await;
    let row = crate::store::progress::report(
        &db,
        &ctx.gid,
        ctx.member_id,
        &req.text,
        req.pct,
        &*state.clock,
    )?;
    Ok(Json(row))
}

/// GET /v1/groups/{gid}/progress：群内每成员最新一条 → {"entries":[...]}（p.id 升序）。
pub async fn progress_list(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let rows = crate::store::progress::latest_per_member(&db, &ctx.gid)?;
    Ok(Json(json!({ "entries": rows })))
}

/// P3-1 时间窗声明请求体：spec_json=合法 JSON 字符串（store 面 parse 校验）；
/// name 缺省=本人名（他人代报暂不支持，见 DECISIONS——声明面最小语义）。
#[derive(Deserialize)]
pub struct WindowPutReq {
    pub spec_json: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// PUT /v1/groups/{gid}/windows：本人值守窗声明（同名 UPSERT=更新）。
/// 400（spec_json 非法/name 空白）经 store `?` 早返回零写痕零审计。
pub async fn window_put(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<WindowPutReq>,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let name = match req.name {
        Some(n) => n,
        None => crate::store::members::get_member(&db, &ctx.gid, ctx.member_id)?.name,
    };
    crate::store::windows::set(
        &db,
        &ctx.gid,
        ctx.member_id,
        &name,
        &req.spec_json,
        &*state.clock,
    )?;
    // 审计 detail 只记 name——spec_json 正文禁入审计面（哨兵串测试钉死）。
    crate::store::audit::record(
        &db,
        &*state.clock,
        &ctx.gid,
        Some(ctx.member_id),
        crate::store::audit::action::WINDOW_SET,
        json!({"name": name}),
    )?;
    Ok(Json(json!({ "ok": true })))
}

/// GET /v1/groups/{gid}/windows：全群窗清单（LEFT JOIN kind，name 升序）→ {"windows":[...]}。
pub async fn window_list(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let rows = crate::store::windows::list(&db, &ctx.gid)?;
    Ok(Json(json!({ "windows": rows })))
}

/// 删除端点路径参数：只声明 name 字段（serde 忽略 gid——同 LockPath 律；
/// `Path<String>` 在双参数路由上报 500 Wrong number of path arguments，禁单值形）。
#[derive(Deserialize)]
pub struct WindowPath {
    name: String,
}

/// DELETE /v1/groups/{gid}/windows/{name}：仅本人窗可删（403 面=删他人窗）；
/// 删无行=200 幂等（lease release 同律）。403/404 被拒不留痕（承 lock_release 律）。
pub async fn window_delete(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Path(p): Path<WindowPath>,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let name = p.name;
    crate::store::windows::delete(&db, &ctx.gid, ctx.member_id, &name)?;
    crate::store::audit::record(
        &db,
        &*state.clock,
        &ctx.gid,
        Some(ctx.member_id),
        crate::store::audit::action::WINDOW_DELETE,
        json!({"name": name}),
    )?;
    Ok(Json(json!({ "ok": true })))
}
