//! 7 个 handler：全部 Json 进出；DB 一律经 `state.db.lock().await`（单写者 by design）。
//! store 错误经 ApiError 的 IntoResponse 自动输出 {"error": code}。
use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};
use crate::http::auth::MemberCtx;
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
}

#[derive(Deserialize)]
pub struct AckReq {
    pub message_id: i64,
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
    Ok(Json(json!({ "member_id": m.id, "secret": secret, "group_id": m.group_id })))
}

pub async fn post_message(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
    Json(req): Json<MsgReq>,
) -> ApiResult<Json<Value>> {
    let db = state.db.lock().await;
    let m = crate::store::messages::send(
        &db,
        ctx.member_id,
        req.to,
        req.level,
        req.body,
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
    Ok(Json(json!({})))
}

pub async fn status(
    State(state): State<Arc<AppState>>,
    ctx: MemberCtx,
) -> ApiResult<Json<Value>> {
    // 心跳已在 require_member 完成（鉴权即活动）。
    let db = state.db.lock().await;
    let now_ms = state.clock.now_ms() as i64;
    let mut arr = Vec::new();
    for m in crate::store::members::list_members(&db, &ctx.gid)? {
        let unread = crate::store::messages::unread_count(&db, &ctx.gid, m.id)?;
        arr.push(json!({
            "id": m.id,
            "name": m.name,
            "kind": m.kind,
            "online": m.last_seen_at.is_some_and(|t| now_ms - t <= 90_000),
            "unread": unread,
        }));
    }
    Ok(Json(json!({ "group_id": ctx.gid, "members": arr })))
}
