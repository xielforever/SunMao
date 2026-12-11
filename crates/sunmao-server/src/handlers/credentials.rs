//! 凭证管理 API
//!
//! 基于 `credential_types` 元模型与显式 `secret_keys` 实现凭证的创建、编辑/轮换、
//! 引用查询、作用域调整、统一连通性测试与一键生成 SSH 密钥对。

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::{log_audit, log_audit_full};
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{
    effective_project_perms, has_global_perm, require_global, visible_project_ids,
};
use sunmao_shared::credential_types::{validate_and_prepare_credential_data, CredentialType};
use sunmao_shared::dto::{
    CreateCredentialRequest, CredentialPipelineRefItem, CredentialQuery, CredentialRefItem,
    CredentialReferencesResponse, CredentialResponse, GenerateSshKeyRequest,
    GenerateSshKeyResponse, ListResponse, TestCredentialRequest, TestCredentialResponse,
    TestDraftCredentialRequest, UpdateCredentialRequest, UpdateCredentialScopeRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::Credential;
use sunmao_shared::pipeline::PipelineDef;

const CREDENTIAL_SELECT_COLS: &str = "c.id, c.name, c.cred_type, c.description, c.data, c.secret_keys, \
     c.metadata, c.scope, c.project_id, c.expires_at, c.last_used_at, c.created_at, c.updated_at";

const CREDENTIAL_TYPE_SELECT_COLS: &str = "ct.type_key, ct.label, ct.category, ct.tone, ct.description, ct.capabilities, \
     ct.schema_version, ct.fields, ct.injection_defaults, ct.test_driver, ct.is_builtin, ct.created_at, ct.updated_at";

fn normalize_scope(scope: Option<&str>, project_id: Option<Uuid>) -> AppResult<(String, Option<Uuid>)> {
    let s = scope
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("global")
        .to_ascii_lowercase();
    match s.as_str() {
        "global" => {
            if project_id.is_some() {
                return Err(AppError::Validation(
                    "global credential cannot specify project_id".into(),
                ));
            }
            Ok(("global".to_string(), None))
        }
        "project" => {
            let pid = project_id.ok_or_else(|| {
                AppError::Validation("project-scoped credential requires project_id".into())
            })?;
            Ok(("project".to_string(), Some(pid)))
        }
        _ => Err(AppError::Validation("scope must be 'global' or 'project'".into())),
    }
}

async fn require_project_credential_manage(
    db: &sqlx::PgPool,
    auth: Option<&AuthUser>,
    project_id: Uuid,
) -> AppResult<()> {
    let Some(user) = auth else {
        return Ok(());
    };
    if has_global_perm(user, "credential.manage") {
        let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_optional(db)
            .await?;
        if exists.is_none() {
            return Err(AppError::NotFound(format!("project {project_id} not found")));
        }
        return Ok(());
    }
    let perms = effective_project_perms(db, Some(user), project_id).await?;
    if perms.iter().any(|p| p == "project.configure" || p == "pipeline.manage") {
        Ok(())
    } else {
        Err(AppError::Forbidden(format!(
            "missing permission to manage credentials for project {project_id}"
        )))
    }
}

async fn require_credential_read_access(
    db: &sqlx::PgPool,
    auth: Option<&AuthUser>,
    scope: &str,
    project_id: Option<Uuid>,
) -> AppResult<()> {
    let Some(user) = auth else {
        return Ok(());
    };
    if scope == "global" {
        return require_global(Some(user), "credential.read");
    }
    if let Some(pid) = project_id {
        if !has_global_perm(user, "credential.read") {
            if let Some(allowed) = visible_project_ids(db, Some(user)).await? {
                if !allowed.contains(&pid) {
                    return Err(AppError::Forbidden("no access to this project credential".into()));
                }
            }
        }
    }
    Ok(())
}

async fn load_credential_type(db: &sqlx::PgPool, type_key: &str) -> AppResult<CredentialType> {
    let sql = format!("SELECT {CREDENTIAL_TYPE_SELECT_COLS} FROM credential_types ct WHERE ct.type_key = $1");
    sqlx::query_as::<_, CredentialType>(&sql)
        .bind(type_key.trim())
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::Validation(format!("未知凭证类型 '{}'", type_key)))
}

async fn load_credential_type_map(
    db: &sqlx::PgPool,
    type_keys: &[String],
) -> AppResult<HashMap<String, CredentialType>> {
    let mut map = HashMap::new();
    if type_keys.is_empty() {
        return Ok(map);
    }
    let sql = format!("SELECT {CREDENTIAL_TYPE_SELECT_COLS} FROM credential_types ct WHERE ct.type_key = ANY($1)");
    let rows = sqlx::query_as::<_, CredentialType>(&sql)
        .bind(type_keys)
        .fetch_all(db)
        .await?;
    for ct in rows {
        map.insert(ct.type_key.clone(), ct);
    }
    Ok(map)
}

