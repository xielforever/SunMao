//! Pipeline 管理 API

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use std::collections::HashMap;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{require_pipeline, require_project};
use sunmao_shared::dto::{
    CreatePipelineRequest, LastBuildSummary, ListResponse, PaginationParams, PipelineResponse,
    UpdatePipelineRequest,
};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::Pipeline;
use sunmao_shared::pipeline::PipelineDef;

/// GET /api/projects/:project_id/pipelines
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(project_id): Path<Uuid>,
    Query(pagination): Query<PaginationParams>,
) -> AppResult<Json<ListResponse<PipelineResponse>>> {
    require_project(&state.db, auth.as_ref().map(|e| &e.0), project_id, "project.read").await?;

    let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM pipelines WHERE project_id = $1")
        .bind(project_id)
        .fetch_one(&state.db)
        .await?;

    let rows = sqlx::query_as::<_, Pipeline>(
        "SELECT id, project_id, name, definition, version, created_at, updated_at FROM pipelines WHERE project_id = $1 ORDER BY created_at DESC LIMIT $2 OFFSET $3"
    )
    .bind(project_id)
    .bind(pagination.limit())
    .bind(pagination.offset())
    .fetch_all(&state.db)
    .await?;

    let ids: Vec<Uuid> = rows.iter().map(|p| p.id).collect();
    let last: Vec<LastBuildSummary> = if ids.is_empty() {
        vec![]
    } else {
        sqlx::query_as::<_, LastBuildSummary>(
            "SELECT DISTINCT ON (pipeline_id) pipeline_id, id, number, status, branch, created_at, started_at, finished_at \
             FROM builds WHERE pipeline_id = ANY($1) ORDER BY pipeline_id, created_at DESC, number DESC",
        )
        .bind(&ids)
        .fetch_all(&state.db)
        .await?
    };

    let mut map: HashMap<Uuid, LastBuildSummary> =
        last.into_iter().map(|b| (b.pipeline_id, b)).collect();
    let items = rows
        .into_iter()
        .map(|p| {
            let id = p.id;
            let mut resp = PipelineResponse::from(p);
            resp.last_build = Some(map.remove(&id));
            resp
        })
        .collect();

    Ok(Json(ListResponse { items, total: total.0, page: pagination.page, page_size: pagination.limit() }))
}

/// GET /api/pipelines/:id
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<PipelineResponse>> {
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), id, "project.read").await?;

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
    auth: Option<Extension<AuthUser>>,
    Path(project_id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreatePipelineRequest>,
) -> AppResult<(StatusCode, Json<PipelineResponse>)> {
    require_project(&state.db, auth.as_ref().map(|e| &e.0), project_id, "pipeline.manage").await?;
    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.definition_yaml.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("definition_yaml is required".into()));
    }

    // 解析 YAML 为 JSON 存储
    let definition: serde_json::Value = serde_yaml::from_str(&req.definition_yaml)
        .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid YAML: {}", e)))?;

    // 验证 Pipeline 结构
    let pipeline_def = sunmao_shared::PipelineDef::from_json(&definition)
        .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid pipeline definition: {}", e)))?;
    pipeline_def.validate()
        .map_err(sunmao_shared::AppError::Validation)?;
    validate_pipeline_credentials(&state.db, project_id, &pipeline_def).await?;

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

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "create_pipeline", "pipeline", Some(&pipeline.id.to_string()), &username).await;

    Ok((StatusCode::CREATED, Json(PipelineResponse::from(pipeline))))
}

/// PUT /api/pipelines/:id
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdatePipelineRequest>,
) -> AppResult<Json<PipelineResponse>> {
    let project_id = require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), id, "pipeline.manage").await?;
    // 解析新 YAML（如果提供）
    let definition: Option<serde_json::Value> = match &req.definition_yaml {
        Some(yaml) if !yaml.trim().is_empty() => {
            let def: serde_json::Value = serde_yaml::from_str(yaml)
                .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid YAML: {}", e)))?;
            // 验证 Pipeline 结构
            let pipeline_def = sunmao_shared::PipelineDef::from_json(&def)
                .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid pipeline definition: {}", e)))?;
            pipeline_def.validate()
                .map_err(sunmao_shared::AppError::Validation)?;
            validate_pipeline_credentials(&state.db, project_id, &pipeline_def).await?;
            Some(def)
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

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "update_pipeline", "pipeline", Some(&pipeline.id.to_string()), &username).await;

    Ok(Json(PipelineResponse::from(pipeline)))
}

/// DELETE /api/pipelines/:id
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), id, "pipeline.manage").await?;
    let result = sqlx::query("DELETE FROM pipelines WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("pipeline {} not found", id)));
    }

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_pipeline", "pipeline", Some(&id.to_string()), &username).await;

    Ok(StatusCode::NO_CONTENT)
}

async fn validate_pipeline_credentials(
    db: &sqlx::PgPool,
    project_id: Uuid,
    pipeline_def: &PipelineDef,
) -> AppResult<()> {
    let refs = pipeline_def.referenced_credential_names();
    for cred_name in refs {
        let accessible: Option<(Uuid,)> = sqlx::query_as(
            "SELECT id FROM credentials \
             WHERE name = $1 AND ((scope = 'project' AND project_id = $2) OR scope = 'global') \
             LIMIT 1",
        )
        .bind(&cred_name)
        .bind(project_id)
        .fetch_optional(db)
        .await?;

        if accessible.is_none() {
            let foreign: Option<(Uuid,)> = sqlx::query_as(
                "SELECT id FROM credentials WHERE name = $1 LIMIT 1",
            )
            .bind(&cred_name)
            .fetch_optional(db)
            .await?;
            if foreign.is_some() {
                return Err(sunmao_shared::AppError::Forbidden(format!(
                    "credential '{}' belongs to another project and cannot be used in this pipeline",
                    cred_name
                )));
            }
        }
    }
    Ok(())
}

/// POST /api/pipelines/validate
///
/// 静态校验 YAML：解析 + PipelineDef::validate() + for_each 展开 dry-run。
/// 若请求体携带 `project_id`，同时校验所引用的凭证是否属于本项目或全局。
pub async fn validate(
    State(state): State<AppState>,
    Json(req): Json<serde_json::Value>,
) -> AppResult<Json<serde_json::Value>> {
    let yaml = req
        .get("definition_yaml")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            sunmao_shared::AppError::Validation("definition_yaml is required".into())
        })?;

    let parsed = PipelineDef::from_yaml(yaml).map_err(|e| {
        sunmao_shared::AppError::Validation(format!("YAML parse error: {}", e))
    })?;
    parsed.validate().map_err(|e| {
        sunmao_shared::AppError::Validation(format!("validation error: {}", e))
    })?;

    if let Some(pid_str) = req.get("project_id").and_then(|v| v.as_str()) {
        if let Ok(pid) = Uuid::parse_str(pid_str.trim()) {
            validate_pipeline_credentials(&state.db, pid, &parsed).await?;
        }
    }

    // for_each 展开 dry-run（以最小 env 验证表达式可求值）
    let empty_env = std::collections::HashMap::new();
    let expanded = sunmao_engine::dsl::expand::expand_for_each(parsed.steps.clone(), &empty_env);
    match expanded {
        Ok(steps) => Ok(Json(serde_json::json!({
            "ok": true,
            "expanded_step_count": steps.len(),
        }))),
        Err(e) => Err(sunmao_shared::AppError::Validation(format!(
            "for_each expansion error: {}",
            e
        ))),
    }
}
