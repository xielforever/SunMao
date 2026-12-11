//! 代码托管源实例管理 API (`git_providers`: GitLab / GitHub / Gitee / Generic)

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Deserialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit_full;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{
    AssetReferenceItem, AssetReferencesResponse, CreateGitProviderRequest, GitProviderResponse,
    GitRepoSummary, TestGitProviderRequest, TestGitProviderResponse, UpdateGitProviderRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::GitProvider;

#[derive(Debug, Deserialize)]
pub struct GitProviderQuery {
    pub provider: Option<String>,
    pub q: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RepoSearchQuery {
    pub q: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BranchListQuery {
    pub repo: String,
}

#[derive(sqlx::FromRow)]
struct GitProviderJoinRow {
    id: Uuid,
    name: String,
    provider: String,
    base_url: String,
    api_base_url: String,
    credential_id: Option<Uuid>,
    credential_name: Option<String>,
    webhook_secret_enc: Option<String>,
    tls_verify: bool,
    ca_cert: Option<String>,
    description: String,
    last_tested_at: Option<chrono::DateTime<chrono::Utc>>,
    last_test_ok: Option<bool>,
    last_test_message: Option<String>,
    last_test_details: Option<serde_json::Value>,
    created_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
}

fn build_webhook_url(state: &AppState, provider_id: Uuid) -> String {
    let base = state.current_config().server.public_url.clone();
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        format!("/api/webhooks/git/{provider_id}")
    } else {
        format!("{trimmed}/api/webhooks/git/{provider_id}")
    }
}

fn row_to_response(state: &AppState, r: GitProviderJoinRow) -> GitProviderResponse {
    let has_webhook_secret = r
        .webhook_secret_enc
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_ca_cert = r.ca_cert.as_deref().is_some_and(|s| !s.trim().is_empty());
    let webhook_url = build_webhook_url(state, r.id);
    GitProviderResponse {
        id: r.id,
        name: r.name,
        provider: r.provider,
        base_url: r.base_url,
        api_base_url: r.api_base_url,
        credential_id: r.credential_id,
        credential_name: r.credential_name,
        has_webhook_secret,
        webhook_url,
        tls_verify: r.tls_verify,
        has_ca_cert,
        ca_cert: r.ca_cert,
        description: r.description,
        last_tested_at: r.last_tested_at,
        last_test_ok: r.last_test_ok,
        last_test_message: r.last_test_message,
        last_test_details: r.last_test_details,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

fn normalize_provider(raw: &str) -> AppResult<String> {
    let p = raw.trim().to_ascii_lowercase();
    if matches!(p.as_str(), "gitlab" | "github" | "gitee" | "generic") {
        Ok(p)
    } else {
        Err(AppError::Validation(
            "provider must be 'gitlab', 'github', 'gitee', or 'generic'".into(),
        ))
    }
}

fn normalize_url_with_default(raw: &str, default_url: &str) -> AppResult<String> {
    let t = raw.trim().trim_end_matches('/');
    if t.is_empty() {
        if default_url.is_empty() {
            return Err(AppError::Validation("base_url is required".into()));
        }
        return Ok(default_url.to_string());
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Ok(t.to_string())
    } else {
        Ok(format!("https://{t}"))
    }
}

fn default_urls_for_provider(provider: &str, base_url: &str, api_base_url: &str) -> AppResult<(String, String)> {
    let base = match provider {
        "github" => normalize_url_with_default(base_url, "https://github.com")?,
        "gitee" => normalize_url_with_default(base_url, "https://gitee.com")?,
        "gitlab" => normalize_url_with_default(base_url, "https://gitlab.com")?,
        _ => normalize_url_with_default(base_url, "")?,
    };
    let api_trimmed = api_base_url.trim().trim_end_matches('/');
    let api = if !api_trimmed.is_empty() {
        normalize_url_with_default(api_trimmed, "")?
    } else {
        match provider {
            "github" => {
                if base.eq_ignore_ascii_case("https://github.com") {
                    "https://api.github.com".to_string()
                } else {
                    format!("{base}/api/v3")
                }
            }
            "gitee" => format!("{base}/api/v5"),
            "gitlab" => format!("{base}/api/v4"),
            _ => base.clone(),
        }
    };
    Ok((base, api))
}

fn encrypt_webhook_secret(state: &AppState, raw: Option<&str>) -> AppResult<Option<String>> {
    let Some(secret) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if let Some(key) = state
        .current_config()
        .auth
        .resolved_encryption_key()
        .or_else(sunmao_shared::crypto::load_encryption_key)
    {
        let cipher = sunmao_shared::crypto::encrypt(secret, &key)
            .map_err(|e| AppError::Internal(format!("encrypt webhook secret error: {e}")))?;
        Ok(Some(format!("enc:{cipher}")))
    } else {
        Ok(Some(secret.to_string()))
    }
}

async fn validate_git_credential(db: &sqlx::PgPool, cred_id: Uuid) -> AppResult<()> {
    let row: Option<(String, String, Vec<String>)> = sqlx::query_as(
        "SELECT c.cred_type, c.scope, ct.capabilities \
         FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await?;
    let Some((ctype, scope, caps)) = row else {
        return Err(AppError::Validation(format!("credential {cred_id} not found")));
    };
    if scope != "global" {
        return Err(AppError::Forbidden(
            "代码托管源实例只能绑定全局作用域（global）凭证".into(),
        ));
    }
    if !caps.iter().any(|c| c == "git_clone") {
        return Err(AppError::Validation(format!(
            "凭证类型 '{ctype}' 不具备 git_clone 能力"
        )));
    }
    Ok(())
}

async fn fetch_one_response(state: &AppState, id: Uuid) -> AppResult<GitProviderResponse> {
    let row: GitProviderJoinRow = sqlx::query_as(
        "SELECT gp.id, gp.name, gp.provider, gp.base_url, gp.api_base_url, gp.credential_id, \
                c.name AS credential_name, gp.webhook_secret_enc, gp.tls_verify, gp.ca_cert, \
                gp.description, gp.last_tested_at, gp.last_test_ok, gp.last_test_message, \
                gp.last_test_details, gp.created_at, gp.updated_at \
         FROM git_providers gp \
         LEFT JOIN credentials c ON c.id = gp.credential_id \
         WHERE gp.id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("git_provider {id} not found")))?;
    Ok(row_to_response(state, row))
}

/// GET /api/git-providers
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<GitProviderQuery>,
) -> AppResult<Json<Vec<GitProviderResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "git_provider.read")?;
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT gp.id, gp.name, gp.provider, gp.base_url, gp.api_base_url, gp.credential_id, \
                c.name AS credential_name, gp.webhook_secret_enc, gp.tls_verify, gp.ca_cert, \
                gp.description, gp.last_tested_at, gp.last_test_ok, gp.last_test_message, \
                gp.last_test_details, gp.created_at, gp.updated_at \
         FROM git_providers gp \
         LEFT JOIN credentials c ON c.id = gp.credential_id \
         WHERE 1=1",
    );
    if let Some(ref p) = query.provider {
        let pt = p.trim().to_ascii_lowercase();
        if !pt.is_empty() {
            qb.push(" AND gp.provider = ");
            qb.push_bind(pt);
        }
    }
    if let Some(ref q) = query.q {
        let qt = q.trim();
        if !qt.is_empty() {
            qb.push(" AND (gp.name ILIKE ");
            qb.push_bind(format!("%{qt}%"));
            qb.push(" OR gp.base_url ILIKE ");
            qb.push_bind(format!("%{qt}%"));
            qb.push(")");
        }
    }
    qb.push(" ORDER BY gp.created_at DESC");

    let rows: Vec<GitProviderJoinRow> = qb.build_query_as().fetch_all(&state.db).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| row_to_response(&state, r))
            .collect(),
    ))
}