async fn enrich_git_token_data(
    api_base: &str,
    data: &mut serde_json::Value,
    enc_key: Option<[u8; 32]>,
) {
    let provider = data
        .get("provider")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("gitlab")
        .to_ascii_lowercase();
    data["provider"] = serde_json::Value::String(provider.clone());

    if provider == "gitlab" {
        let normalized = crate::handlers::git_host::normalize_gitlab_base_url(
            data.get("base_url").and_then(|v| v.as_str()),
        );
        data["base_url"] = serde_json::Value::String(normalized);
    }

    let username_empty = data
        .get("username")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .is_none();
    if username_empty {
        let default_user = match provider.as_str() {
            "github" => Some("x-access-token"),
            "gitee" | "gitlab" => Some("oauth2"),
            _ => None,
        };
        if let Some(u) = default_user {
            data["username"] = serde_json::Value::String(u.to_string());
        }
    }

    let raw_token = data
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let plain_token = match raw_token {
        Some(t) if t.starts_with("enc:") => {
            if let Some(key) = enc_key {
                t.strip_prefix("enc:")
                    .and_then(|cipher| sunmao_shared::crypto::decrypt(cipher, &key).ok())
            } else {
                None
            }
        }
        other => other,
    };

    if let Some(token) = plain_token.filter(|t| !t.trim().is_empty()) {
        let base_url = data
            .get("base_url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty());
        if let Some(url) =
            crate::handlers::git_host::lookup_account_url(api_base, &provider, &token, base_url).await
        {
            data["account_url"] = serde_json::Value::String(url);
        }
    }
}

/// GET /api/credentials
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<CredentialQuery>,
) -> AppResult<Json<ListResponse<CredentialResponse>>> {
    let user_ref = auth.as_ref().map(|e| &e.0);
    let (allow_global, visible_projects): (bool, Option<Vec<Uuid>>) = match user_ref {
        None => (true, None),
        Some(u) if u.is_admin => (true, None),
        Some(u) => {
            let can_global = has_global_perm(u, "credential.read");
            let visible = visible_project_ids(&state.db, Some(u))
                .await?
                .unwrap_or_default();
            if !can_global && visible.is_empty() {
                return Err(AppError::Forbidden("missing permission 'credential.read'".into()));
            }
            (can_global, Some(visible))
        }
    };

    if let Some(ref s) = query.scope {
        if !matches!(s.trim(), "global" | "project") {
            return Err(AppError::Validation("scope filter must be 'global' or 'project'".into()));
        }
    }

    let push_filters = |qb: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>| {
        qb.push(" WHERE 1=1");
        if let Some(ref visible) = visible_projects {
            if allow_global {
                qb.push(" AND (c.scope = 'global' OR (c.scope = 'project' AND c.project_id = ANY(");
                qb.push_bind(visible.clone());
                qb.push(")))");
            } else {
                qb.push(" AND c.scope = 'project' AND c.project_id = ANY(");
                qb.push_bind(visible.clone());
                qb.push(")");
            }
        }
        if let Some(ref s) = query.scope {
            qb.push(" AND c.scope = ");
            qb.push_bind(s.trim().to_string());
        }
        if let Some(pid) = query.project_id {
            qb.push(" AND c.project_id = ");
            qb.push_bind(pid);
        }
        if let Some(ref cat) = query.category {
            let trimmed = cat.trim().to_ascii_lowercase();
            if !trimmed.is_empty() {
                qb.push(" AND ct.category = ");
                qb.push_bind(trimmed);
            }
        }
        if let Some(ref cap) = query.capability {
            let trimmed = cap.trim().to_string();
            if !trimmed.is_empty() {
                qb.push(" AND ");
                qb.push_bind(trimmed);
                qb.push(" = ANY(ct.capabilities)");
            }
        }
        if let Some(ref ct_filter) = query.cred_type {
            let trimmed = ct_filter.trim().to_string();
            if !trimmed.is_empty() {
                qb.push(" AND c.cred_type = ");
                qb.push_bind(trimmed);
            }
        }
        if let Some(ref q) = query.q {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                let pattern = format!("%{trimmed}%");
                qb.push(" AND (c.name ILIKE ");
                qb.push_bind(pattern.clone());
                qb.push(" OR c.description ILIKE ");
                qb.push_bind(pattern);
                qb.push(")");
            }
        }
    };

    let mut count_qb = sqlx::QueryBuilder::new(
        "SELECT COUNT(*) FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type",
    );
    push_filters(&mut count_qb);
    let (total,): (i64,) = count_qb.build_query_as().fetch_one(&state.db).await?;

    let mut qb = sqlx::QueryBuilder::new(format!(
        "SELECT {CREDENTIAL_SELECT_COLS}, p.name AS project_name \
         FROM credentials c \
         JOIN credential_types ct ON ct.type_key = c.cred_type \
         LEFT JOIN projects p ON p.id = c.project_id"
    ));
    push_filters(&mut qb);
    qb.push(" ORDER BY c.updated_at DESC, c.created_at DESC LIMIT ");
    qb.push_bind(query.limit());
    qb.push(" OFFSET ");
    qb.push_bind(query.offset());

    let raw_rows = qb
        .build_query_as::<(
            Uuid,
            String,
            String,
            String,
            serde_json::Value,
            Vec<String>,
            serde_json::Value,
            String,
            Option<Uuid>,
            Option<DateTime<Utc>>,
            Option<DateTime<Utc>>,
            DateTime<Utc>,
            DateTime<Utc>,
            Option<String>,
        )>()
        .fetch_all(&state.db)
        .await?;

    let mut type_keys: HashSet<String> = HashSet::new();
    let mut project_names = Vec::with_capacity(raw_rows.len());
    let mut rows = Vec::with_capacity(raw_rows.len());
    for (
        id,
        name,
        cred_type,
        description,
        data,
        secret_keys,
        metadata,
        scope,
        project_id,
        expires_at,
        last_used_at,
        created_at,
        updated_at,
        project_name,
    ) in raw_rows
    {
        type_keys.insert(cred_type.clone());
        project_names.push(project_name);
        rows.push(Credential {
            id,
            name,
            cred_type,
            description,
            data,
            secret_keys,
            metadata,
            scope,
            project_id,
            expires_at,
            last_used_at,
            created_at,
            updated_at,
        });
    }

    let type_key_vec: Vec<String> = type_keys.into_iter().collect();
    let type_map = load_credential_type_map(&state.db, &type_key_vec).await?;

    let items = rows
        .into_iter()
        .zip(project_names)
        .map(|(c, pname)| {
            let ct = type_map.get(&c.cred_type);
            CredentialResponse::from_credential_and_type(c, ct, pname)
        })
        .collect();

    Ok(Json(ListResponse {
        items,
        total,
        page: query.page,
        page_size: query.limit(),
    }))
}

