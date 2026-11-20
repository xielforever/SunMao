//! 凭证管理 API

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::Claims;
use sunmao_shared::dto::{CreateCredentialRequest, CredentialResponse, ListResponse, PaginationParams};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::Credential;

/// GET /api/credentials
pub async fn list(
    State(state): State<AppState>,
    Query(pagination): Query<PaginationParams>,
) -> AppResult<Json<ListResponse<CredentialResponse>>> {
    let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM credentials")
        .fetch_one(&state.db)
        .await?;

    let rows = sqlx::query_as::<_, Credential>(
        "SELECT id, name, cred_type, data, created_at FROM credentials ORDER BY created_at DESC LIMIT $1 OFFSET $2"
    )
    .bind(pagination.limit())
    .bind(pagination.offset())
    .fetch_all(&state.db)
    .await?;

    let items = rows.into_iter().map(CredentialResponse::from).collect();

    Ok(Json(ListResponse { items, total: total.0, page: pagination.page, page_size: pagination.limit() }))
}

/// POST /api/credentials
pub async fn create(
    State(state): State<AppState>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateCredentialRequest>,
) -> AppResult<(StatusCode, Json<CredentialResponse>)> {
    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.cred_type.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("cred_type is required".into()));
    }

    // 加密敏感字段（如果配置了加密密钥）
    let mut data = req.data.clone();
    if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
        sunmao_shared::crypto::encrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| sunmao_shared::AppError::Internal(format!("encryption error: {}", e)))?;
    }

    let credential = sqlx::query_as::<_, Credential>(
        r#"INSERT INTO credentials (name, cred_type, data)
           VALUES ($1, $2, $3)
           RETURNING id, name, cred_type, data, created_at"#
    )
    .bind(&req.name)
    .bind(&req.cred_type)
    .bind(&data)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!(
                    "credential name '{}' already exists",
                    req.name
                ));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "create_credential", "credential", Some(&credential.id.to_string()), &username).await;

    Ok((StatusCode::CREATED, Json(CredentialResponse::from(credential))))
}

/// DELETE /api/credentials/:id
pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    let result = sqlx::query("DELETE FROM credentials WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("credential {} not found", id)));
    }

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_credential", "credential", Some(&id.to_string()), &username).await;

    Ok(StatusCode::NO_CONTENT)
}
