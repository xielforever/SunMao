//! API 路由定义
//!
//! 集中定义所有 API 端点，是前后端契约的唯一真实来源。

use crate::app_state::AppState;
use crate::handlers;
use axum::routing::{delete, get, post};
use axum::Router;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

/// 创建应用路由
pub fn create_router(state: AppState) -> Router {
    // API 路由
    let api_routes = Router::new()
        // 项目管理
        .route("/projects", get(handlers::projects::list).post(handlers::projects::create))
        .route("/projects/{id}", get(handlers::projects::get).put(handlers::projects::update).delete(handlers::projects::remove))
        // Pipeline 管理
        .route("/projects/{project_id}/pipelines", get(handlers::pipelines::list).post(handlers::pipelines::create))
        .route("/pipelines/{id}", get(handlers::pipelines::get).put(handlers::pipelines::update).delete(handlers::pipelines::remove))
        // 构建管理
        .route("/pipelines/{pipeline_id}/builds", get(handlers::builds::list))
        .route("/pipelines/{pipeline_id}/trigger", post(handlers::builds::trigger))
        .route("/builds/{id}", get(handlers::builds::get))
        .route("/builds/{id}/cancel", post(handlers::builds::cancel))
        .route("/builds/{id}/logs", get(handlers::logs::stream_logs))
        // 凭证管理
        .route("/credentials", get(handlers::credentials::list).post(handlers::credentials::create))
        .route("/credentials/{id}", delete(handlers::credentials::remove));

    // 主路由
    Router::new()
        // 健康检查（不在 /api 前缀下）
        .route("/healthz", get(handlers::health::check))
        // API 路由组
        .nest("/api", api_routes)
        // 中间件
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        // 共享状态
        .with_state(state)
}