/// POST /api/credentials
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateCredentialRequest>,
) -> AppResult<(StatusCode, Json<CredentialResponse>)> {
    let (scope, project_id) = normalize_scope(req.scope.as_deref(), req.project_id)?;
    if scope == "global" {
        require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
    } else if let Some(pid) = project_id {
        require_project_credential_manage(&state.db, auth.as_ref().map(|e| &e.0), pid).await?;
    }

    let name = req.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }
    let cred_type = req.cred_type.trim();
    if cred_type.is_empty() {
        return Err(AppError::Validation("cred_type is required".into()));
    }

    let ctype = load_credential_type(&state.db, cred_type).await?;
    let (mut data, secret_keys) = validate_and_prepare_credential_data(
        &ctype,
        &req.data,
        req.secret_keys.as_deref(),
        None,
        None,
    )?;

    let cfg = state.current_config();
    let enc_key = cfg.auth.resolved_encryption_key();
    if ctype.type_key == "git_token" {
        enrich_git_token_data(&cfg.gitee.api_base, &mut data, enc_key).await;
    }

    if let Some(key) = enc_key {
        sunmao_shared::crypto::encrypt_fields_by_keys(&mut data, &secret_keys, &key)
            .map_err(|e| AppError::Internal(format!("encryption error: {}", e)))?;
    }

    let description = req.description.as_deref().unwrap_or("").trim().to_string();
    let sql = format!(
        "INSERT INTO credentials (name, cred_type, description, data, secret_keys, scope, project_id, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         RETURNING id, name, cred_type, description, data, secret_keys, metadata, scope, project_id, expires_at, last_used_at, created_at, updated_at"
    );
    let credential = sqlx::query_as::<_, Credential>(&sql)
        .bind(name)
        .bind(&ctype.type_key)
        .bind(&description)
        .bind(&data)
        .bind(&secret_keys)
        .bind(&scope)
        .bind(project_id)
        .bind(req.expires_at)
        .fetch_one(&state.db)
        .await
        .map_err(|e| {
            if let Some(db_err) = e.as_database_error() {
                if db_err.code().as_deref() == Some("23505") {
                    return AppError::Conflict(format!(
                        "credential name '{}' already exists in this scope",
                        name
                    ));
                }
            }
            AppError::from(e)
        })?;

    let project_name: Option<String> = if let Some(pid) = credential.project_id {
        sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?
    } else {
        None
    };

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "create_credential",
        "credential",
        Some(&credential.id.to_string()),
        &username,
        "",
        serde_json::json!({
            "name": credential.name,
            "cred_type": credential.cred_type,
            "scope": credential.scope,
            "project_id": credential.project_id
        }),
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(CredentialResponse::from_credential_and_type(
            credential,
            Some(&ctype),
            project_name,
        )),
    ))
}

