//! 制品与镜像仓库资产 API（统一管理 OCI/Docker 镜像仓库与 HTTP Helm 仓库）

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::Utc;
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::handlers::registry_probe::probe_oci_registry_endpoint;
use crate::middleware::audit::log_audit_full;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{
    ArtifactRegistryQuery, ArtifactRegistryResponse, AssetReferenceItem, AssetReferencesResponse,
    CreateArtifactRegistryRequest, HelmRepoChartSummary, InlineRegistryCredentialInput,
    TestArtifactRegistryRequest, TestArtifactRegistryResponse, UpdateArtifactRegistryRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::ArtifactRegistry;
use sunmao_shared::pipeline::PipelineDef;

const SELECT_REGISTRY_COLS: &str = "ar.id, ar.name, ar.kind, ar.endpoint, ar.default_namespace, \
    ar.credential_id, c.name AS credential_name, ar.tls_verify, ar.ca_cert, ar.is_mirror_proxy, \
    ar.mirror_for, ar.scope, ar.project_id, p.name AS project_name, ar.description, \
    ar.last_tested_at, ar.last_test_ok, ar.last_test_message, ar.last_test_details, \
    ar.created_at, ar.updated_at";

#[derive(sqlx::FromRow)]
struct RegistryJoinRow {
    id: Uuid,
    name: String,
    kind: String,
    endpoint: String,
    default_namespace: String,
    credential_id: Option<Uuid>,
    credential_name: Option<String>,
    tls_verify: bool,
    ca_cert: Option<String>,
    is_mirror_proxy: bool,
    mirror_for: Vec<String>,
    scope: String,
    project_id: Option<Uuid>,
    project_name: Option<String>,
    description: String,
    last_tested_at: Option<chrono::DateTime<Utc>>,
    last_test_ok: Option<bool>,
    last_test_message: Option<String>,
    last_test_details: Option<serde_json::Value>,
    created_at: chrono::DateTime<Utc>,
    updated_at: chrono::DateTime<Utc>,
}

impl From<RegistryJoinRow> for ArtifactRegistryResponse {
    fn from(r: RegistryJoinRow) -> Self {
        let has_ca_cert = r
            .ca_cert
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        Self {
            id: r.id,
            name: r.name,
            kind: r.kind,
            endpoint: r.endpoint,
            default_namespace: r.default_namespace,
            credential_id: r.credential_id,
            credential_name: r.credential_name,
            tls_verify: r.tls_verify,
            has_ca_cert,
            ca_cert: r.ca_cert,
            is_mirror_proxy: r.is_mirror_proxy,
            mirror_for: r.mirror_for,
            scope: r.scope,
            project_id: r.project_id,
            project_name: r.project_name,
            description: r.description,
            last_tested_at: r.last_tested_at,
            last_test_ok: r.last_test_ok,
            last_test_message: r.last_test_message,
            last_test_details: r.last_test_details,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

fn normalize_scope(raw_scope: Option<&str>, project_id: Option<Uuid>) -> AppResult<(String, Option<Uuid>)> {
    let scope = raw_scope
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("global")
        .to_ascii_lowercase();
    match scope.as_str() {
        "global" => {
            if project_id.is_some() {
                return Err(AppError::Validation("global scope cannot set project_id".into()));
            }
            Ok(("global".to_string(), None))
        }
        "project" => {
            let pid = project_id.ok_or_else(|| {
                AppError::Validation("project scope requires project_id".into())
            })?;
            Ok(("project".to_string(), Some(pid)))
        }
        _ => Err(AppError::Validation("scope must be 'global' or 'project'".into())),
    }
}

fn validate_kind(raw: &str) -> AppResult<String> {
    let k = raw.trim().to_ascii_lowercase();
    if matches!(k.as_str(), "oci" | "helm_http") {
        Ok(k)
    } else {
        Err(AppError::Validation("kind must be 'oci' or 'helm_http'".into()))
    }
}

fn normalize_endpoint(kind: &str, raw: &str) -> AppResult<String> {
    let trimmed = raw.trim().trim_end_matches('/').to_string();
    if trimmed.is_empty() {
        return Err(AppError::Validation("endpoint is required".into()));
    }
    if kind == "helm_http"
        && !(trimmed.to_ascii_lowercase().starts_with("http://")
            || trimmed.to_ascii_lowercase().starts_with("https://"))
    {
        return Ok(format!("https://{trimmed}"));
    }
    Ok(trimmed)
}

async fn validate_registry_credential_id(
    db: &sqlx::PgPool,
    cred_id: Uuid,
    reg_scope: &str,
    reg_project_id: Option<Uuid>,
) -> AppResult<()> {
    let row: Option<(String, String, Option<Uuid>, Vec<String>)> = sqlx::query_as(
        "SELECT c.cred_type, c.scope, c.project_id, ct.capabilities \
         FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await?;

    let Some((cred_type, c_scope, c_pid, capabilities)) = row else {
        return Err(AppError::Validation(format!("credential {cred_id} not found")));
    };
    if !capabilities.iter().any(|c| c == "registry_auth") {
        return Err(AppError::Validation(format!(
            "凭证类型 '{cred_type}' 不具备 registry_auth 能力"
        )));
    }
    let scope_ok = c_scope == "global"
        || (reg_scope == "project" && reg_project_id.is_some() && c_pid == reg_project_id);
    if !scope_ok {
        return Err(AppError::Forbidden(
            "不能为当前制品仓库绑定跨项目私有凭证".into(),
        ));
    }
    Ok(())
}

async fn create_inline_registry_credential(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    state: &AppState,
    registry_name: &str,
    endpoint: &str,
    scope: &str,
    project_id: Option<Uuid>,
    input: &InlineRegistryCredentialInput,
) -> AppResult<Uuid> {
    let username = input.username.trim();
    if username.is_empty() || input.password.is_empty() {
        return Err(AppError::Validation(
            "inline_credential requires non-empty username and password".into(),
        ));
    }
    let cred_name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("reg-{}", registry_name.trim()));
    let secret_keys = vec!["password".to_string()];
    let mut data = serde_json::json!({
        "registry": endpoint.trim(),
        "username": username,
        "password": input.password,
        "auth_mode": "credentials",
    });
    if let Some(key) = state
        .current_config()
        .auth
        .resolved_encryption_key()
        .or_else(sunmao_shared::crypto::load_encryption_key)
    {
        sunmao_shared::crypto::encrypt_fields_by_keys(&mut data, &secret_keys, &key)
            .map_err(|e| AppError::Internal(format!("encrypt credential error: {e}")))?;
    }

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO credentials (name, cred_type, description, data, secret_keys, scope, project_id) \
         VALUES ($1, 'registry', $2, $3, $4, $5, $6) \
         RETURNING id",
    )
    .bind(&cred_name)
    .bind(format!("内联创建于制品仓库 {registry_name}"))
    .bind(&data)
    .bind(&secret_keys)
    .bind(scope)
    .bind(project_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("内联凭证名称 '{cred_name}' 已存在"));
            }
        }
        AppError::from(e)
    })?;
    Ok(id)
}