/// GET /api/git-providers/{id}
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<GitProviderResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "git_provider.read")?;
    Ok(Json(fetch_one_response(&state, id).await?))
}

/// POST /api/git-providers
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateGitProviderRequest>,
) -> AppResult<(StatusCode, Json<GitProviderResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "git_provider.manage")?;
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }
    let provider = normalize_provider(&req.provider)?;
    let (base_url, api_base_url) =
        default_urls_for_provider(&provider, &req.base_url, &req.api_base_url)?;
    if let Some(cid) = req.credential_id {
        validate_git_credential(&state.db, cid).await?;
    }
    let webhook_secret_enc = encrypt_webhook_secret(&state, req.webhook_secret.as_deref())?;
    let ca_cert = req
        .ca_cert
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO git_providers \
         (name, provider, base_url, api_base_url, credential_id, webhook_secret_enc, \
          tls_verify, ca_cert, description) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
         RETURNING id",
    )
    .bind(&name)
    .bind(&provider)
    .bind(&base_url)
    .bind(&api_base_url)
    .bind(req.credential_id)
    .bind(&webhook_secret_enc)
    .bind(req.tls_verify)
    .bind(&ca_cert)
    .bind(req.description.trim())
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("git_provider '{name}' already exists"));
            }
        }
        AppError::from(e)
    })?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "create_git_provider",
        "git_provider",
        Some(&id.to_string()),
        &username,
        "",
        serde_json::json!({ "name": name, "provider": provider, "base_url": base_url }),
    )
    .await;

    Ok((StatusCode::CREATED, Json(fetch_one_response(&state, id).await?)))
}