/// PUT /api/credentials/{id} （编辑/密钥轮换：敏感字段留空保留原密文）
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateCredentialRequest>,
) -> AppResult<Json<CredentialResponse>> {
    let existing: Option<Credential> = sqlx::query_as(
        "SELECT id, name, cred_type, description, data, secret_keys, metadata, scope, project_id, expires_at, last_used_at, created_at, updated_at \
         FROM credentials WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;

    let Some(existing) = existing else {
        return Err(AppError::NotFound(format!("credential {id} not found")));
    };

    // 原所属权校验
    if existing.scope == "global" {
        require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
    } else if let Some(pid) = existing.project_id {
        require_project_credential_manage(&state.db, auth.as_ref().map(|e| &e.0), pid).await?;
    }

    // 若调整了 scope，需要全局权限并检查执行环境引用
    let (new_scope, new_project_id) = if req.scope.is_some() || req.project_id.is_some() {
        require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
        let target_scope = req.scope.as_deref().unwrap_or(&existing.scope);
        let target_pid = if target_scope.eq_ignore_ascii_case("global") {
            None
        } else {
            req.project_id.or(existing.project_id)
        };
        let (ns, npid) = normalize_scope(Some(target_scope), target_pid)?;
        if existing.scope == "global" && ns == "project" {
            let refs = find_blocking_credential_references(&state.db, id, npid).await?;
            if !refs.is_empty() {
                return Err(AppError::Conflict(format!(
                    "该凭证正被资产（{}）引用，无法降级为项目私有",
                    refs.join("、")
                )));
            }
        }
        (ns, npid)
    } else {
        (existing.scope.clone(), existing.project_id)
    };

    let ctype = load_credential_type(&state.db, &existing.cred_type).await?;
    let cfg = state.current_config();
    let enc_key = cfg.auth.resolved_encryption_key();

    let (mut new_data, new_secret_keys, rotated_keys) = if let Some(ref raw_data) = req.data {
        let (mut prepared, sec_keys) = validate_and_prepare_credential_data(
            &ctype,
            raw_data,
            req.secret_keys.as_deref(),
            Some(&existing.data),
            Some(&existing.secret_keys),
        )?;
        let rotated: Vec<String> = sec_keys
            .iter()
            .filter(|k| {
                raw_data
                    .get(*k)
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.trim().is_empty())
            })
            .cloned()
            .collect();
        if ctype.type_key == "git_token" {
            enrich_git_token_data(&cfg.gitee.api_base, &mut prepared, enc_key).await;
        }
        if let Some(key) = enc_key {
            sunmao_shared::crypto::encrypt_fields_by_keys(&mut prepared, &sec_keys, &key)
                .map_err(|e| AppError::Internal(format!("encryption error: {}", e)))?;
        }
        (prepared, sec_keys, rotated)
    } else {
        (existing.data.clone(), existing.secret_keys.clone(), Vec::new())
    };

    // 若仅更新 secret_keys 未重传 data，则同步更新 secret_keys 清单并加密新标密字段
    let new_secret_keys = if req.data.is_none() {
        if let Some(ref req_secs) = req.secret_keys {
            let mut filtered: Vec<String> = if let Some(obj) = new_data.as_object() {
                req_secs
                    .iter()
                    .map(|k| k.trim().to_string())
                    .filter(|k| !k.is_empty() && obj.contains_key(k))
                    .collect()
            } else {
                Vec::new()
            };
            filtered.sort();
            filtered.dedup();
            if let Some(key) = enc_key {
                sunmao_shared::crypto::encrypt_fields_by_keys(&mut new_data, &filtered, &key)
                    .map_err(|e| AppError::Internal(format!("encryption error: {}", e)))?;
            }
            filtered
        } else {
            new_secret_keys
        }
    } else {
        new_secret_keys
    };

    let new_description = req
        .description
        .map(|d| d.trim().to_string())
        .unwrap_or(existing.description);
    let new_expires_at = if req.clear_expires_at {
        None
    } else {
        req.expires_at.or(existing.expires_at)
    };

    let updated = sqlx::query_as::<_, Credential>(
        "UPDATE credentials \
         SET description = $2, data = $3, secret_keys = $4, scope = $5, project_id = $6, \
             expires_at = $7, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, name, cred_type, description, data, secret_keys, metadata, scope, project_id, expires_at, last_used_at, created_at, updated_at",
    )
    .bind(id)
    .bind(&new_description)
    .bind(&new_data)
    .bind(&new_secret_keys)
    .bind(&new_scope)
    .bind(new_project_id)
    .bind(new_expires_at)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict("target scope already has a credential with the same name".into());
            }
        }
        AppError::from(e)
    })?;

    let project_name: Option<String> = if let Some(pid) = updated.project_id {
        sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?
    } else {
        None
    };

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "update_credential",
        "credential",
        Some(&updated.id.to_string()),
        &username,
        "",
        serde_json::json!({
            "name": updated.name,
            "scope": updated.scope,
            "rotated_keys": rotated_keys
        }),
    )
    .await;

    Ok(Json(CredentialResponse::from_credential_and_type(
        updated,
        Some(&ctype),
        project_name,
    )))
}

