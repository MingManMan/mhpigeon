//! axum 路由装配：GUI 静态 2 路径 + healthz + /v1 下 19 路径 / 24 method+path 端点（含 lease/lease.release/watch/stream/audit/locks/lock.release/settings/notify/notify.get/notify.outbox/progress/progress.list/windows/window.delete 等）。状态 = Arc<AppState>。
pub mod auth;
pub mod json;
pub mod routes;

use std::sync::Arc;

use axum::response::{Html, IntoResponse};
// delete=顶层函数（windows/{name}）；PUT 面经 MethodRouter::put 方法，无需 import。
use axum::routing::{delete, get, patch, post};

use crate::state::AppState;

const INDEX_HTML: &str = include_str!("static/index.html");

// P2-4a（D-P2-f）：GUI 单文件 SPA 内嵌。no-store=凭证页绝不允许任何缓存层
// （中间代理/浏览器回出旧 secret 展示态）；两路径同 handler，测试钉逐字相等。
async fn index_html() -> impl IntoResponse {
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Html(INDEX_HTML),
    )
}

pub fn router(state: Arc<AppState>) -> axum::Router {
    axum::Router::new()
        .route("/", get(index_html))
        .route("/index.html", get(index_html))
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
        // P2-1（D-P2-a）：免租约只读流，stream 不碰位点
        .route("/v1/groups/{gid}/stream", get(routes::stream_messages))
        // P1-6（INV06）：资源登记/清单/释放。对外路由名 locks（锁位/授权槽语义），
        // 表名 resources——对应关系记 DECISIONS。
        .route("/v1/groups/{gid}/locks", get(routes::lock_list).post(routes::lock_register))
        .route("/v1/groups/{gid}/locks/{id}/release", post(routes::lock_release))
        // P1-5：全局管理路径，admin Bearer token 独立鉴权（handler 内完成），无 MemberCtx。
        .route("/v1/audit", get(routes::audit_list))
        // P2-6：admin 换发邀请码（require_admin 唯一鉴权路线）。
        .route("/v1/groups/{gid}/invite/reset", post(routes::invite_reset))
        // P1-7（INV09）：限额运行时修改。全局生效语义（settings 无 gid 列），
        // 组域路由仅为鉴权上下文+审计定位，见 DECISIONS。
        .route("/v1/groups/{gid}/settings", patch(routes::patch_settings))
        // P2-2（D-P2-b/c）：webhook 通知注册 + 死信可观测
        .route("/v1/groups/{gid}/notify", get(routes::notify_get).post(routes::notify_set))
        .route("/v1/groups/{gid}/notify/outbox", get(routes::notify_outbox))
        // P2-3：进度上报（GUI 视图源，D-P2-d 不审计）
        .route(
            "/v1/groups/{gid}/progress",
            get(routes::progress_list).post(routes::progress_report),
        )
        // P3-1：时间窗值守声明（纯声明面零行为耦合；删=仅本人窗，见 DECISIONS）
        .route(
            "/v1/groups/{gid}/windows",
            get(routes::window_list).put(routes::window_put),
        )
        .route("/v1/groups/{gid}/windows/{name}", delete(routes::window_delete))
        .with_state(state)
}
