//! Pipeline 模板管理 API

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::require_global;
use sunmao_shared::error::AppResult;

#[derive(Debug, Serialize)]
pub struct TemplateResponse {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub definition: serde_json::Value,
    pub category: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreateTemplateRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub definition: serde_json::Value,
    #[serde(default = "default_category")]
    pub category: String,
}

fn default_category() -> String {
    "general".to_string()
}

/// GET /api/templates
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<Vec<TemplateResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "template.read")?;
    let rows = sqlx::query_as::<_, (Uuid, String, String, serde_json::Value, String, chrono::DateTime<chrono::Utc>)>(
        "SELECT id, name, description, definition, category, created_at FROM pipeline_templates ORDER BY created_at DESC"
    )
    .fetch_all(&state.db)
    .await?;

    let items = rows.into_iter().map(|(id, name, description, definition, category, created_at)| {
        TemplateResponse { id, name, description, definition, category, created_at }
    }).collect();

    Ok(Json(items))
}

/// POST /api/templates
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateTemplateRequest>,
) -> AppResult<(StatusCode, Json<TemplateResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "template.manage")?;
    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }

    let row = sqlx::query_as::<_, (Uuid, String, String, serde_json::Value, String, chrono::DateTime<chrono::Utc>)>(
        r#"INSERT INTO pipeline_templates (name, description, definition, category)
           VALUES ($1, $2, $3, $4)
           RETURNING id, name, description, definition, category, created_at"#
    )
    .bind(&req.name)
    .bind(&req.description)
    .bind(&req.definition)
    .bind(&req.category)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!("template '{}' already exists", req.name));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    let template = TemplateResponse {
        id: row.0, name: row.1, description: row.2, definition: row.3, category: row.4, created_at: row.5,
    };

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "create_template", "template", Some(&template.id.to_string()), &username).await;

    Ok((StatusCode::CREATED, Json(template)))
}

/// DELETE /api/templates/:id
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "template.manage")?;
    let result = sqlx::query("DELETE FROM pipeline_templates WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("template {} not found", id)));
    }

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_template", "template", Some(&id.to_string()), &username).await;

    Ok(StatusCode::NO_CONTENT)
}
