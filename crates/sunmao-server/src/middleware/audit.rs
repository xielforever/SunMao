//! 操作审计日志工具
//!
//! 将平台关键写操作、登录事件与凭据使用持久化到 `audit_logs` 表。

use axum::http::HeaderMap;

use crate::app_state::AppState;

/// 从请求头提取客户端 IP（优先 `X-Forwarded-For` 首跳，其次 `X-Real-IP`）
pub fn extract_client_ip(headers: &HeaderMap) -> String {
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = xff.split(',').next().map(str::trim).filter(|s| !s.is_empty()) {
            return first.to_string();
        }
    }
    if let Some(real_ip) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
        let trimmed = real_ip.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    String::new()
}

/// 记录审计日志（兼容既有调用点）
pub async fn log_audit(
    state: &AppState,
    action: &str,
    resource: &str,
    resource_id: Option<&str>,
    username: &str,
) {
    log_audit_full(
        state,
        action,
        resource,
        resource_id,
        username,
        "",
        serde_json::json!({}),
    )
    .await;
}

/// 记录包含来源 IP 与结构化详情的完整审计日志
pub async fn log_audit_full(
    state: &AppState,
    action: &str,
    resource: &str,
    resource_id: Option<&str>,
    username: &str,
    client_ip: &str,
    detail: serde_json::Value,
) {
    let _ = sqlx::query(
        "INSERT INTO audit_logs (action, resource, resource_id, username, client_ip, detail) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(action)
    .bind(resource)
    .bind(resource_id)
    .bind(username)
    .bind(client_ip)
    .bind(detail)
    .execute(&state.db)
    .await;
}