/// PUT /api/git-providers/{id}
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateGitProviderRequest>,
) -> AppResult<Json<GitProviderResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "git_provider.manage")?;
    let existing: GitProvider = sqlx::query_as("SELECT * FROM git_providers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("git_provider {id} not found")))?;

    let next_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.name)
        .to_string();
    let next_provider = match req.provider.as_deref() {
        Some(p) => normalize_provider(p)?,
        None => existing.provider.clone(),
    };
    let next_base_in = req.base_url.as_deref().unwrap_or(&existing.base_url);
    let next_api_in = req.api_base_url.as_deref().unwrap_or(&existing.api_base_url);
    let (next_base_url, next_api_base_url) =
        default_urls_for_provider(&next_provider, next_base_in, next_api_in)?;

    if !req.clear_credential {
        if let Some(cid) = req.credential_id {
            validate_git_credential(&state.db, cid).await?;
        }
    }
    let next_credential_id = if req.clear_credential {
        None
    } else {
        req.credential_id.or(existing.credential_id)
    };
    let next_webhook_secret_enc = if req.clear_webhook_secret {
        None
    } else if let Some(ref raw) = req.webhook_secret {
        if raw.trim().is_empty() {
            existing.webhook_secret_enc
        } else {
            encrypt_webhook_secret(&state, Some(raw))?
        }
    } else {
        existing.webhook_secret_enc
    };
    let next_ca_cert = if req.clear_ca_cert {
        None
    } else if let Some(ref c) = req.ca_cert {
        let trimmed = c.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    } else {
        existing.ca_cert
    };

    sqlx::query(
        "UPDATE git_providers SET \
         name = $2, provider = $3, base_url = $4, api_base_url = $5, credential_id = $6, \
         webhook_secret_enc = $7, tls_verify = COALESCE($8, tls_verify), ca_cert = $9, \
         description = COALESCE($10, description), updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&next_name)
    .bind(&next_provider)
    .bind(&next_base_url)
    .bind(&next_api_base_url)
    .bind(next_credential_id)
    .bind(&next_webhook_secret_enc)
    .bind(req.tls_verify)
    .bind(&next_ca_cert)
    .bind(req.description.as_deref().map(str::trim))
    .execute(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("git_provider '{next_name}' already exists"));
            }
        }
        AppError::from(e)
    })?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "update_git_provider",
        "git_provider",
        Some(&id.to_string()),
        &username,
        "",
        serde_json::json!({ "name": next_name, "provider": next_provider }),
    )
    .await;

    Ok(Json(fetch_one_response(&state, id).await?))
}

/// GET /api/git-providers/{id}/references
pub async fn references(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<AssetReferencesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "git_provider.read")?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM git_providers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("git_provider {id} not found")));
    };
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT id, name, repo_url FROM projects WHERE git_provider_id = $1 ORDER BY name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let references = rows
        .into_iter()
        .map(|(pid, pname, repo_url)| AssetReferenceItem {
            kind: "project".to_string(),
            id: pid,
            name: pname,
            detail: Some(repo_url),
        })
        .collect();
    Ok(Json(AssetReferencesResponse {
        resource_type: "git_provider".to_string(),
        resource_id: id,
        resource_name: name,
        references,
    }))
}

