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

const PROJECT_SELECT_COLS: &str = "id, name, description, repo_url, default_branch, credential_id, git_provider_id, repo_full_name, webhook_secret_enc, inherit_global_permissions, created_at, updated_at";

fn resolve_encryption_key(state: &AppState) -> Option<[u8; 32]> {
    state
        .current_config()
        .auth
        .resolved_encryption_key()
        .or_else(sunmao_shared::crypto::load_encryption_key)
}

fn encrypt_optional_secret(state: &AppState, raw: Option<&str>) -> AppResult<Option<String>> {
    let Some(secret) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if let Some(key) = resolve_encryption_key(state) {
        let cipher = sunmao_shared::crypto::encrypt(secret, &key)
            .map_err(|e| sunmao_shared::AppError::Internal(format!("encrypt webhook secret error: {e}")))?;
        Ok(Some(format!("enc:{cipher}")))
    } else {
        Ok(Some(secret.to_string()))
    }
}

async fn attach_git_provider_names(
    db: &sqlx::PgPool,
    responses: Vec<ProjectResponse>,
) -> AppResult<Vec<ProjectResponse>> {
    let ids: Vec<Uuid> = responses
        .iter()
        .filter_map(|p| p.git_provider_id)
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    if ids.is_empty() {
        return Ok(responses);
    }
    let pairs: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM git_providers WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(db)
            .await?;
    let name_map: std::collections::HashMap<Uuid, String> = pairs.into_iter().collect();
    Ok(responses
        .into_iter()
        .map(|mut p| {
            if let Some(pid) = p.git_provider_id {
                p.git_provider_name = name_map.get(&pid).cloned();
            }
            p
        })
        .collect())
}

async fn verify_project_git_provider_scope(
    db: &sqlx::PgPool,
    provider_id: Uuid,
    _target_project_id: Option<Uuid>,
) -> AppResult<String> {
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM git_providers WHERE id = $1")
            .bind(provider_id)
            .fetch_optional(db)
            .await?;
    let Some(name) = name else {
        return Err(sunmao_shared::AppError::Validation(format!(
            "git_provider {provider_id} not found"
        )));
    };
    Ok(name)
}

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

    let mut qb = sqlx::QueryBuilder::new(format!(
        "SELECT {PROJECT_SELECT_COLS} FROM projects WHERE 1=1"
    ));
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
    let items: Vec<ProjectResponse> = rows.into_iter().map(ProjectResponse::from).collect();
    let items = attach_git_provider_names(&state.db, items).await?;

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

    let sql = format!("SELECT {PROJECT_SELECT_COLS} FROM projects WHERE id = $1");
    let project = sqlx::query_as::<_, Project>(&sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("project {} not found", id)))?;

    let mut items = attach_git_provider_names(&state.db, vec![ProjectResponse::from(project)]).await?;
    Ok(Json(items.pop().unwrap()))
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
    let git_provider_name = if let Some(gp_id) = req.git_provider_id {
        Some(verify_project_git_provider_scope(&state.db, gp_id, None).await?)
    } else {
        None
    };
    let repo_full_name = req
        .repo_full_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let webhook_secret_enc = encrypt_optional_secret(&state, req.webhook_secret.as_deref())?;

    let mut tx = state.db.begin().await?;
    let insert_sql = format!(
        "INSERT INTO projects (name, description, repo_url, default_branch, credential_id, git_provider_id, repo_full_name, webhook_secret_enc) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         RETURNING {PROJECT_SELECT_COLS}"
    );
    let project = sqlx::query_as::<_, Project>(&insert_sql)
        .bind(&req.name)
        .bind(&req.description)
        .bind(&req.repo_url)
        .bind(&req.default_branch)
        .bind(req.credential_id)
        .bind(req.git_provider_id)
        .bind(&repo_full_name)
        .bind(&webhook_secret_enc)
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

    let mut resp = ProjectResponse::from(project);
    resp.git_provider_name = git_provider_name;
    Ok((StatusCode::CREATED, Json(resp)))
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
    if !req.clear_credential {
        if let Some(cid) = req.credential_id {
            verify_project_credential_scope(&state.db, cid, Some(id)).await?;
        }
    }
    if !req.clear_git_provider {
        if let Some(gp_id) = req.git_provider_id {
            verify_project_git_provider_scope(&state.db, gp_id, Some(id)).await?;
        }
    }

    let select_sql = format!("SELECT {PROJECT_SELECT_COLS} FROM projects WHERE id = $1");
    let existing = sqlx::query_as::<_, Project>(&select_sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("project {} not found", id)))?;

    let next_credential_id = if req.clear_credential {
        None
    } else {
        req.credential_id.or(existing.credential_id)
    };
    let next_git_provider_id = if req.clear_git_provider {
        None
    } else {
        req.git_provider_id.or(existing.git_provider_id)
    };
    let next_repo_full_name = match req.repo_full_name {
        Some(v) => {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        None => existing.repo_full_name,
    };
    let next_webhook_secret_enc = if req.clear_webhook_secret {
        None
    } else if let Some(ref raw) = req.webhook_secret {
        if raw.trim().is_empty() {
            existing.webhook_secret_enc
        } else {
            encrypt_optional_secret(&state, Some(raw))?
        }
    } else {
        existing.webhook_secret_enc
    };

    let update_sql = format!(
        "UPDATE projects SET \
         name = COALESCE($2, name), \
         description = COALESCE($3, description), \
         repo_url = COALESCE($4, repo_url), \
         default_branch = COALESCE($5, default_branch), \
         credential_id = $6, \
         git_provider_id = $7, \
         repo_full_name = $8, \
         webhook_secret_enc = $9, \
         updated_at = now() \
         WHERE id = $1 \
         RETURNING {PROJECT_SELECT_COLS}"
    );
    let project = sqlx::query_as::<_, Project>(&update_sql)
        .bind(id)
        .bind(&req.name)
        .bind(&req.description)
        .bind(&req.repo_url)
        .bind(&req.default_branch)
        .bind(next_credential_id)
        .bind(next_git_provider_id)
        .bind(&next_repo_full_name)
        .bind(&next_webhook_secret_enc)
        .fetch_one(&state.db)
        .await
        .map_err(|e| {
            if let Some(db_err) = e.as_database_error() {
                if db_err.code().as_deref() == Some("23505") {
                    return sunmao_shared::AppError::Conflict("project name already exists".into());
                }
            }
            sunmao_shared::AppError::from(e)
        })?;

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "update_project", "project", Some(&project.id.to_string()), &username).await;

    let mut items = attach_git_provider_names(&state.db, vec![ProjectResponse::from(project)]).await?;
    Ok(Json(items.pop().unwrap()))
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