/// PUT /api/credentials/:id/scope
pub async fn update_scope(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateCredentialScopeRequest>,
) -> AppResult<Json<CredentialResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
    let (scope, project_id) = normalize_scope(Some(&req.scope), req.project_id)?;

    if scope == "project" {
        let blocking = find_blocking_credential_references(&state.db, id, project_id).await?;
        if !blocking.is_empty() {
            return Err(AppError::Conflict(format!(
                "该凭证正被资产（{}）引用，无法降级为项目私有",
                blocking.join("、")
            )));
        }
    }

    if let Some(pid) = project_id {
        let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?;
        if exists.is_none() {
            return Err(AppError::NotFound(format!("project {pid} not found")));
        }
    }

    let credential = sqlx::query_as::<_, Credential>(
        r#"UPDATE credentials
           SET scope = $2, project_id = $3, updated_at = now()
           WHERE id = $1
           RETURNING id, name, cred_type, description, data, secret_keys, metadata, scope, project_id, expires_at, last_used_at, created_at, updated_at"#,
    )
    .bind(id)
    .bind(&scope)
    .bind(project_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict("target scope already has a credential with the same name".into());
            }
        }
        AppError::from(e)
    })?
    .ok_or_else(|| AppError::NotFound(format!("credential {} not found", id)))?;

    let ctype = load_credential_type(&state.db, &credential.cred_type).await.ok();
    let project_name: Option<String> = if let Some(pid) = credential.project_id {
        sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?
    } else {
        None
    };

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "update_credential_scope",
        "credential",
        Some(&credential.id.to_string()),
        &username,
        "",
        serde_json::json!({ "scope": credential.scope, "project_id": credential.project_id }),
    )
    .await;

    Ok(Json(CredentialResponse::from_credential_and_type(
        credential,
        ctype.as_ref(),
        project_name,
    )))
}

/// GET /api/credentials/{id}/references
pub async fn references(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<CredentialReferencesResponse>> {
    let row: Option<(String, String, Option<Uuid>)> =
        sqlx::query_as("SELECT name, scope, project_id FROM credentials WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;

    let Some((cred_name, scope, project_id)) = row else {
        return Err(AppError::NotFound(format!("credential {id} not found")));
    };
    require_credential_read_access(&state.db, auth.as_ref().map(|e| &e.0), &scope, project_id).await?;

    let proj_rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM projects WHERE credential_id = $1 ORDER BY name")
            .bind(id)
            .fetch_all(&state.db)
            .await?;
    let projects: Vec<CredentialRefItem> = proj_rows
        .into_iter()
        .map(|(pid, pname)| CredentialRefItem { id: pid, name: pname })
        .collect();

    let cluster_rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT DISTINCT c.id, c.name \
         FROM container_clusters c \
         LEFT JOIN container_cluster_registries r ON r.cluster_id = c.id \
         LEFT JOIN artifact_registries ar ON ar.id = r.registry_id \
         WHERE c.credential_id = $1 OR ar.credential_id = $1 \
         ORDER BY c.name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let container_clusters: Vec<CredentialRefItem> = cluster_rows
        .into_iter()
        .map(|(cid, cname)| CredentialRefItem { id: cid, name: cname })
        .collect();

    let reg_rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, name FROM artifact_registries WHERE credential_id = $1 ORDER BY name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let artifact_registries: Vec<CredentialRefItem> = reg_rows
        .into_iter()
        .map(|(rid, rname)| CredentialRefItem { id: rid, name: rname })
        .collect();

    let gp_rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, name FROM git_providers WHERE credential_id = $1 ORDER BY name",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let git_providers: Vec<CredentialRefItem> = gp_rows
        .into_iter()
        .map(|(gid, gname)| CredentialRefItem { id: gid, name: gname })
        .collect();

    let host_rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM ssh_hosts WHERE credential_id = $1 ORDER BY name")
            .bind(id)
            .fetch_all(&state.db)
            .await?;
    let ssh_hosts: Vec<CredentialRefItem> = host_rows
        .into_iter()
        .map(|(hid, hname)| CredentialRefItem { id: hid, name: hname })
        .collect();

    let pipeline_rows: Vec<(Uuid, String, Uuid, String, serde_json::Value)> = if let Some(pid) = project_id {
        sqlx::query_as(
            "SELECT pl.id, pl.name, p.id, p.name, pl.definition \
             FROM pipelines pl JOIN projects p ON p.id = pl.project_id \
             WHERE pl.project_id = $1 ORDER BY pl.name",
        )
        .bind(pid)
        .fetch_all(&state.db)
        .await?
    } else {
        sqlx::query_as(
            "SELECT pl.id, pl.name, p.id, p.name, pl.definition \
             FROM pipelines pl JOIN projects p ON p.id = pl.project_id \
             ORDER BY p.name, pl.name",
        )
        .fetch_all(&state.db)
        .await?
    };

    let mut pipelines = Vec::new();
    for (pl_id, pl_name, pid, pname, def_json) in pipeline_rows {
        if let Ok(def) = PipelineDef::from_json(&def_json) {
            if def.referenced_credential_names().iter().any(|n| n == &cred_name) {
                pipelines.push(CredentialPipelineRefItem {
                    id: pl_id,
                    name: pl_name,
                    project_id: pid,
                    project_name: pname,
                });
            }
        }
    }

    Ok(Json(CredentialReferencesResponse {
        credential_id: id,
        credential_name: cred_name,
        projects,
        container_clusters,
        artifact_registries,
        git_providers,
        ssh_hosts,
        pipelines,
    }))
}

/// POST /api/credentials/{id}/test （统一连通性测试，按类型 test_driver 自动分发）
pub async fn test_existing(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    body: Option<Json<TestCredentialRequest>>,
) -> AppResult<Json<TestCredentialResponse>> {
    let row: Option<(String, String, serde_json::Value, String, Option<Uuid>, Option<String>)> =
        sqlx::query_as(
            "SELECT c.name, c.cred_type, c.data, c.scope, c.project_id, ct.test_driver \
             FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type \
             WHERE c.id = $1",
        )
        .bind(id)
        .fetch_optional(&state.db)
        .await?;

    let Some((cred_name, _cred_type, mut data, scope, project_id, test_driver)) = row else {
        return Err(AppError::NotFound(format!("credential {id} not found")));
    };
    require_credential_read_access(&state.db, auth.as_ref().map(|e| &e.0), &scope, project_id).await?;

    if let Some(key) = state
        .current_config()
        .auth
        .resolved_encryption_key()
        .or_else(sunmao_shared::crypto::load_encryption_key)
    {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| AppError::Internal(format!("Failed to decrypt credential: {e}")))?;
    }

    let req = body.map(|b| b.0).unwrap_or_default();
    let res = match test_driver.as_deref() {
        Some("git_host") => {
            crate::handlers::git_host::test_git_token_data(
                &state,
                Some(id),
                &data,
                req.repo_url.as_deref(),
            )
            .await?
        }
        Some("registry") => {
            let started = std::time::Instant::now();
            let r = crate::handlers::registry_probe::probe_registry_data(&cred_name, &data).await?;
            TestCredentialResponse {
                ok: r.ok,
                message: r.message,
                driver: "registry".into(),
                details: None,
                login: None,
                name: None,
                account_url: None,
                registry: r.registry,
                status_code: r.status_code,
                latency_ms: Some(started.elapsed().as_millis() as u64),
            }
        }
        _ => {
            return Err(AppError::Validation(format!(
                "凭证 '{}' 所属类型不支持在线连通性测试",
                cred_name
            )));
        }
    };

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "test_credential",
        "credential",
        Some(&id.to_string()),
        &username,
        "",
        serde_json::json!({ "ok": res.ok, "driver": res.driver, "status_code": res.status_code }),
    )
    .await;

    Ok(Json(res))
}