/// DELETE /api/git-providers/{id}
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "git_provider.manage")?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM git_providers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("git_provider {id} not found")));
    };
    let proj_names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM projects WHERE git_provider_id = $1 ORDER BY name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    if !proj_names.is_empty() {
        return Err(AppError::Conflict(format!(
            "代码托管源 '{}' 正被项目引用（{}），无法删除",
            name,
            proj_names.join("、")
        )));
    }

    sqlx::query("DELETE FROM git_providers WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "delete_git_provider",
        "git_provider",
        Some(&id.to_string()),
        &username,
        "",
        serde_json::json!({ "name": name }),
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

async fn resolve_git_token(db: &sqlx::PgPool, cred_id: Option<Uuid>) -> AppResult<Option<String>> {
    let Some(cid) = cred_id else {
        return Ok(None);
    };
    let mut data: serde_json::Value = sqlx::query_scalar("SELECT data FROM credentials WHERE id = $1")
        .bind(cid)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::Validation(format!("credential {cid} not found")))?;
    if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| AppError::Internal(format!("decrypt credential error: {e}")))?;
    }
    Ok(data
        .get("token")
        .or_else(|| data.get("password"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string))
}

fn build_git_http_client(tls_verify: bool, ca_cert: Option<&str>) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("SunMao-CI/0.3");
    if !tls_verify {
        builder = builder.danger_accept_invalid_certs(true);
    }
    if let Some(pem) = ca_cert.map(str::trim).filter(|s| !s.is_empty()) {
        let cert = reqwest::Certificate::from_pem(pem.as_bytes())
            .map_err(|e| format!("自定义 CA 证书 PEM 解析失败: {e}"))?;
        builder = builder.add_root_certificate(cert);
    }
    builder.build().map_err(|e| format!("构建 HTTP 客户端失败: {e}"))
}

