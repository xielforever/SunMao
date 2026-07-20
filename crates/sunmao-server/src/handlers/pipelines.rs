//! Pipeline 管理 API

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use uuid::Uuid;

use crate::app_state::AppState;
use sunmao_shared::dto::{CreatePipelineRequest, ListResponse, PipelineResponse, UpdatePipelineRequest};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::Pipeline;

/// GET /api/projects/:project_id/pipelines
pub async fn list(
    State(state): State<AppState>,
    Path(project_id): Path<Uuid>,
) -> AppResult<Json<ListResponse<PipelineResponse>>> {
    let rows = sqlx::query_as::<_, Pipeline>(
        "SELECT id, project_id, name, definition, version, created_at, updated_at FROM pipelines WHERE project_id = $1 ORDER BY created_at DESC"
    )
    .bind(project_id)
    .fetch_all(&state.db)
    .await?;

    let total = rows.len() as i64;
    let items = rows.into_iter().map(PipelineResponse::from).collect();

    Ok(Json(ListResponse { items, total }))
}

/// GET /api/pipelines/:id
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<PipelineResponse>> {
    let pipeline = sqlx::query_as::<_, Pipeline>(
        "SELECT id, project_id, name, definition, version, created_at, updated_at FROM pipelines WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("pipeline {} not found", id)))?;

    Ok(Json(PipelineResponse::from(pipeline)))
}

/// POST /api/projects/:project_id/pipelines
pub async fn create(
    State(state): State<AppState>,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreatePipelineRequest>,
) -> AppResult<(StatusCode, Json<PipelineResponse>)> {
    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.definition_yaml.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("definition_yaml is required".into()));
    }

    // 解析 YAML 为 JSON 存储
    let definition: serde_json::Value = serde_yaml::from_str(&req.definition_yaml)
        .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid YAML: {}", e)))?;

    let pipeline = sqlx::query_as::<_, Pipeline>(
        r#"INSERT INTO pipelines (project_id, name, definition)
           VALUES ($1, $2, $3)
           RETURNING id, project_id, name, definition, version, created_at, updated_at"#
    )
    .bind(project_id)
    .bind(&req.name)
    .bind(&definition)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!(
                    "pipeline name '{}' already exists in this project",
                    req.name
                ));
            }
            if db_err.code().as_deref() == Some("23503") {
                return sunmao_shared::AppError::NotFound(format!("project {} not found", project_id));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    Ok((StatusCode::CREATED, Json(PipelineResponse::from(pipeline))))
}

/// PUT /api/pipelines/:id
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdatePipelineRequest>,
) -> AppResult<Json<PipelineResponse>> {
    // 解析新 YAML（如果提供）
    let definition: Option<serde_json::Value> = match &req.definition_yaml {
        Some(yaml) if !yaml.trim().is_empty() => {
            Some(serde_yaml::from_str(yaml)
                .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid YAML: {}", e)))?)
        }
        _ => None,
    };

    let pipeline = sqlx::query_as::<_, Pipeline>(
        r#"UPDATE pipelines SET
             name = COALESCE($2, name),
             definition = COALESCE($3, definition),
             version = CASE WHEN $3 IS NOT NULL THEN version + 1 ELSE version END,
             updated_at = now()
           WHERE id = $1
           RETURNING id, project_id, name, definition, version, created_at, updated_at"#
    )
    .bind(id)
    .bind(&req.name)
    .bind(&definition)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("pipeline {} not found", id)))?;

    Ok(Json(PipelineResponse::from(pipeline)))
}

/// DELETE /api/pipelines/:id
pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let result = sqlx::query("DELETE FROM pipelines WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("pipeline {} not found", id)));
    }

    Ok(StatusCode::NO_CONTENT)
}
