//! 项目级权限矩阵 API（Jenkins 风格项目权限矩阵）

use axum::extract::{Path, State};
use axum::{Extension, Json};
use std::collections::BTreeSet;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::AuthUser;
use crate::middleware::rbac::{
    effective_project_perms, is_valid_project_perm, require_project,
};
use sunmao_shared::dto::{
    ProjectPermissionEntry, ProjectPermissionsResponse, UpdateProjectPermissionsRequest,
};
use sunmao_shared::error::{AppError, AppResult};

/// GET /api/projects/{id}/permissions
///
/// 具备 `project.read` 的用户可读取自己在项目上的有效权限（my_permissions）；
/// 具备 `project.configure` 时额外返回完整的项目成员权限矩阵条目。
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(project_id): Path<Uuid>,
) -> AppResult<Json<ProjectPermissionsResponse>> {
    let auth_ref = auth.as_ref().map(|e| &e.0);
    require_project(&state.db, auth_ref, project_id, "project.read").await?;

    let inherit: bool = sqlx::query_scalar(
        "SELECT inherit_global_permissions FROM projects WHERE id = $1",
    )
    .bind(project_id)
    .fetch_one(&state.db)
    .await?;

    let my_permissions = effective_project_perms(&state.db, auth_ref, project_id).await?;
    let can_configure = my_permissions.iter().any(|p| p == "project.configure");

    let entries = if can_configure {
        let rows = sqlx::query_as::<_, (Uuid, String, String, bool, Vec<String>)>(
            "SELECT pp.user_id, u.username, u.display_name, u.is_admin, pp.permissions \
             FROM project_permissions pp \
             JOIN users u ON u.id = pp.user_id \
             WHERE pp.project_id = $1 \
             ORDER BY u.username ASC",
        )
        .bind(project_id)
        .fetch_all(&state.db)
        .await?;

        rows.into_iter()
            .map(
                |(user_id, username, display_name, is_admin, permissions)| ProjectPermissionEntry {
                    user_id,
                    username,
                    display_name,
                    is_admin,
                    permissions,
                },
            )
            .collect()
    } else {
        vec![]
    };

    Ok(Json(ProjectPermissionsResponse {
        project_id,
        inherit_global_permissions: inherit,
        my_permissions,
        entries,
    }))
}

/// PUT /api/projects/{id}/permissions
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(project_id): Path<Uuid>,
    Json(req): Json<UpdateProjectPermissionsRequest>,
) -> AppResult<Json<ProjectPermissionsResponse>> {
    let auth_ref = auth.as_ref().map(|e| &e.0);
    require_project(&state.db, auth_ref, project_id, "project.configure").await?;

    // 校验所有权限项合法
    let mut normalized: Vec<(Uuid, Vec<String>)> = Vec::with_capacity(req.entries.len());
    let mut seen_users = BTreeSet::new();
    for entry in &req.entries {
        if !seen_users.insert(entry.user_id) {
            return Err(AppError::Validation(format!(
                "duplicate user_id {} in project permissions",
                entry.user_id
            )));
        }
        let mut set = BTreeSet::new();
        for p in &entry.permissions {
            if !is_valid_project_perm(p) {
                return Err(AppError::Validation(format!(
                    "unknown project permission '{p}'"
                )));
            }
            set.insert(p.clone());
        }
        if !set.is_empty() {
            // 任意写权限自动附带 project.read
            if set.iter().any(|p| p != "project.read") {
                set.insert("project.read".to_string());
            }
            normalized.push((entry.user_id, set.into_iter().collect()));
        }
    }

    let mut tx = state.db.begin().await?;
    let upd = sqlx::query(
        "UPDATE projects SET inherit_global_permissions = $2, updated_at = now() WHERE id = $1",
    )
    .bind(project_id)
    .bind(req.inherit_global_permissions)
    .execute(&mut *tx)
    .await?;
    if upd.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("project {project_id} not found")));
    }

    sqlx::query("DELETE FROM project_permissions WHERE project_id = $1")
        .bind(project_id)
        .execute(&mut *tx)
        .await?;

    for (user_id, perms) in &normalized {
        sqlx::query(
            "INSERT INTO project_permissions (project_id, user_id, permissions) VALUES ($1, $2, $3)",
        )
        .bind(project_id)
        .bind(user_id)
        .bind(perms)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            if let Some(db_err) = e.as_database_error() {
                if db_err.code().as_deref() == Some("23503") {
                    return AppError::Validation(format!("user {user_id} does not exist"));
                }
            }
            AppError::from(e)
        })?;
    }

    tx.commit().await?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "update_project_permissions",
        "project",
        Some(&project_id.to_string()),
        &actor,
    )
    .await;

    get(State(state), auth, Path(project_id)).await
}
