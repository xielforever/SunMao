//! API 路由定义
//!
//! 集中定义所有 API 端点，是前后端契约的唯一真实来源。

use crate::app_state::AppState;
use crate::handlers;
use crate::middleware;
use axum::http::{header, Method};
use axum::routing::{delete, get, post, put};
use axum::Router;
use std::time::Duration;
use tower_http::cors::CorsLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::TraceLayer;

/// 创建应用路由
pub fn create_router(state: AppState) -> Router {
    // API 路由
    let api_routes = Router::new()
        // 认证用户与个人改密
        .route("/auth/me", get(handlers::auth::me))
        .route("/auth/change-password", post(handlers::auth::change_password))
        .route("/auth/tokens", get(handlers::api_tokens::list).post(handlers::api_tokens::create))
        .route("/auth/tokens/{id}", delete(handlers::api_tokens::revoke))
        // 用户管理与全局权限矩阵
        .route("/users", get(handlers::users::list).post(handlers::users::create))
        .route("/users/options", get(handlers::users::options))
        .route("/users/{id}", put(handlers::users::update).delete(handlers::users::remove))
        .route("/users/{id}/reset-password", post(handlers::users::reset_password))
        // 项目管理与项目级权限矩阵
        .route("/projects", get(handlers::projects::list).post(handlers::projects::create))
        .route("/projects/{id}", get(handlers::projects::get).put(handlers::projects::update).delete(handlers::projects::remove))
        .route("/projects/{id}/permissions", get(handlers::project_permissions::get).put(handlers::project_permissions::update))
        // Pipeline 管理
        .route("/projects/{project_id}/pipelines", get(handlers::pipelines::list).post(handlers::pipelines::create))
        .route("/pipelines/{id}", get(handlers::pipelines::get).put(handlers::pipelines::update).delete(handlers::pipelines::remove))
        // DSL: 静态校验（编辑器实时校验，无副作用）
        .route("/pipelines/validate", post(handlers::pipelines::validate))
        // 定时调度管理
        .route("/projects/{project_id}/schedules", get(handlers::schedules::list_for_project))
        .route("/pipelines/{pipeline_id}/schedules", get(handlers::schedules::list_for_pipeline).post(handlers::schedules::create))
        .route("/schedules/{id}", put(handlers::schedules::update).delete(handlers::schedules::remove))
        .route("/schedules/{id}/trigger", post(handlers::schedules::trigger_now))
        // 构建管理
        .route("/pipelines/{pipeline_id}/builds", get(handlers::builds::list))
        .route("/pipelines/{pipeline_id}/trigger", post(handlers::builds::trigger))
        .route("/builds/{id}", get(handlers::builds::get))
        .route("/builds/{id}/cancel", post(handlers::builds::cancel))
        .route("/builds/{id}/retry", post(handlers::builds::retry))
        .route("/builds/{id}/approve", post(handlers::builds::approve))
        .route("/builds/{id}/reject", post(handlers::builds::reject))
        .route("/builds/{id}/logs", get(handlers::logs::stream_logs))
        // 凭证类型模板管理与凭证实例管理
        .route("/credential-types", get(handlers::credential_types::list).post(handlers::credential_types::create))
        .route("/credential-types/{type_key}", put(handlers::credential_types::update).delete(handlers::credential_types::remove))
        .route("/credentials", get(handlers::credentials::list).post(handlers::credentials::create))
        .route("/credentials/generate-ssh-key", post(handlers::credentials::generate_ssh_key))
        .route("/credentials/test-draft", post(handlers::credentials::test_draft))
        .route("/credentials/{id}", put(handlers::credentials::update).delete(handlers::credentials::remove))
        .route("/credentials/{id}/scope", put(handlers::credentials::update_scope))
        .route("/credentials/{id}/references", get(handlers::credentials::references))
        .route("/credentials/{id}/test", post(handlers::credentials::test_existing))
        .route("/execution-environments", get(handlers::environments::list).post(handlers::environments::create))
        .route("/execution-environments/capabilities", get(handlers::environments::capabilities))
        .route("/execution-environments/test", post(handlers::environments::test_draft))
        .route("/execution-environments/{id}", put(handlers::environments::update).delete(handlers::environments::remove))
        .route("/execution-environments/{id}/test", post(handlers::environments::test_existing))
        .route("/execution-environments/{id}/prepull", post(handlers::environments::prepull_images))
        .route("/execution-environments/{id}/pipeline-images", get(handlers::environments::pipeline_images))
        // 模板管理
        .route("/templates", get(handlers::templates::list).post(handlers::templates::create))
        .route("/templates/{id}", delete(handlers::templates::remove))
        // 平台 Helm Chart 模板管理
        .route("/helm-charts", get(handlers::helm_charts::list).post(handlers::helm_charts::create))
        .route("/helm-charts/{id}", get(handlers::helm_charts::get).put(handlers::helm_charts::update).delete(handlers::helm_charts::remove))
        // 统一 Git 代码托管集成（GitHub / Gitee / GitLab）
        .route("/git/branches", get(handlers::git_host::list_branches))
        // Dashboard 统计
        .route("/stats", get(handlers::stats::get_stats))
        // 待审批列表
        .route("/approvals", get(handlers::approvals::list))
        // 审计日志
        .route("/audit-logs", get(handlers::audit_logs::list))
        .route("/audit-logs/export", get(handlers::audit_logs::export))
        // 认证中间件（应用于所有 /api 路由）
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::auth::auth_middleware,
        ));

    // CORS 配置（白名单模式，支持 Nacos 热更新 server.cors_origins）
    let cors_config = state.shared_config();
    let cors = CorsLayer::new()
        .allow_origin(tower_http::cors::AllowOrigin::predicate(move |origin, _| {
            let Ok(origin_str) = origin.to_str() else {
                return false;
            };
            cors_config
                .read()
                .map(|cfg| {
                    cfg.server
                        .cors_origins
                        .iter()
                        .any(|allowed| allowed == "*" || allowed == origin_str)
                })
                .unwrap_or(false)
        }))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION])
        .max_age(Duration::from_secs(3600));

    // 主路由
    Router::new()
        // 健康检查与可观测指标（不在 /api 前缀下，无需认证）
        .route("/healthz", get(handlers::health::check))
        .route("/readyz", get(handlers::health::ready))
        .route("/metrics", get(handlers::metrics::prometheus_metrics))
        // Webhook（无需认证，由外部服务调用）
        .route("/api/webhooks/gitee", post(handlers::webhooks::gitee_push))
        .route("/api/webhooks/github", post(handlers::webhooks::github_webhook))
        .route("/api/webhooks/gitlab", post(handlers::webhooks::gitlab_webhook))
        // 认证端点（无需认证）
        .route("/api/auth/login", post(handlers::auth::login))
        // API 路由组
        .nest("/api", api_routes)
        // 中间件
        .layer(RequestBodyLimitLayer::new(1024 * 1024)) // 1MB 请求体限制
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        // 共享状态
        .with_state(state)
}
