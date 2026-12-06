//! 成员鉴权提取器：X-Pigeon-Member / X-Pigeon-Secret 头 → store::members::auth。
use std::sync::Arc;

use axum::extract::{FromRequestParts, Path};
use axum::http::request::Parts;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// 鉴权通过后的成员上下文。
pub struct MemberCtx {
    pub member_id: i64,
    pub gid: String,
}

/// 校验身份头；通过后顺带 heartbeat——spec 的 online 判据要求 last_seen 随活动推进，
/// 把心跳放在鉴权处则每个认证请求都算活动（status 端点因此无需再单独心跳）。
async fn require_member(
    state: &AppState,
    gid: String,
    headers: &axum::http::HeaderMap,
) -> ApiResult<MemberCtx> {
    let raw = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
    let member_id: i64 = raw("x-pigeon-member")
        .and_then(|v| v.parse().ok())
        .ok_or(ApiError::MemberSecretInvalid)?;
    let secret = raw("x-pigeon-secret").ok_or(ApiError::MemberSecretInvalid)?;
    let db = state.db.lock().await;
    crate::store::members::auth(&db, &gid, member_id, &secret)?;
    crate::store::members::heartbeat(&db, &gid, member_id, &*state.clock)?;
    Ok(MemberCtx { member_id, gid })
}

impl FromRequestParts<Arc<AppState>> for MemberCtx {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        // 只声明 gid 字段：serde 忽略未知键 → 双参数路由（/locks/{id}/release）同样可提。
        // 用此提取器的路由都带 {gid}，Path 提取失败分支实际不可达。
        #[derive(serde::Deserialize)]
        struct GidPath {
            gid: String,
        }
        let gid = Path::<GidPath>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::GroupNotFound)?
            .0
            .gid;
        require_member(state, gid, &parts.headers).await
    }
}