/// POST /api/credentials/test-draft （未保存表单草稿连通性测试）
pub async fn test_draft(
    State(state): State<AppState>,
    Json(req): Json<TestDraftCredentialRequest>,
) -> AppResult<Json<TestCredentialResponse>> {
    let ctype = load_credential_type(&state.db, &req.cred_type).await?;
    let res = match ctype.test_driver.as_deref() {
        Some("git_host") => {
            crate::handlers::git_host::test_git_token_data(
                &state,
                None,
                &req.data,
                req.repo_url.as_deref(),
            )
            .await?
        }
        Some("registry") => {
            let started = std::time::Instant::now();
            let r = crate::handlers::registry_probe::probe_registry_data("draft", &req.data).await?;
            TestCredentialResponse {
                ok: r.ok,
                message: r.message,
                driver: "registry".into(),
                details: None,
                login: None,
                name: None,
                account_url: None,
                registry: r.registry,
                status_code: r.status_code,
                latency_ms: Some(started.elapsed().as_millis() as u64),
            }
        }
        _ => {
            return Err(AppError::Validation(format!(
                "凭证类型 '{}' 不支持在线连通性测试",
                ctype.type_key
            )));
        }
    };
    Ok(Json(res))
}

async fn find_blocking_credential_references(
    db: &sqlx::PgPool,
    cred_id: Uuid,
    target_project_id: Option<Uuid>,
) -> AppResult<Vec<String>> {
    let mut labels = Vec::new();

    let project_rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM projects WHERE credential_id = $1 ORDER BY name")
            .bind(cred_id)
            .fetch_all(db)
            .await?;
    for (pid, name) in project_rows {
        if target_project_id.is_none_or(|tp| tp != pid) {
            labels.push(format!("项目:{name}"));
        }
    }

    let cluster_rows: Vec<(String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT name, scope, project_id FROM container_clusters WHERE credential_id = $1 ORDER BY name",
    )
    .bind(cred_id)
    .fetch_all(db)
    .await?;
    for (name, scope, pid) in cluster_rows {
        let same_project = scope == "project" && target_project_id.is_some() && pid == target_project_id;
        if target_project_id.is_none() || !same_project {
            labels.push(format!("容器集群:{name}"));
        }
    }

    let reg_rows: Vec<(String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT name, scope, project_id FROM artifact_registries WHERE credential_id = $1 ORDER BY name",
    )
    .bind(cred_id)
    .fetch_all(db)
    .await?;
    for (name, scope, pid) in reg_rows {
        let same_project = scope == "project" && target_project_id.is_some() && pid == target_project_id;
        if target_project_id.is_none() || !same_project {
            labels.push(format!("制品仓库:{name}"));
        }
    }

    let gp_rows: Vec<(String,)> = sqlx::query_as(
        "SELECT name FROM git_providers WHERE credential_id = $1 ORDER BY name",
    )
    .bind(cred_id)
    .fetch_all(db)
    .await?;
    for (name,) in gp_rows {
        labels.push(format!("代码托管源:{name}"));
    }

    let host_rows: Vec<(String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT name, scope, project_id FROM ssh_hosts WHERE credential_id = $1 ORDER BY name",
    )
    .bind(cred_id)
    .fetch_all(db)
    .await?;
    for (name, scope, pid) in host_rows {
        let same_project = scope == "project" && target_project_id.is_some() && pid == target_project_id;
        if target_project_id.is_none() || !same_project {
            labels.push(format!("主机:{name}"));
        }
    }

    Ok(labels)
}

