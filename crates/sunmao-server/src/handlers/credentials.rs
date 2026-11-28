//! 凭证管理 API

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{CreateCredentialRequest, CredentialResponse, ListResponse, PaginationParams};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::Credential;

/// GET /api/credentials
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(pagination): Query<PaginationParams>,
) -> AppResult<Json<ListResponse<CredentialResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "credential.read")?;

    let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM credentials")
        .fetch_one(&state.db)
        .await?;

    let mut rows = sqlx::query_as::<_, Credential>(
        "SELECT id, name, cred_type, data, created_at FROM credentials ORDER BY created_at DESC LIMIT $1 OFFSET $2"
    )
    .bind(pagination.limit())
    .bind(pagination.offset())
    .fetch_all(&state.db)
    .await?;

    backfill_missing_account_urls(&state, &mut rows).await;

    let items = rows.into_iter().map(CredentialResponse::from).collect();

    Ok(Json(ListResponse { items, total: total.0, page: pagination.page, page_size: pagination.limit() }))
}

/// 为早期创建、尚未记录 `account_url` 的 GitHub/Gitee 凭证做一次懒回填（最多并发 5 条，单条超时 5s）。
async fn backfill_missing_account_urls(state: &AppState, rows: &mut [Credential]) {
    let cfg = state.current_config();
    let enc_key = cfg.auth.resolved_encryption_key();
    let api_base = cfg.gitee.api_base.clone();

    let mut targets: Vec<(usize, Uuid, String, String)> = Vec::new();
    for (idx, row) in rows.iter().enumerate() {
        if targets.len() >= 5 {
            break;
        }
        if !matches!(row.cred_type.as_str(), "github_token" | "gitee_token") {
            continue;
        }
        let has_url = row
            .data
            .get("account_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .is_some();
        if has_url {
            continue;
        }
        let mut decrypted = row.data.clone();
        if let Some(ref key) = enc_key {
            if sunmao_shared::crypto::decrypt_sensitive_fields(&mut decrypted, key).is_err() {
                continue;
            }
        }
        if let Some(token) = decrypted
            .get("token")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            targets.push((idx, row.id, row.cred_type.clone(), token.to_string()));
        }
    }

    if targets.is_empty() {
        return;
    }

    let results = futures_util::future::join_all(targets.into_iter().map(|(idx, id, orig_type, token)| {
        let api_base = api_base.clone();
        async move {
            let effective_type = crate::handlers::gitee::effective_git_cred_type(&orig_type, &token).to_string();
            let url = crate::handlers::gitee::lookup_account_url(&api_base, &effective_type, &token).await;
            (idx, id, orig_type, effective_type, url)
        }
    }))
    .await;

    for (idx, id, orig_type, effective_type, url) in results {
        let Some(url) = url else { continue };
        let upgraded = effective_type != orig_type;
        let persisted = if upgraded {
            sqlx::query(
                "UPDATE credentials
                 SET cred_type = $2,
                     data = jsonb_set(
                         jsonb_set(data, '{account_url}', to_jsonb($3::text), true),
                         '{username}',
                         CASE
                             WHEN NULLIF(BTRIM(COALESCE(data->>'username', '')), '') IS NULL
                             THEN to_jsonb('x-access-token'::text)
                             ELSE data->'username'
                         END,
                         true
                     )
                 WHERE id = $1",
            )
            .bind(id)
            .bind(&effective_type)
            .bind(&url)
            .execute(&state.db)
            .await
        } else {
            sqlx::query(
                "UPDATE credentials SET data = jsonb_set(data, '{account_url}', to_jsonb($2::text), true) WHERE id = $1",
            )
            .bind(id)
            .bind(&url)
            .execute(&state.db)
            .await
        };

        if persisted.is_ok() {
            if upgraded {
                rows[idx].cred_type = effective_type;
            }
            if let Some(obj) = rows[idx].data.as_object_mut() {
                obj.insert("account_url".to_string(), serde_json::Value::String(url));
            }
        }
    }
}

/// POST /api/credentials
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateCredentialRequest>,
) -> AppResult<(StatusCode, Json<CredentialResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.cred_type.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("cred_type is required".into()));
    }

    // 加密敏感字段（如果配置了加密密钥）
    let mut data = req.data.clone();
    let mut cred_type = req.cred_type.trim().to_string();
    let cfg = state.current_config();
    if matches!(cred_type.as_str(), "github_token" | "gitee_token") {
        let token = data
            .get("token")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        if let Some(token) = token {
            cred_type = crate::handlers::gitee::effective_git_cred_type(&cred_type, &token).to_string();
            if let Some(url) = crate::handlers::gitee::lookup_account_url(
                &cfg.gitee.api_base,
                &cred_type,
                &token,
            )
            .await
            {
                data["account_url"] = serde_json::Value::String(url);
            }
        }
    }
    if cred_type == "github_token" {
        let username = data
            .get("username")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty());
        if username.is_none() {
            data["username"] = serde_json::Value::String("x-access-token".into());
        }
    }
    if let Some(key) = cfg.auth.resolved_encryption_key() {
        sunmao_shared::crypto::encrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| sunmao_shared::AppError::Internal(format!("encryption error: {}", e)))?;
        if cred_type == "kubeconfig" {
            if let Some(obj) = data.as_object_mut() {
                if let Some(plain) = obj.get("content").and_then(|v| v.as_str()).map(str::to_string) {
                    if !plain.starts_with("enc:") {
                        let encrypted = sunmao_shared::crypto::encrypt(&plain, &key).map_err(|e| {
                            sunmao_shared::AppError::Internal(format!("encryption error: {}", e))
                        })?;
                        obj.insert(
                            "content".to_string(),
                            serde_json::Value::String(format!("enc:{}", encrypted)),
                        );
                    }
                }
            }
        }
    }

    let credential = sqlx::query_as::<_, Credential>(
        r#"INSERT INTO credentials (name, cred_type, data)
           VALUES ($1, $2, $3)
           RETURNING id, name, cred_type, data, created_at"#
    )
    .bind(&req.name)
    .bind(&cred_type)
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
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;

    let result = sqlx::query("DELETE FROM credentials WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await
        .map_err(|e| {
            if let Some(db_err) = e.as_database_error() {
                if db_err.code().as_deref() == Some("23503") {
                    return sunmao_shared::AppError::Conflict(
                        "该凭证正在被执行环境或其他资源引用，无法删除".into(),
                    );
                }
            }
            sunmao_shared::AppError::from(e)
        })?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("credential {} not found", id)));
    }

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_credential", "credential", Some(&id.to_string()), &username).await;

    Ok(StatusCode::NO_CONTENT)
}
