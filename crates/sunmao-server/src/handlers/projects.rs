//! 项目管理 API

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::Claims;
use sunmao_shared::dto::{CreateProjectRequest, ListResponse, ProjectQuery, ProjectResponse, UpdateProjectRequest};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::Project;

/// GET /api/projects
pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<ProjectQuery>,
) -> AppResult<Json<ListResponse<ProjectResponse>>> {
    let mut count_qb = sqlx::QueryBuilder::new(
        "SELECT COUNT(*) FROM projects"
    );
    if let Some(ref search) = query.search {
        count_qb.push(" WHERE (name ILIKE ");
        count_qb.push_bind(format!("%{}%", search));
        count_qb.push(" OR description ILIKE ");
        count_qb.push_bind(format!("%{}%", search));
        count_qb.push(")");
    }
    let (total,): (i64,) = count_qb.build_query_as().fetch_one(&state.db).await?;

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT id, name, description, repo_url, default_branch, credential_id, created_at, updated_at FROM projects"
    );
    if let Some(ref search) = query.search {
        qb.push(" WHERE (name ILIKE ");
        qb.push_bind(format!("%{}%", search));
        qb.push(" OR description ILIKE ");
        qb.push_bind(format!("%{}%", search));
        qb.push(")");
    }
    qb.push(" ORDER BY created_at DESC LIMIT ");
    qb.push_bind(query.limit());
    qb.push(" OFFSET ");
    qb.push_bind(query.offset());

    let rows: Vec<Project> = qb.build_query_as().fetch_all(&state.db).await?;

    let items = rows.into_iter().map(ProjectResponse::from).collect();

    Ok(Json(ListResponse { items, total, page: query.page, page_size: query.limit() }))
}

/// GET /api/projects/:id
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ProjectResponse>> {
    let project = sqlx::query_as::<_, Project>(
        "SELECT id, name, description, repo_url, default_branch, credential_id, created_at, updated_at FROM projects WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("project {} not found", id)))?;

    Ok(Json(ProjectResponse::from(project)))
}

/// POST /api/projects
pub async fn create(
    State(state): State<AppState>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateProjectRequest>,
) -> AppResult<(StatusCode, Json<ProjectResponse>)> {
    // 校验必填字段
    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.repo_url.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("repo_url is required".into()));
    }

    let project = sqlx::query_as::<_, Project>(
        r#"INSERT INTO projects (name, description, repo_url, default_branch, credential_id)
           VALUES ($1, $2, $3, $4, $5)
           RETURNING id, name, description, repo_url, default_branch, credential_id, created_at, updated_at"#
    )
    .bind(&req.name)
    .bind(&req.description)
    .bind(&req.repo_url)
    .bind(&req.default_branch)
    .bind(req.credential_id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!("project name '{}' already exists", req.name));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "create_project", "project", Some(&project.id.to_string()), &username).await;

    Ok((StatusCode::CREATED, Json(ProjectResponse::from(project))))
}

/// PUT /api/projects/:id
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateProjectRequest>,
) -> AppResult<Json<ProjectResponse>> {
    // 先确认存在
    let _existing = sqlx::query("SELECT 1 FROM projects WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("project {} not found", id)))?;

    let project = sqlx::query_as::<_, Project>(
        r#"UPDATE projects SET
             name = COALESCE($2, name),
             description = COALESCE($3, description),
             repo_url = COALESCE($4, repo_url),
             default_branch = COALESCE($5, default_branch),
             credential_id = COALESCE($6, credential_id),
             updated_at = now()
           WHERE id = $1
           RETURNING id, name, description, repo_url, default_branch, credential_id, created_at, updated_at"#
    )
    .bind(id)
    .bind(&req.name)
    .bind(&req.description)
    .bind(&req.repo_url)
    .bind(&req.default_branch)
    .bind(req.credential_id)
    .fetch_one(&state.db)
    .await?;

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "update_project", "project", Some(&project.id.to_string()), &username).await;

    Ok(Json(ProjectResponse::from(project)))
}

/// DELETE /api/projects/:id
pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    // 获取项目信息用于审计
    let project: Option<(String,)> = sqlx::query_as("SELECT name FROM projects WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;

    let result = sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("project {} not found", id)));
    }

    // 审计日志
    if project.is_some() {
        let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
        log_audit(&state, "delete_project", "project", Some(&id.to_string()), &username).await;
    }

    Ok(StatusCode::NO_CONTENT)
}