/// DELETE /api/credentials/:id
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    let existing: Option<(String, Option<Uuid>)> =
        sqlx::query_as("SELECT scope, project_id FROM credentials WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;

    let Some((scope, project_id)) = existing else {
        return Err(AppError::NotFound(format!("credential {} not found", id)));
    };

    if scope == "global" {
        require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
    } else if let Some(pid) = project_id {
        require_project_credential_manage(&state.db, auth.as_ref().map(|e| &e.0), pid).await?;
    }

    let refs = find_blocking_credential_references(&state.db, id, None).await?;
    if !refs.is_empty() {
        return Err(AppError::Conflict(format!(
            "该凭证正被资产（{}）引用，无法删除",
            refs.join("、")
        )));
    }

    let result = sqlx::query("DELETE FROM credentials WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await
        .map_err(|e| {
            if let Some(db_err) = e.as_database_error() {
                if db_err.code().as_deref() == Some("23503") {
                    return AppError::Conflict(
                        "该凭证正在被执行环境或其他资源引用，无法删除".into(),
                    );
                }
            }
            AppError::from(e)
        })?;

    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("credential {} not found", id)));
    }

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_credential", "credential", Some(&id.to_string()), &username).await;

    Ok(StatusCode::NO_CONTENT)
}

fn sanitize_ssh_comment(raw: &str, fallback_name: &str) -> String {
    let base = {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            format!("sunmao-{}", fallback_name.trim())
        } else {
            trimmed.to_string()
        }
    };
    let sanitized: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '@' | '/' | '-') {
                c
            } else {
                '-'
            }
        })
        .take(96)
        .collect();
    let trimmed = sanitized.trim_matches('-');
    if trimmed.is_empty() {
        "sunmao".to_string()
    } else {
        trimmed.to_string()
    }
}

fn build_ssh_install_command(public_key: &str) -> String {
    let normalized = public_key.lines().next().unwrap_or(public_key).trim();
    let escaped = normalized.replace('\'', "'\\''");
    format!(
        "mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && (grep -qxF '{escaped}' ~/.ssh/authorized_keys || echo '{escaped}' >> ~/.ssh/authorized_keys)"
    )
}