async fn fetch_one_response(db: &sqlx::PgPool, id: Uuid) -> AppResult<ArtifactRegistryResponse> {
    let sql = format!(
        "SELECT {SELECT_REGISTRY_COLS} FROM artifact_registries ar \
         LEFT JOIN credentials c ON c.id = ar.credential_id \
         LEFT JOIN projects p ON p.id = ar.project_id \
         WHERE ar.id = $1"
    );
    let row: RegistryJoinRow = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("artifact_registry {id} not found")))?;
    Ok(ArtifactRegistryResponse::from(row))
}

/// GET /api/registries
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<ArtifactRegistryQuery>,
) -> AppResult<Json<Vec<ArtifactRegistryResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.read")?;

    let mut qb = sqlx::QueryBuilder::new(format!(
        "SELECT {SELECT_REGISTRY_COLS} FROM artifact_registries ar \
         LEFT JOIN credentials c ON c.id = ar.credential_id \
         LEFT JOIN projects p ON p.id = ar.project_id \
         WHERE 1=1"
    ));
    if let Some(ref k) = query.kind {
        let kt = k.trim().to_ascii_lowercase();
        if !kt.is_empty() {
            qb.push(" AND ar.kind = ");
            qb.push_bind(kt);
        }
    }
    if let Some(ref s) = query.scope {
        let st = s.trim().to_ascii_lowercase();
        if !st.is_empty() {
            qb.push(" AND ar.scope = ");
            qb.push_bind(st);
        }
    }
    if let Some(pid) = query.project_id {
        qb.push(" AND (ar.scope = 'global' OR ar.project_id = ");
        qb.push_bind(pid);
        qb.push(")");
    }
    if let Some(ref q) = query.q {
        let trimmed = q.trim();
        if !trimmed.is_empty() {
            qb.push(" AND (ar.name ILIKE ");
            qb.push_bind(format!("%{trimmed}%"));
            qb.push(" OR ar.endpoint ILIKE ");
            qb.push_bind(format!("%{trimmed}%"));
            qb.push(")");
        }
    }
    qb.push(" ORDER BY ar.created_at DESC");

    let rows: Vec<RegistryJoinRow> = qb.build_query_as().fetch_all(&state.db).await?;
    Ok(Json(rows.into_iter().map(ArtifactRegistryResponse::from).collect()))
}

