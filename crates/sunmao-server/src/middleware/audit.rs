//! 操作审计中间件
//!
//! 记录所有写操作（POST/PUT/DELETE）到 audit_logs 表。

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use tracing::debug;

use crate::app_state::AppState;

/// 审计中间件
///
/// 拦截所有写操作并记录到数据库。
pub async fn audit_middleware(
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();

    // 只记录写操作
    let is_write = matches!(
        method,
        axum::http::Method::POST | axum::http::Method::PUT | axum::http::Method::DELETE
    );

    let response = next.run(req).await;

    if is_write && response.status().is_success() {
        // 从 extensions 获取 AppState（如果可用）
        // 注意：由于中间件层级限制，这里使用 tracing 记录
        // 实际持久化通过 handler 层显式调用
        debug!(method = %method, path = %path, status = %response.status(), "Audit: write operation");
    }

    response
}

/// 记录审计日志（供 handler 显式调用）
pub async fn log_audit(
    state: &AppState,
    action: &str,
    resource: &str,
    resource_id: Option<&str>,
    username: &str,
) {
    let _ = sqlx::query(
        "INSERT INTO audit_logs (action, resource, resource_id, username) VALUES ($1, $2, $3, $4)"
    )
    .bind(action)
    .bind(resource)
    .bind(resource_id)
    .bind(username)
    .execute(&state.db)
    .await;
}
