//! 审计日志查询 API

use axum::extract::State;
use axum::Json;
use serde::Serialize;
use uuid::Uuid;

use crate::app_state::AppState;
use sunmao_shared::error::AppResult;

#[derive(Debug, Serialize)]
pub struct AuditLogResponse {
    pub id: Uuid,
    pub action: String,
    pub resource: String,
    pub resource_id: Option<String>,
    pub username: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// GET /api/audit-logs
pub async fn list(State(state): State<AppState>) -> AppResult<Json<Vec<AuditLogResponse>>> {
    let rows = sqlx::query_as::<_, (Uuid, String, String, Option<String>, String, chrono::DateTime<chrono::Utc>)>(
        "SELECT id, action, resource, resource_id, username, created_at FROM audit_logs ORDER BY created_at DESC LIMIT 200"
    )
    .fetch_all(&state.db)
    .await?;

    let items = rows.into_iter().map(|(id, action, resource, resource_id, username, created_at)| {
        AuditLogResponse { id, action, resource, resource_id, username, created_at }
    }).collect();

    Ok(Json(items))
}
