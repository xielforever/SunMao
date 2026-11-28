//! 用户管理 API（CRUD、全局权限矩阵、重置密码与审批选人列表）

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Deserialize;
use std::collections::BTreeSet;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::{hash_password, AuthUser};
use crate::middleware::rbac::{is_valid_global_perm, require_global};
use sunmao_shared::dto::{
    CreateUserRequest, ResetPasswordRequest, UpdateUserRequest, UserOptionResponse, UserResponse,
    GLOBAL_PERMISSIONS,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::User;

#[derive(Debug, Deserialize)]
pub struct UserListQuery {
    pub search: Option<String>,
}

fn sanitize_global_perms(perms: &[String], is_admin: bool) -> AppResult<Vec<String>> {
    if is_admin {
        return Ok(GLOBAL_PERMISSIONS.iter().map(|s| (*s).to_string()).collect());
    }
    let mut set = BTreeSet::new();
    set.insert("overall.read".to_string());
    for p in perms {
        if !is_valid_global_perm(p) {
            return Err(AppError::Validation(format!("unknown global permission '{p}'")));
        }
        set.insert(p.clone());
    }
    Ok(set.into_iter().collect())
}

/// GET /api/users
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<UserListQuery>,
) -> AppResult<Json<Vec<UserResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "user.manage")?;

    let rows = if let Some(search) = query.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let pattern = format!("%{search}%");
        sqlx::query_as::<_, User>(
            "SELECT id, username, display_name, email, password_hash, is_admin, global_permissions, \
                    is_active, token_version, last_login_at, created_at, updated_at \
             FROM users \
             WHERE username ILIKE $1 OR display_name ILIKE $1 OR email ILIKE $1 \
             ORDER BY is_admin DESC, created_at ASC",
        )
        .bind(pattern)
        .fetch_all(&state.db)
        .await?
    } else {
        sqlx::query_as::<_, User>(
            "SELECT id, username, display_name, email, password_hash, is_admin, global_permissions, \
                    is_active, token_version, last_login_at, created_at, updated_at \
             FROM users \
             ORDER BY is_admin DESC, created_at ASC",
        )
        .fetch_all(&state.db)
        .await?
    };

    Ok(Json(rows.into_iter().map(UserResponse::from).collect()))
}

/// GET /api/users/options（所有已登录用户可读，用于项目成员授权与审批人选择器）
pub async fn options(State(state): State<AppState>) -> AppResult<Json<Vec<UserOptionResponse>>> {
    let rows = sqlx::query_as::<_, (Uuid, String, String)>(
        "SELECT id, username, display_name FROM users WHERE is_active = true ORDER BY username ASC",
    )
    .fetch_all(&state.db)
    .await?;

    let items = rows
        .into_iter()
        .map(|(id, username, display_name)| UserOptionResponse {
            id,
            username,
            display_name,
        })
        .collect();
    Ok(Json(items))
}

/// POST /api/users
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<CreateUserRequest>,
) -> AppResult<(StatusCode, Json<UserResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "user.manage")?;

    let username = req.username.trim();
    if username.is_empty() {
        return Err(AppError::Validation("username is required".into()));
    }
    if req.password.len() < 6 {
        return Err(AppError::Validation(
            "password must be at least 6 characters".into(),
        ));
    }

    let global_permissions = sanitize_global_perms(&req.global_permissions, req.is_admin)?;
    let password_hash = hash_password(&req.password).map_err(AppError::Internal)?;

    let user = sqlx::query_as::<_, User>(
        "INSERT INTO users (username, display_name, email, password_hash, is_admin, global_permissions, is_active) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) \
         RETURNING id, username, display_name, email, password_hash, is_admin, global_permissions, \
                   is_active, token_version, last_login_at, created_at, updated_at",
    )
    .bind(username)
    .bind(req.display_name.trim())
    .bind(req.email.trim())
    .bind(&password_hash)
    .bind(req.is_admin)
    .bind(&global_permissions)
    .bind(req.is_active)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("username '{username}' already exists"));
            }
        }
        AppError::from(e)
    })?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(&state, "create_user", "user", Some(&user.id.to_string()), &actor).await;

    Ok((StatusCode::CREATED, Json(UserResponse::from(user))))
}