async fn run_provider_probe(
    provider: &str,
    base_url: &str,
    api_base_url: &str,
    token: Option<&str>,
    tls_verify: bool,
    ca_cert: Option<&str>,
) -> TestGitProviderResponse {
    let start = Instant::now();
    let client = match build_git_http_client(tls_verify, ca_cert) {
        Ok(c) => c,
        Err(msg) => {
            return TestGitProviderResponse {
                ok: false,
                message: msg,
                provider: provider.to_string(),
                login: None,
                account_url: None,
                status_code: None,
                latency_ms: Some(start.elapsed().as_millis() as u64),
            };
        }
    };

    let (url, needs_auth) = match provider {
        "github" => (format!("{}/user", api_base_url.trim_end_matches('/')), token.is_some()),
        "gitlab" => (format!("{}/user", api_base_url.trim_end_matches('/')), token.is_some()),
        "gitee" => (format!("{}/user", api_base_url.trim_end_matches('/')), token.is_some()),
        _ => (base_url.to_string(), false),
    };

    let mut req = client.get(&url);
    if needs_auth {
        if let Some(tok) = token {
            req = match provider {
                "gitlab" => req.header("PRIVATE-TOKEN", tok),
                "gitee" => req.query(&[("access_token", tok)]),
                _ => req.bearer_auth(tok),
            };
        }
    } else if provider == "generic" {
        if let Some(tok) = token {
            req = req.bearer_auth(tok);
        }
    } else if token.is_none() {
        // Without token, still check base_url reachability
        req = client.get(base_url);
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return TestGitProviderResponse {
                ok: false,
                message: format!("无法连接代码托管源 ({url}): {e}"),
                provider: provider.to_string(),
                login: None,
                account_url: None,
                status_code: None,
                latency_ms: Some(start.elapsed().as_millis() as u64),
            };
        }
    };
    let status = resp.status().as_u16();
    let latency = start.elapsed().as_millis() as u64;
    if !resp.status().is_success() {
        return TestGitProviderResponse {
            ok: false,
            message: format!("代码托管源探测返回 HTTP {status}"),
            provider: provider.to_string(),
            login: None,
            account_url: None,
            status_code: Some(status),
            latency_ms: Some(latency),
        };
    }

    if token.is_some() && provider != "generic" {
        let json: serde_json::Value = resp.json().await.unwrap_or_default();
        let login = json
            .get("username")
            .or_else(|| json.get("login"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let account_url = json
            .get("web_url")
            .or_else(|| json.get("html_url"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        TestGitProviderResponse {
            ok: true,
            message: format!(
                "连接成功（{}，HTTP {status}）",
                login.as_deref().unwrap_or("已认证")
            ),
            provider: provider.to_string(),
            login,
            account_url,
            status_code: Some(status),
            latency_ms: Some(latency),
        }
    } else {
        TestGitProviderResponse {
            ok: true,
            message: format!("端点可达（HTTP {status}）"),
            provider: provider.to_string(),
            login: None,
            account_url: None,
            status_code: Some(status),
            latency_ms: Some(latency),
        }
    }
}

/// POST /api/git-providers/test-draft
pub async fn test_draft(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<TestGitProviderRequest>,
) -> AppResult<Json<TestGitProviderResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "git_provider.manage")?;
    let provider = normalize_provider(&req.provider)?;
    let (base_url, api_base_url) =
        default_urls_for_provider(&provider, &req.base_url, &req.api_base_url)?;
    let token = resolve_git_token(&state.db, req.credential_id).await?;
    Ok(Json(
        run_provider_probe(
            &provider,
            &base_url,
            &api_base_url,
            token.as_deref(),
            req.tls_verify,
            req.ca_cert.as_deref(),
        )
        .await,
    ))
}

/// POST /api/git-providers/{id}/test
pub async fn test_existing(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<TestGitProviderResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "git_provider.manage")?;
    let gp: GitProvider = sqlx::query_as("SELECT * FROM git_providers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("git_provider {id} not found")))?;
    let token = resolve_git_token(&state.db, gp.credential_id).await?;
    let res = run_provider_probe(
        &gp.provider,
        &gp.base_url,
        &gp.api_base_url,
        token.as_deref(),
        gp.tls_verify,
        gp.ca_cert.as_deref(),
    )
    .await;

    let details = serde_json::to_value(&res).ok();
    sqlx::query(
        "UPDATE git_providers \
         SET last_tested_at = now(), last_test_ok = $2, last_test_message = $3, \
             last_test_details = $4, updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(res.ok)
    .bind(&res.message)
    .bind(&details)
    .execute(&state.db)
    .await?;

    Ok(Json(res))
}

/// GET /api/git-providers/{id}/repos
pub async fn list_repos(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Query(query): Query<RepoSearchQuery>,
) -> AppResult<Json<Vec<GitRepoSummary>>> {
    require_global(auth.as_ref().map(|e| &e.0), "overall.read")?;
    let gp: GitProvider = sqlx::query_as("SELECT * FROM git_providers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("git_provider {id} not found")))?;
    let token = resolve_git_token(&state.db, gp.credential_id).await?;
    let client = build_git_http_client(gp.tls_verify, gp.ca_cert.as_deref())
        .map_err(AppError::Internal)?;

    let q_str = query.q.as_deref().map(str::trim).unwrap_or("");
    let api_base = gp.api_base_url.trim_end_matches('/');

    let items: serde_json::Value = match gp.provider.as_str() {
        "gitlab" => {
            let mut req = client
                .get(format!("{api_base}/projects"))
                .query(&[("membership", "true"), ("per_page", "50")]);
            if !q_str.is_empty() {
                req = req.query(&[("search", q_str)]);
            }
            if let Some(ref tok) = token {
                req = req.header("PRIVATE-TOKEN", tok);
            }
            let resp = req.send().await.map_err(|e| AppError::Internal(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(AppError::Validation(format!("GitLab repos query failed: HTTP {}", resp.status())));
            }
            resp.json().await.map_err(|e| AppError::Internal(e.to_string()))?
        }
        "github" => {
            let mut req = client
                .get(format!("{api_base}/user/repos"))
                .query(&[("per_page", "50"), ("sort", "updated")]);
            if let Some(ref tok) = token {
                req = req.bearer_auth(tok);
            }
            let resp = req.send().await.map_err(|e| AppError::Internal(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(AppError::Validation(format!("GitHub repos query failed: HTTP {}", resp.status())));
            }
            resp.json().await.map_err(|e| AppError::Internal(e.to_string()))?
        }
        "gitee" => {
            let mut req = client
                .get(format!("{api_base}/user/repos"))
                .query(&[("per_page", "50"), ("sort", "updated")]);
            if !q_str.is_empty() {
                req = req.query(&[("q", q_str)]);
            }
            if let Some(ref tok) = token {
                req = req.query(&[("access_token", tok.as_str())]);
            }
            let resp = req.send().await.map_err(|e| AppError::Internal(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(AppError::Validation(format!("Gitee repos query failed: HTTP {}", resp.status())));
            }
            resp.json().await.map_err(|e| AppError::Internal(e.to_string()))?
        }
        _ => return Ok(Json(Vec::new())),
    };

    let arr = items.as_array().cloned().unwrap_or_default();
    let q_lower = q_str.to_ascii_lowercase();
    let mut out = Vec::new();
    for item in arr {
        let full_name = item
            .get("path_with_namespace")
            .or_else(|| item.get("full_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if full_name.is_empty() {
            continue;
        }
        if !q_lower.is_empty() && !full_name.to_ascii_lowercase().contains(&q_lower) {
            continue;
        }
        let clone_url = item
            .get("http_url_to_repo")
            .or_else(|| item.get("clone_url"))
            .or_else(|| item.get("html_url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let ssh_url = item
            .get("ssh_url_to_repo")
            .or_else(|| item.get("ssh_url"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let default_branch = item
            .get("default_branch")
            .and_then(|v| v.as_str())
            .unwrap_or("main")
            .to_string();
        let private = item
            .get("private")
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| {
                item.get("visibility")
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| v != "public")
            });
        let description = item
            .get("description")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        out.push(GitRepoSummary {
            full_name,
            clone_url,
            ssh_url,
            default_branch,
            private,
            description,
        });
    }
    Ok(Json(out))
}

/// GET /api/git-providers/{id}/branches?repo=...
pub async fn list_branches(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Query(query): Query<BranchListQuery>,
) -> AppResult<Json<Vec<crate::handlers::git_host::BranchInfo>>> {
    require_global(auth.as_ref().map(|e| &e.0), "overall.read")?;
    let repo = query.repo.trim();
    if repo.is_empty() {
        return Err(AppError::Validation("repo query param is required".into()));
    }
    let gp: GitProvider = sqlx::query_as("SELECT * FROM git_providers WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("git_provider {id} not found")))?;
    let token = resolve_git_token(&state.db, gp.credential_id).await?;
    let client = build_git_http_client(gp.tls_verify, gp.ca_cert.as_deref())
        .map_err(AppError::Internal)?;
    let api_base = gp.api_base_url.trim_end_matches('/');

    let raw_arr: Vec<serde_json::Value> = match gp.provider.as_str() {
        "gitlab" => {
            let encoded = repo.replace('/', "%2F");
            let mut req = client
                .get(format!("{api_base}/projects/{encoded}/repository/branches"))
                .query(&[("per_page", "100")]);
            if let Some(ref tok) = token {
                req = req.header("PRIVATE-TOKEN", tok);
            }
            let resp = req.send().await.map_err(|e| AppError::Internal(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(AppError::Validation(format!("GitLab branches failed: HTTP {}", resp.status())));
            }
            resp.json().await.map_err(|e| AppError::Internal(e.to_string()))?
        }
        "github" => {
            let mut req = client
                .get(format!("{api_base}/repos/{repo}/branches"))
                .query(&[("per_page", "100")]);
            if let Some(ref tok) = token {
                req = req.bearer_auth(tok);
            }
            let resp = req.send().await.map_err(|e| AppError::Internal(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(AppError::Validation(format!("GitHub branches failed: HTTP {}", resp.status())));
            }
            resp.json().await.map_err(|e| AppError::Internal(e.to_string()))?
        }
        "gitee" => {
            let mut req = client
                .get(format!("{api_base}/repos/{repo}/branches"))
                .query(&[("per_page", "100")]);
            if let Some(ref tok) = token {
                req = req.query(&[("access_token", tok.as_str())]);
            }
            let resp = req.send().await.map_err(|e| AppError::Internal(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(AppError::Validation(format!("Gitee branches failed: HTTP {}", resp.status())));
            }
            resp.json().await.map_err(|e| AppError::Internal(e.to_string()))?
        }
        _ => Vec::new(),
    };

    let branches = raw_arr
        .into_iter()
        .filter_map(|v| {
            v.get("name")
                .and_then(|n| n.as_str())
                .map(|n| crate::handlers::git_host::BranchInfo {
                    name: n.to_string(),
                })
        })
        .collect();
    Ok(Json(branches))
}
