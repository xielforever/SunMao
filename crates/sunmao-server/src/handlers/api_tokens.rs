//! 个人访问令牌（PAT）管理 API

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::{extract_client_ip, log_audit_full};
use crate::middleware::auth::{generate_api_token, AuthUser};
use crate::middleware::rbac::{has_global_perm, is_valid_global_perm, is_valid_project_perm};
use sunmao_shared::dto::{ApiTokenResponse, CreateApiTokenRequest, CreateApiTokenResponse};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::ApiToken;

/// GET /api/auth/tokens
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<Vec<ApiTokenResponse>>> {
    let Some(Extension(user)) = auth else {
        return Ok(Json(vec![]));
    };
    let rows = sqlx::query_as::<_, ApiToken>(
        "SELECT id, user_id, name, token_prefix, token_hash, scopes, expires_at, last_used_at, revoked_at, created_at \
         FROM api_tokens WHERE user_id = $1 ORDER BY created_at DESC",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(rows.into_iter().map(ApiTokenResponse::from).collect()))
}

/// POST /api/auth/tokens
pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<CreateApiTokenRequest>,
) -> AppResult<(StatusCode, Json<CreateApiTokenResponse>)> {
    let Some(Extension(user)) = auth else {
        return Err(AppError::Validation(
            "auth is disabled in development mode".into(),
        ));
    };
    if user.token_scopes.is_some() {
        return Err(AppError::Forbidden(
            "scoped PAT cannot create new personal access tokens".into(),
        ));
    }

    let name = req.name.trim();
    if name.is_empty() || name.len() > 128 {
        return Err(AppError::Validation(
            "token name must be 1..=128 characters".into(),
        ));
    }

    let mut clean_scopes = Vec::with_capacity(req.scopes.len());
    for raw_scope in &req.scopes {
        let s = raw_scope.trim();
        if s != "*" && !is_valid_global_perm(s) && !is_valid_project_perm(s) {
            return Err(AppError::Validation(format!("invalid token scope: '{s}'")));
        }
        if !clean_scopes.iter().any(|existing| existing == s) {
            clean_scopes.push(s.to_string());
        }
    }

    let expires_at = match req.expires_in_days {
        Some(days) => {
            if !(1..=3650).contains(&days) {
                return Err(AppError::Validation(
                    "expires_in_days must be between 1 and 3650".into(),
                ));
            }
            Some(Utc::now() + Duration::days(days))
        }
        None => None,
    };

    let (raw_token, token_prefix, token_hash) = generate_api_token();
    let row = sqlx::query_as::<_, ApiToken>(
        "INSERT INTO api_tokens (user_id, name, token_prefix, token_hash, scopes, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         RETURNING id, user_id, name, token_prefix, token_hash, scopes, expires_at, last_used_at, revoked_at, created_at",
    )
    .bind(user.id)
    .bind(name)
    .bind(&token_prefix)
    .bind(&token_hash)
    .bind(&clean_scopes)
    .bind(expires_at)
    .fetch_one(&state.db)
    .await?;

    let client_ip = extract_client_ip(&headers);
    log_audit_full(
        &state,
        "create_api_token",
        "api_token",
        Some(&row.id.to_string()),
        &user.username,
        &client_ip,
        serde_json::json!({
            "name": row.name,
            "token_prefix": row.token_prefix,
            "scopes": row.scopes,
            "expires_at": row.expires_at,
        }),
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(CreateApiTokenResponse {
            token: raw_token,
            item: ApiTokenResponse::from(row),
        }),
    ))
}

/// DELETE /api/auth/tokens/:id
pub async fn revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let Some(Extension(user)) = auth else {
        return Err(AppError::Validation(
            "auth is disabled in development mode".into(),
        ));
    };
    if user.token_scopes.is_some() {
        return Err(AppError::Forbidden(
            "scoped PAT cannot revoke personal access tokens".into(),
        ));
    }

    let row: Option<(Uuid, String)> =
        sqlx::query_as("SELECT user_id, name FROM api_tokens WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((owner_id, token_name)) = row else {
        return Err(AppError::NotFound(format!("api_token {id} not found")));
    };

    if owner_id != user.id && !has_global_perm(&user, "user.manage") {
        return Err(AppError::Forbidden(
            "cannot revoke another user's personal access token".into(),
        ));
    }

    sqlx::query("UPDATE api_tokens SET revoked_at = COALESCE(revoked_at, now()) WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let client_ip = extract_client_ip(&headers);
    log_audit_full(
        &state,
        "revoke_api_token",
        "api_token",
        Some(&id.to_string()),
        &user.username,
        &client_ip,
        serde_json::json!({ "name": token_name, "owner_id": owner_id }),
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use crate::middleware::auth::{generate_api_token, hash_api_token};

    #[test]
    fn test_generate_and_hash_pat_format() {
        let (raw, prefix, hash) = generate_api_token();
        assert!(raw.starts_with("sm_pat_"));
        assert_eq!(raw.len(), 7 + 32 + 16);
        assert_eq!(prefix.len(), 15);
        assert!(raw.starts_with(&prefix));
        assert_eq!(hash.len(), 64);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(hash, hash_api_token(&raw));

        let (raw2, _, hash2) = generate_api_token();
        assert_ne!(raw, raw2);
        assert_ne!(hash, hash2);
    }
}
