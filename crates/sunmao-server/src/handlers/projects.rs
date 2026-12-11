//! 项目管理 API

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{require_global, require_project, visible_project_ids};
use sunmao_shared::dto::{
    CreateProjectRequest, ListResponse, ProjectQuery, ProjectResponse, UpdateProjectRequest,
    PROJECT_PERMISSIONS,
};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::Project;

/// GET /api/projects
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<ProjectQuery>,
) -> AppResult<Json<ListResponse<ProjectResponse>>> {
    let visible = visible_project_ids(&state.db, auth.as_ref().map(|e| &e.0)).await?;
    if let Some(ref ids) = visible {
        if ids.is_empty() {
            return Ok(Json(ListResponse {
                items: vec![],
                total: 0,
                page: query.page,
                page_size: query.limit(),
            }));
        }
    }

    let mut count_qb = sqlx::QueryBuilder::new("SELECT COUNT(*) FROM projects WHERE 1=1");
    if let Some(ref ids) = visible {
        count_qb.push(" AND id = ANY(");
        count_qb.push_bind(ids.clone());
        count_qb.push(")");
    }
    if let Some(ref search) = query.search {
        count_qb.push(" AND (name ILIKE ");
        count_qb.push_bind(format!("%{}%", search));
        count_qb.push(" OR description ILIKE ");
        count_qb.push_bind(format!("%{}%", search));
        count_qb.push(")");
    }
    let (total,): (i64,) = count_qb.build_query_as().fetch_one(&state.db).await?;

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT id, name, description, repo_url, default_branch, credential_id, inherit_global_permissions, created_at, updated_at FROM projects WHERE 1=1",
    );
    if let Some(ref ids) = visible {
        qb.push(" AND id = ANY(");
        qb.push_bind(ids.clone());
        qb.push(")");
    }
    if let Some(ref search) = query.search {
        qb.push(" AND (name ILIKE ");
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

    Ok(Json(ListResponse {
        items,
        total,
        page: query.page,
        page_size: query.limit(),
    }))
}

/// GET /api/projects/:id
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ProjectResponse>> {
    require_project(&state.db, auth.as_ref().map(|e| &e.0), id, "project.read").await?;

    let project = sqlx::query_as::<_, Project>(
        "SELECT id, name, description, repo_url, default_branch, credential_id, inherit_global_permissions, created_at, updated_at FROM projects WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("project {} not found", id)))?;

    Ok(Json(ProjectResponse::from(project)))
}

async fn verify_project_credential_scope(
    db: &sqlx::PgPool,
    cred_id: Uuid,
    target_project_id: Option<Uuid>,
) -> AppResult<()> {
    let row: Option<(String, Option<Uuid>, Vec<String>, String)> = sqlx::query_as(
        "SELECT c.scope, c.project_id, ct.capabilities, c.cred_type \
         FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await?;
    let Some((scope, cred_pid, capabilities, cred_type)) = row else {
        return Err(sunmao_shared::AppError::Validation(format!(
            "credential {cred_id} not found"
        )));
    };
    let allowed = scope == "global" || (target_project_id.is_some() && cred_pid == target_project_id);
    if !allowed {
        return Err(sunmao_shared::AppError::Forbidden(
            "cannot bind a credential scoped to another project".into(),
        ));
    }
    if !capabilities.iter().any(|c| c == "git_clone") {
        return Err(sunmao_shared::AppError::Validation(format!(
            "凭证类型 '{cred_type}' 不具备 git_clone 能力，不能绑定为项目代码库凭证"
        )));
    }
    Ok(())
}

/// POST /api/projects
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateProjectRequest>,
) -> AppResult<(StatusCode, Json<ProjectResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "project.create")?;

    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.repo_url.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("repo_url is required".into()));
    }
    if let Some(cid) = req.credential_id {
        verify_project_credential_scope(&state.db, cid, None).await?;
    }

    let mut tx = state.db.begin().await?;
    let project = sqlx::query_as::<_, Project>(
        r#"INSERT INTO projects (name, description, repo_url, default_branch, credential_id)
           VALUES ($1, $2, $3, $4, $5)
           RETURNING id, name, description, repo_url, default_branch, credential_id, inherit_global_permissions, created_at, updated_at"#,
    )
    .bind(&req.name)
    .bind(&req.description)
    .bind(&req.repo_url)
    .bind(&req.default_branch)
    .bind(req.credential_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!("project name '{}' already exists", req.name));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    // 非超级管理员创建项目时，自动赋予其本项目全套权限
    if let Some(Extension(ref user)) = auth {
        if !user.is_admin {
            let all_project_perms: Vec<String> =
                PROJECT_PERMISSIONS.iter().map(|s| (*s).to_string()).collect();
            sqlx::query(
                "INSERT INTO project_permissions (project_id, user_id, permissions) VALUES ($1, $2, $3) \
                 ON CONFLICT (project_id, user_id) DO UPDATE SET permissions = EXCLUDED.permissions",
            )
            .bind(project.id)
            .bind(user.id)
            .bind(&all_project_perms)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "create_project", "project", Some(&project.id.to_string()), &username).await;

    Ok((StatusCode::CREATED, Json(ProjectResponse::from(project))))
}

/// PUT /api/projects/:id
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateProjectRequest>,
) -> AppResult<Json<ProjectResponse>> {
    require_project(&state.db, auth.as_ref().map(|e| &e.0), id, "project.configure").await?;
    if let Some(cid) = req.credential_id {
        verify_project_credential_scope(&state.db, cid, Some(id)).await?;
    }

    let project = sqlx::query_as::<_, Project>(
        r#"UPDATE projects SET
             name = COALESCE($2, name),
             description = COALESCE($3, description),
             repo_url = COALESCE($4, repo_url),
             default_branch = COALESCE($5, default_branch),
             credential_id = COALESCE($6, credential_id),
             updated_at = now()
           WHERE id = $1
           RETURNING id, name, description, repo_url, default_branch, credential_id, inherit_global_permissions, created_at, updated_at"#,
    )
    .bind(id)
    .bind(&req.name)
    .bind(&req.description)
    .bind(&req.repo_url)
    .bind(&req.default_branch)
    .bind(req.credential_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("project {} not found", id)))?;

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "update_project", "project", Some(&project.id.to_string()), &username).await;

    Ok(Json(ProjectResponse::from(project)))
}

/// DELETE /api/projects/:id
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_project(&state.db, auth.as_ref().map(|e| &e.0), id, "project.delete").await?;

    let result = sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("project {} not found", id)));
    }

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_project", "project", Some(&id.to_string()), &username).await;

    Ok(StatusCode::NO_CONTENT)
}