/// GET /api/registries/{id}
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ArtifactRegistryResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.read")?;
    Ok(Json(fetch_one_response(&state.db, id).await?))
}

/// POST /api/registries
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateArtifactRegistryRequest>,
) -> AppResult<(StatusCode, Json<ArtifactRegistryResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.manage")?;

    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }
    let kind = validate_kind(&req.kind)?;
    let endpoint = normalize_endpoint(&kind, &req.endpoint)?;
    let (scope, project_id) = normalize_scope(Some(&req.scope), req.project_id)?;

    if let Some(pid) = project_id {
        let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?;
        if exists.is_none() {
            return Err(AppError::NotFound(format!("project {pid} not found")));
        }
    }
    if let Some(cid) = req.credential_id {
        validate_registry_credential_id(&state.db, cid, &scope, project_id).await?;
    }

    let ca_cert = req
        .ca_cert
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mirror_for: Vec<String> = req
        .mirror_for
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let mut tx = state.db.begin().await?;
    let cred_id = if let Some(ref inline) = req.inline_credential {
        Some(
            create_inline_registry_credential(
                &mut tx, &state, &name, &endpoint, &scope, project_id, inline,
            )
            .await?,
        )
    } else {
        req.credential_id
    };

    let inserted_id: Uuid = sqlx::query_scalar(
        "INSERT INTO artifact_registries \
         (name, kind, endpoint, default_namespace, credential_id, tls_verify, ca_cert, \
          is_mirror_proxy, mirror_for, scope, project_id, description) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
         RETURNING id",
    )
    .bind(&name)
    .bind(&kind)
    .bind(&endpoint)
    .bind(req.default_namespace.trim())
    .bind(cred_id)
    .bind(req.tls_verify)
    .bind(&ca_cert)
    .bind(req.is_mirror_proxy)
    .bind(&mirror_for)
    .bind(&scope)
    .bind(project_id)
    .bind(req.description.trim())
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("artifact_registry '{name}' already exists"));
            }
        }
        AppError::from(e)
    })?;
    tx.commit().await?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "create_artifact_registry",
        "artifact_registry",
        Some(&inserted_id.to_string()),
        &username,
        "",
        serde_json::json!({ "name": name, "kind": kind, "endpoint": endpoint }),
    )
    .await;

    Ok((StatusCode::CREATED, Json(fetch_one_response(&state.db, inserted_id).await?)))
}