struct TempDirGuard(std::path::PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn set_private_dir_mode(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_private_dir_mode(_path: &std::path::Path) {}

async fn generate_ed25519_keypair(comment: &str) -> AppResult<(String, String)> {
    let temp_dir = std::env::temp_dir().join(format!("sunmao-ssh-keygen-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_dir)
        .map_err(|e| AppError::Internal(format!("创建临时密钥目录失败：{e}")))?;
    set_private_dir_mode(&temp_dir);
    let _guard = TempDirGuard(temp_dir.clone());

    let key_path = temp_dir.join("id_ed25519");
    let pub_path = temp_dir.join("id_ed25519.pub");
    let key_path_str = key_path
        .to_str()
        .ok_or_else(|| AppError::Internal("临时密钥路径包含非 UTF-8 字符".into()))?;

    let mut cmd = tokio::process::Command::new("ssh-keygen");
    cmd.args(["-t", "ed25519", "-N", "", "-C", comment, "-f", key_path_str])
        .stdin(std::process::Stdio::null());

    let output = tokio::time::timeout(std::time::Duration::from_secs(10), cmd.output())
        .await
        .map_err(|_| AppError::Internal("ssh-keygen 执行超时".into()))?
        .map_err(|e| AppError::Internal(format!("无法启动 ssh-keygen（请确认服务端已安装 openssh-client）：{e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::Internal(format!(
            "ssh-keygen 生成密钥失败（exit {:?}）：{}",
            output.status.code(),
            stderr.trim()
        )));
    }

    let private_key = std::fs::read_to_string(&key_path)
        .map_err(|e| AppError::Internal(format!("读取生成私钥失败：{e}")))?;
    let public_key = std::fs::read_to_string(&pub_path)
        .map_err(|e| AppError::Internal(format!("读取生成公钥失败：{e}")))?
        .trim()
        .to_string();

    if !private_key.contains("BEGIN OPENSSH PRIVATE KEY") || !public_key.starts_with("ssh-ed25519 ") {
        return Err(AppError::Internal("生成的 SSH 密钥格式异常".into()));
    }

    Ok((private_key, public_key))
}

/// POST /api/credentials/generate-ssh-key
pub async fn generate_ssh_key(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<GenerateSshKeyRequest>,
) -> AppResult<(StatusCode, Json<GenerateSshKeyResponse>)> {
    let (scope, project_id) = normalize_scope(req.scope.as_deref(), req.project_id)?;
    if scope == "global" {
        require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
    } else if let Some(pid) = project_id {
        require_project_credential_manage(&state.db, auth.as_ref().map(|e| &e.0), pid).await?;
    }

    let name = req.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }

    let ctype = load_credential_type(&state.db, "ssh_key").await?;
    let comment = sanitize_ssh_comment(req.comment.as_deref().unwrap_or(""), name);
    let (private_key, public_key) = generate_ed25519_keypair(&comment).await?;

    let mut data = serde_json::json!({
        "private_key": private_key,
        "public_key": public_key,
    });
    let secret_keys = vec!["private_key".to_string(), "passphrase".to_string()];
    let cfg = state.current_config();
    if let Some(key) = cfg.auth.resolved_encryption_key() {
        sunmao_shared::crypto::encrypt_fields_by_keys(&mut data, &secret_keys, &key)
            .map_err(|e| AppError::Internal(format!("encryption error: {e}")))?;
    }

    let credential = sqlx::query_as::<_, Credential>(
        r#"INSERT INTO credentials (name, cred_type, description, data, secret_keys, scope, project_id)
           VALUES ($1, 'ssh_key', '', $2, $3, $4, $5)
           RETURNING id, name, cred_type, description, data, secret_keys, metadata, scope, project_id, expires_at, last_used_at, created_at, updated_at"#,
    )
    .bind(name)
    .bind(&data)
    .bind(&secret_keys)
    .bind(&scope)
    .bind(project_id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!(
                    "credential name '{name}' already exists in this scope"
                ));
            }
        }
        AppError::from(e)
    })?;

    let project_name: Option<String> = if let Some(pid) = credential.project_id {
        sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?
    } else {
        None
    };

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "generate_ssh_key_credential",
        "credential",
        Some(&credential.id.to_string()),
        &username,
        "",
        serde_json::json!({ "name": credential.name, "scope": credential.scope, "project_id": credential.project_id }),
    )
    .await;

    let install_command = build_ssh_install_command(&public_key);
    let resp = CredentialResponse::from_credential_and_type(credential, Some(&ctype), project_name);

    Ok((
        StatusCode::CREATED,
        Json(GenerateSshKeyResponse {
            credential: resp,
            public_key,
            install_command,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_ssh_comment_strips_unsafe_chars() {
        assert_eq!(sanitize_ssh_comment("", "edge docker"), "sunmao-edge-docker");
        assert_eq!(
            sanitize_ssh_comment("ops@host; rm -rf /", "edge"),
            "ops@host--rm--rf-/"
        );
        assert_eq!(sanitize_ssh_comment("!!!", "###"), "sunmao");
    }

    #[test]
    fn test_build_ssh_install_command_is_idempotent_and_quoted() {
        let pub_key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKey sunmao-edge";
        let cmd = build_ssh_install_command(pub_key);
        assert!(cmd.contains("mkdir -p ~/.ssh && chmod 700 ~/.ssh"));
        assert!(cmd.contains("chmod 600 ~/.ssh/authorized_keys"));
        assert!(cmd.contains("grep -qxF 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKey sunmao-edge'"));
        assert!(cmd.contains("|| echo 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKey sunmao-edge' >> ~/.ssh/authorized_keys"));

        let quoted = build_ssh_install_command("ssh-ed25519 AAAA o'brien\nextra");
        assert!(quoted.contains("o'\\''brien"));
        assert!(!quoted.contains("extra"));
    }

    #[tokio::test]
    async fn test_generate_ed25519_keypair_and_encrypt_keeps_public_key_plain() {
        let (priv_key, pub_key) = generate_ed25519_keypair("sunmao-test").await.unwrap();
        assert!(priv_key.contains("BEGIN OPENSSH PRIVATE KEY"));
        assert!(pub_key.starts_with("ssh-ed25519 "));
        assert!(pub_key.ends_with("sunmao-test"));

        let enc_key = [7u8; 32];
        let mut data = serde_json::json!({
            "private_key": priv_key,
            "public_key": pub_key,
        });
        let secret_keys = vec!["private_key".to_string(), "passphrase".to_string()];
        sunmao_shared::crypto::encrypt_fields_by_keys(&mut data, &secret_keys, &enc_key).unwrap();
        assert!(data["private_key"].as_str().unwrap().starts_with("enc:"));
        assert_eq!(data["public_key"].as_str().unwrap(), pub_key);

        let now = Utc::now();
        let cred = Credential {
            id: Uuid::new_v4(),
            name: "edge-ssh".to_string(),
            cred_type: "ssh_key".to_string(),
            description: String::new(),
            data,
            secret_keys,
            metadata: serde_json::json!({}),
            scope: "global".to_string(),
            project_id: None,
            expires_at: None,
            last_used_at: None,
            created_at: now,
            updated_at: now,
        };
        let resp = CredentialResponse::from(cred);
        assert_eq!(resp.public_key.as_deref(), Some(pub_key.as_str()));
    }
}
