//! axum 路由装配：healthz + /v1 下 9 个端点（含 lease/lease.release/watch）。状态 = Arc<AppState>。
pub mod auth;
pub mod routes;

use std::sync::Arc;

use axum::routing::{get, post};

use crate::state::AppState;

pub fn router(state: Arc<AppState>) -> axum::Router {
    axum::Router::new()
        .route("/healthz", get(routes::healthz))
        .route("/v1/groups", post(routes::create_group))
        .route("/v1/groups/{gid}/members", post(routes::join))
        .route(
            "/v1/groups/{gid}/messages",
            get(routes::get_messages).post(routes::post_message),
        )
        .route("/v1/groups/{gid}/acks", post(routes::post_ack))
        .route("/v1/groups/{gid}/status", get(routes::status))
        .route("/v1/groups/{gid}/lease", post(routes::lease_acquire))
        .route("/v1/groups/{gid}/lease/release", post(routes::lease_release))
        .route("/v1/groups/{gid}/watch", get(routes::watch))
        .with_state(state)
}