/// PUT /api/registries/{id}
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateArtifactRegistryRequest>,
) -> AppResult<Json<ArtifactRegistryResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.manage")?;

    let existing: ArtifactRegistry = sqlx::query_as("SELECT * FROM artifact_registries WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("artifact_registry {id} not found")))?;

    let next_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.name)
        .to_string();
    let next_kind = match req.kind.as_deref() {
        Some(k) => validate_kind(k)?,
        None => existing.kind.clone(),
    };
    let next_endpoint = match req.endpoint.as_deref() {
        Some(ep) => normalize_endpoint(&next_kind, ep)?,
        None => existing.endpoint.clone(),
    };
    let (next_scope, next_project_id) = match (&req.scope, req.project_id) {
        (Some(s), p) => normalize_scope(Some(s), p.or(existing.project_id))?,
        (None, Some(p)) => normalize_scope(Some(&existing.scope), Some(p))?,
        (None, None) => (existing.scope.clone(), existing.project_id),
    };

    if !req.clear_credential {
        if let Some(cid) = req.credential_id {
            validate_registry_credential_id(&state.db, cid, &next_scope, next_project_id).await?;
        }
    }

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

    let next_mirror_for = req
        .mirror_for
        .map(|items| {
            items
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or(existing.mirror_for);

    let mut tx = state.db.begin().await?;
    let next_cred_id = if req.clear_credential {
        None
    } else if let Some(ref inline) = req.inline_credential {
        Some(
            create_inline_registry_credential(
                &mut tx,
                &state,
                &next_name,
                &next_endpoint,
                &next_scope,
                next_project_id,
                inline,
            )
            .await?,
        )
    } else {
        req.credential_id.or(existing.credential_id)
    };

    sqlx::query(
        "UPDATE artifact_registries SET \
         name = $2, kind = $3, endpoint = $4, default_namespace = COALESCE($5, default_namespace), \
         credential_id = $6, tls_verify = COALESCE($7, tls_verify), ca_cert = $8, \
         is_mirror_proxy = COALESCE($9, is_mirror_proxy), mirror_for = $10, \
         scope = $11, project_id = $12, description = COALESCE($13, description), \
         updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&next_name)
    .bind(&next_kind)
    .bind(&next_endpoint)
    .bind(req.default_namespace.as_deref().map(str::trim))
    .bind(next_cred_id)
    .bind(req.tls_verify)
    .bind(&next_ca_cert)
    .bind(req.is_mirror_proxy)
    .bind(&next_mirror_for)
    .bind(&next_scope)
    .bind(next_project_id)
    .bind(req.description.as_deref().map(str::trim))
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("artifact_registry '{next_name}' already exists"));
            }
        }
        AppError::from(e)
    })?;
    tx.commit().await?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "update_artifact_registry",
        "artifact_registry",
        Some(&id.to_string()),
        &username,
        "",
        serde_json::json!({ "name": next_name, "kind": next_kind }),
    )
    .await;

    Ok(Json(fetch_one_response(&state.db, id).await?))
}

async fn collect_registry_references(
    db: &sqlx::PgPool,
    id: Uuid,
    name: &str,
) -> AppResult<Vec<AssetReferenceItem>> {
    let mut refs = Vec::new();
    let cluster_rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT DISTINCT c.id, c.name \
         FROM container_clusters c \
         LEFT JOIN container_cluster_registries r ON r.cluster_id = c.id \
         WHERE c.default_registry_id = $1 OR r.registry_id = $1 \
         ORDER BY c.name",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    for (cid, cname) in cluster_rows {
        refs.push(AssetReferenceItem {
            kind: "container_cluster".to_string(),
            id: cid,
            name: cname,
            detail: None,
        });
    }

    let pipeline_rows: Vec<(Uuid, String, String, serde_json::Value)> = sqlx::query_as(
        "SELECT pl.id, pl.name, p.name, pl.definition \
         FROM pipelines pl JOIN projects p ON p.id = pl.project_id \
         ORDER BY p.name, pl.name",
    )
    .fetch_all(db)
    .await?;
    for (pl_id, pl_name, proj_name, def_json) in pipeline_rows {
        if let Ok(def) = PipelineDef::from_json(&def_json) {
            if def.referenced_registry_names().iter().any(|r| r == name) {
                refs.push(AssetReferenceItem {
                    kind: "pipeline".to_string(),
                    id: pl_id,
                    name: pl_name,
                    detail: Some(proj_name),
                });
            }
        }
    }

    Ok(refs)
}

/// GET /api/registries/{id}/references
pub async fn references(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<AssetReferencesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.read")?;
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM artifact_registries WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("artifact_registry {id} not found")));
    };
    let refs = collect_registry_references(&state.db, id, &name).await?;
    Ok(Json(AssetReferencesResponse {
        resource_type: "artifact_registry".to_string(),
        resource_id: id,
        resource_name: name,
        references: refs,
    }))
}

