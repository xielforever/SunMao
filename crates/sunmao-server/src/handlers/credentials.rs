//! 凭证管理 API

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use uuid::Uuid;

use crate::app_state::AppState;
use sunmao_shared::dto::{CreateCredentialRequest, CredentialResponse, ListResponse};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::Credential;

/// GET /api/credentials
pub async fn list(State(state): State<AppState>) -> AppResult<Json<ListResponse<CredentialResponse>>> {
    let rows = sqlx::query_as::<_, Credential>(
        "SELECT id, name, cred_type, data, created_at FROM credentials ORDER BY created_at DESC"
    )
    .fetch_all(&state.db)
    .await?;

    let total = rows.len() as i64;
    let items = rows.into_iter().map(CredentialResponse::from).collect();

    Ok(Json(ListResponse { items, total }))
}

/// POST /api/credentials
pub async fn create(
    State(state): State<AppState>,
    Json(req): Json<CreateCredentialRequest>,
) -> AppResult<(StatusCode, Json<CredentialResponse>)> {
    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.cred_type.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("cred_type is required".into()));
    }

    let credential = sqlx::query_as::<_, Credential>(
        r#"INSERT INTO credentials (name, cred_type, data)
           VALUES ($1, $2, $3)
           RETURNING id, name, cred_type, data, created_at"#
    )
    .bind(&req.name)
    .bind(&req.cred_type)
    .bind(&req.data)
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

    Ok((StatusCode::CREATED, Json(CredentialResponse::from(credential))))
}

/// DELETE /api/credentials/:id
pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let result = sqlx::query("DELETE FROM credentials WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("credential {} not found", id)));
    }

    Ok(StatusCode::NO_CONTENT)
}