/// 确保操作后至少保留一个活跃管理员
async fn ensure_another_active_admin_exists(db: &sqlx::PgPool, exclude_id: Uuid) -> AppResult<()> {
    let (other_admins,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM users WHERE is_admin = true AND is_active = true AND id <> $1",
    )
    .bind(exclude_id)
    .fetch_one(db)
    .await?;

    if other_admins == 0 {
        return Err(AppError::Validation(
            "系统必须至少保留一个启用的超级管理员账号".into(),
        ));
    }
    Ok(())
}

/// PUT /api/users/{id}
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateUserRequest>,
) -> AppResult<Json<UserResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "user.manage")?;

    let existing = sqlx::query_as::<_, User>(
        "SELECT id, username, display_name, email, password_hash, is_admin, global_permissions, \
                is_active, token_version, last_login_at, created_at, updated_at \
         FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("user {id} not found")))?;

    let new_is_admin = req.is_admin.unwrap_or(existing.is_admin);
    let new_is_active = req.is_active.unwrap_or(existing.is_active);
    if existing.is_admin && existing.is_active && (!new_is_admin || !new_is_active) {
        ensure_another_active_admin_exists(&state.db, id).await?;
    }

    let new_display_name = req
        .display_name
        .map(|s| s.trim().to_string())
        .unwrap_or(existing.display_name);
    let new_email = req
        .email
        .map(|s| s.trim().to_string())
        .unwrap_or(existing.email);
    let new_global_perms = match req.global_permissions {
        Some(ref perms) => sanitize_global_perms(perms, new_is_admin)?,
        None => {
            if new_is_admin {
                GLOBAL_PERMISSIONS.iter().map(|s| (*s).to_string()).collect()
            } else {
                existing.global_permissions.clone()
            }
        }
    };

    let bump_token = new_is_admin != existing.is_admin
        || new_is_active != existing.is_active
        || new_global_perms != existing.global_permissions;

    let updated = sqlx::query_as::<_, User>(
        "UPDATE users \
         SET display_name = $2, \
             email = $3, \
             is_admin = $4, \
             global_permissions = $5, \
             is_active = $6, \
             token_version = CASE WHEN $7 THEN token_version + 1 ELSE token_version END, \
             updated_at = now() \
         WHERE id = $1 \
         RETURNING id, username, display_name, email, password_hash, is_admin, global_permissions, \
                   is_active, token_version, last_login_at, created_at, updated_at",
    )
    .bind(id)
    .bind(&new_display_name)
    .bind(&new_email)
    .bind(new_is_admin)
    .bind(&new_global_perms)
    .bind(new_is_active)
    .bind(bump_token)
    .fetch_one(&state.db)
    .await?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(&state, "update_user", "user", Some(&id.to_string()), &actor).await;

    Ok(Json(UserResponse::from(updated)))
}

/// POST /api/users/{id}/reset-password
pub async fn reset_password(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Json(req): Json<ResetPasswordRequest>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "user.manage")?;

    if req.new_password.len() < 6 {
        return Err(AppError::Validation(
            "new password must be at least 6 characters".into(),
        ));
    }

    let hash = hash_password(&req.new_password).map_err(AppError::Internal)?;
    let res = sqlx::query(
        "UPDATE users SET password_hash = $2, token_version = token_version + 1, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&hash)
    .execute(&state.db)
    .await?;

    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("user {id} not found")));
    }

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(&state, "reset_password", "user", Some(&id.to_string()), &actor).await;

    Ok(StatusCode::NO_CONTENT)
}

/// DELETE /api/users/{id}
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "user.manage")?;

    if let Some(Extension(ref actor)) = auth {
        if actor.id == id {
            return Err(AppError::Validation("不能删除当前登录账号".into()));
        }
    }

    let target: Option<(bool, bool)> =
        sqlx::query_as("SELECT is_admin, is_active FROM users WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;

    let Some((is_admin, is_active)) = target else {
        return Err(AppError::NotFound(format!("user {id} not found")));
    };
    if is_admin && is_active {
        ensure_another_active_admin_exists(&state.db, id).await?;
    }

    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_user", "user", Some(&id.to_string()), &actor).await;

    Ok(StatusCode::NO_CONTENT)
}