/// DELETE /api/registries/{id}
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.manage")?;
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM artifact_registries WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("artifact_registry {id} not found")));
    };

    let refs = collect_registry_references(&state.db, id, &name).await?;
    if !refs.is_empty() {
        let labels: Vec<String> = refs.iter().map(|r| format!("{}:{}", r.kind, r.name)).collect();
        return Err(AppError::Conflict(format!(
            "制品仓库 '{}' 正被引用（{}），无法删除",
            name,
            labels.join("、")
        )));
    }

    sqlx::query("DELETE FROM artifact_registries WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "delete_artifact_registry",
        "artifact_registry",
        Some(&id.to_string()),
        &username,
        "",
        serde_json::json!({ "name": name }),
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

async fn resolve_probe_auth(
    db: &sqlx::PgPool,
    credential_id: Option<Uuid>,
    inline: Option<&InlineRegistryCredentialInput>,
) -> AppResult<(String, String, String)> {
    if let Some(in_cred) = inline {
        return Ok((
            "credentials".to_string(),
            in_cred.username.trim().to_string(),
            in_cred.password.clone(),
        ));
    }
    let Some(cid) = credential_id else {
        return Ok(("anonymous".to_string(), String::new(), String::new()));
    };
    let row: Option<(serde_json::Value, Vec<String>)> = sqlx::query_as(
        "SELECT c.data, ct.capabilities \
         FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cid)
    .fetch_optional(db)
    .await?;
    let Some((mut data, caps)) = row else {
        return Err(AppError::Validation(format!("credential {cid} not found")));
    };
    if !caps.iter().any(|c| c == "registry_auth") {
        return Err(AppError::Validation("selected credential does not have registry_auth capability".into()));
    }
    if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| AppError::Internal(format!("decrypt credential error: {e}")))?;
    }
    let auth_mode = data
        .get("auth_mode")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("credentials")
        .to_string();
    let username = data
        .get("username")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let password = data
        .get("password")
        .or_else(|| data.get("token"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok((auth_mode, username, password))
}

fn build_http_client(tls_verify: bool, ca_cert: Option<&str>) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(10));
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

fn parse_helm_index_yaml(yaml_text: &str) -> Result<Vec<HelmRepoChartSummary>, String> {
    let doc: serde_yaml::Value =
        serde_yaml::from_str(yaml_text).map_err(|e| format!("Helm index.yaml 解析失败: {e}"))?;
    let Some(entries) = doc.get("entries").and_then(|e| e.as_mapping()) else {
        return Err("Helm index.yaml 缺少 entries 字段".to_string());
    };
    let mut out = Vec::new();
    for (k, v) in entries {
        let Some(name) = k.as_str() else {
            continue;
        };
        let Some(arr) = v.as_sequence() else {
            continue;
        };
        let mut versions = Vec::new();
        let mut seen_ver = HashSet::new();
        let mut app_version = None;
        let mut description = None;
        for item in arr {
            if let Some(ver) = item.get("version").and_then(|x| x.as_str()) {
                if seen_ver.insert(ver.to_string()) {
                    versions.push(ver.to_string());
                }
            }
            if app_version.is_none() {
                app_version = item
                    .get("appVersion")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
            }
            if description.is_none() {
                description = item
                    .get("description")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
            }
        }
        let latest_version = versions.first().cloned().unwrap_or_default();
        out.push(HelmRepoChartSummary {
            name: name.to_string(),
            versions,
            latest_version,
            app_version,
            description,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

async fn run_registry_probe(
    kind: &str,
    endpoint: &str,
    auth_mode: &str,
    username: &str,
    password: &str,
    tls_verify: bool,
    ca_cert: Option<&str>,
) -> AppResult<(TestArtifactRegistryResponse, Vec<HelmRepoChartSummary>)> {
    let start = Instant::now();
    if kind == "oci" {
        let r = probe_oci_registry_endpoint(
            endpoint, auth_mode, username, password, tls_verify, ca_cert,
        )
        .await?;
        let latency = start.elapsed().as_millis() as u64;
        return Ok((
            TestArtifactRegistryResponse {
                ok: r.ok,
                message: r.message,
                kind: kind.to_string(),
                endpoint: endpoint.to_string(),
                status_code: r.status_code,
                latency_ms: Some(latency),
                chart_count: None,
            },
            vec![],
        ));
    }

    let client = match build_http_client(tls_verify, ca_cert) {
        Ok(c) => c,
        Err(msg) => {
            return Ok((
                TestArtifactRegistryResponse {
                    ok: false,
                    message: msg,
                    kind: kind.to_string(),
                    endpoint: endpoint.to_string(),
                    status_code: None,
                    latency_ms: Some(start.elapsed().as_millis() as u64),
                    chart_count: None,
                },
                vec![],
            ));
        }
    };

    let index_url = format!("{}/index.yaml", endpoint.trim_end_matches('/'));
    let mut req = client.get(&index_url);
    if auth_mode != "anonymous" && !username.is_empty() {
        req = req.basic_auth(username, Some(password));
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return Ok((
                TestArtifactRegistryResponse {
                    ok: false,
                    message: format!("无法访问 Helm index.yaml ({index_url}): {e}"),
                    kind: kind.to_string(),
                    endpoint: endpoint.to_string(),
                    status_code: None,
                    latency_ms: Some(start.elapsed().as_millis() as u64),
                    chart_count: None,
                },
                vec![],
            ));
        }
    };
    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        return Ok((
            TestArtifactRegistryResponse {
                ok: false,
                message: format!("Helm 仓库返回 HTTP {status}"),
                kind: kind.to_string(),
                endpoint: endpoint.to_string(),
                status_code: Some(status),
                latency_ms: Some(start.elapsed().as_millis() as u64),
                chart_count: None,
            },
            vec![],
        ));
    }
    let body = resp
        .text()
        .await
        .map_err(|e| AppError::Internal(format!("read Helm index.yaml error: {e}")))?;
    match parse_helm_index_yaml(&body) {
        Ok(charts) => {
            let count = charts.len();
            Ok((
                TestArtifactRegistryResponse {
                    ok: true,
                    message: format!("Helm 仓库连通正常（共索引 {count} 个 Chart）"),
                    kind: kind.to_string(),
                    endpoint: endpoint.to_string(),
                    status_code: Some(status),
                    latency_ms: Some(start.elapsed().as_millis() as u64),
                    chart_count: Some(count),
                },
                charts,
            ))
        }
        Err(err) => Ok((
            TestArtifactRegistryResponse {
                ok: false,
                message: err,
                kind: kind.to_string(),
                endpoint: endpoint.to_string(),
                status_code: Some(status),
                latency_ms: Some(start.elapsed().as_millis() as u64),
                chart_count: None,
            },
            vec![],
        )),
    }
}

/// POST /api/registries/test-draft
pub async fn test_draft(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<TestArtifactRegistryRequest>,
) -> AppResult<Json<TestArtifactRegistryResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.manage")?;
    let kind = validate_kind(&req.kind)?;
    let endpoint = normalize_endpoint(&kind, &req.endpoint)?;
    let (auth_mode, username, password) =
        resolve_probe_auth(&state.db, req.credential_id, req.inline_credential.as_ref()).await?;
    let (res, _) = run_registry_probe(
        &kind,
        &endpoint,
        &auth_mode,
        &username,
        &password,
        req.tls_verify,
        req.ca_cert.as_deref(),
    )
    .await?;
    Ok(Json(res))
}

/// POST /api/registries/{id}/test
pub async fn test_existing(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<TestArtifactRegistryResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.manage")?;
    let reg: ArtifactRegistry = sqlx::query_as("SELECT * FROM artifact_registries WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("artifact_registry {id} not found")))?;

    let (auth_mode, username, password) =
        resolve_probe_auth(&state.db, reg.credential_id, None).await?;
    let (res, _) = run_registry_probe(
        &reg.kind,
        &reg.endpoint,
        &auth_mode,
        &username,
        &password,
        reg.tls_verify,
        reg.ca_cert.as_deref(),
    )
    .await?;

    let details = serde_json::to_value(&res).ok();
    sqlx::query(
        "UPDATE artifact_registries \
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

/// GET /api/registries/{id}/charts
pub async fn list_charts(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Vec<HelmRepoChartSummary>>> {
    require_global(auth.as_ref().map(|e| &e.0), "registry.read")?;
    let reg: ArtifactRegistry = sqlx::query_as("SELECT * FROM artifact_registries WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("artifact_registry {id} not found")))?;

    if reg.kind != "helm_http" {
        return Ok(Json(Vec::new()));
    }
    let (auth_mode, username, password) =
        resolve_probe_auth(&state.db, reg.credential_id, None).await?;
    let (res, charts) = run_registry_probe(
        &reg.kind,
        &reg.endpoint,
        &auth_mode,
        &username,
        &password,
        reg.tls_verify,
        reg.ca_cert.as_deref(),
    )
    .await?;
    if !res.ok {
        return Err(AppError::Validation(res.message));
    }
    Ok(Json(charts))
}

#[allow(dead_code)]
fn _unused_btreemap_marker() -> BTreeMap<String, String> {
    BTreeMap::new()
}
