//! 凭证管理 API

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::{log_audit, log_audit_full};
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{
    effective_project_perms, has_global_perm, require_global, visible_project_ids,
};
use sunmao_shared::dto::{
    CreateCredentialRequest, CredentialQuery, CredentialResponse, GenerateSshKeyRequest,
    GenerateSshKeyResponse, ListResponse, UpdateCredentialScopeRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::Credential;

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
        // 仍校验项目是否存在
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
    };

    let mut count_qb = sqlx::QueryBuilder::new("SELECT COUNT(*) FROM credentials c");
    push_filters(&mut count_qb);
    let (total,): (i64,) = count_qb.build_query_as().fetch_one(&state.db).await?;

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT c.id, c.name, c.cred_type, c.data, c.scope, c.project_id, c.created_at, p.name AS project_name \
         FROM credentials c LEFT JOIN projects p ON p.id = c.project_id",
    );
    push_filters(&mut qb);
    qb.push(" ORDER BY c.created_at DESC LIMIT ");
    qb.push_bind(query.limit());
    qb.push(" OFFSET ");
    qb.push_bind(query.offset());

    let raw_rows = qb
        .build_query_as::<(
            Uuid,
            String,
            String,
            serde_json::Value,
            String,
            Option<Uuid>,
            chrono::DateTime<chrono::Utc>,
            Option<String>,
        )>()
        .fetch_all(&state.db)
        .await?;

    let mut project_names = Vec::with_capacity(raw_rows.len());
    let mut rows = Vec::with_capacity(raw_rows.len());
    for (id, name, cred_type, data, scope, project_id, created_at, project_name) in raw_rows {
        project_names.push(project_name);
        rows.push(Credential {
            id,
            name,
            cred_type,
            data,
            scope,
            project_id,
            created_at,
        });
    }

    backfill_missing_account_urls(&state, &mut rows).await;

    let items = rows
        .into_iter()
        .zip(project_names)
        .map(|(c, pname)| {
            let mut resp = CredentialResponse::from(c);
            resp.project_name = pname;
            resp
        })
        .collect();

    Ok(Json(ListResponse {
        items,
        total,
        page: query.page,
        page_size: query.limit(),
    }))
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
    let (scope, project_id) = normalize_scope(req.scope.as_deref(), req.project_id)?;
    if scope == "global" {
        require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
    } else if let Some(pid) = project_id {
        require_project_credential_manage(&state.db, auth.as_ref().map(|e| &e.0), pid).await?;
    }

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
        r#"INSERT INTO credentials (name, cred_type, data, scope, project_id)
           VALUES ($1, $2, $3, $4, $5)
           RETURNING id, name, cred_type, data, scope, project_id, created_at"#
    )
    .bind(req.name.trim())
    .bind(&cred_type)
    .bind(&data)
    .bind(&scope)
    .bind(project_id)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!(
                    "credential name '{}' already exists in this scope",
                    req.name
                ));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    let project_name: Option<String> = if let Some(pid) = credential.project_id {
        sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?
    } else {
        None
    };

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "create_credential",
        "credential",
        Some(&credential.id.to_string()),
        &username,
        "",
        serde_json::json!({ "name": credential.name, "scope": credential.scope, "project_id": credential.project_id }),
    )
    .await;

    let mut resp = CredentialResponse::from(credential);
    resp.project_name = project_name;
    Ok((StatusCode::CREATED, Json(resp)))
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
        let refs = crate::handlers::registry_probe::find_referencing_environments(&state.db, id).await?;
        if !refs.is_empty() {
            return Err(AppError::Conflict(format!(
                "该凭证正被执行环境（{}）引用，无法降级为项目私有",
                refs.join("、")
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
           SET scope = $2, project_id = $3
           WHERE id = $1
           RETURNING id, name, cred_type, data, scope, project_id, created_at"#,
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

    let project_name: Option<String> = if let Some(pid) = credential.project_id {
        sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
            .bind(pid)
            .fetch_optional(&state.db)
            .await?
    } else {
        None
    };

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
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

    let mut resp = CredentialResponse::from(credential);
    resp.project_name = project_name;
    Ok(Json(resp))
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
        return Err(sunmao_shared::AppError::NotFound(format!("credential {} not found", id)));
    };

    if scope == "global" {
        require_global(auth.as_ref().map(|e| &e.0), "credential.manage")?;
    } else if let Some(pid) = project_id {
        require_project_credential_manage(&state.db, auth.as_ref().map(|e| &e.0), pid).await?;
    }

    let refs = crate::handlers::registry_probe::find_referencing_environments(&state.db, id).await?;
    if !refs.is_empty() {
        return Err(sunmao_shared::AppError::Conflict(format!(
            "该凭证正被执行环境（{}）引用，无法删除",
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

    let comment = sanitize_ssh_comment(req.comment.as_deref().unwrap_or(""), name);
    let (private_key, public_key) = generate_ed25519_keypair(&comment).await?;

    let mut data = serde_json::json!({
        "private_key": private_key,
        "public_key": public_key,
    });
    let cfg = state.current_config();
    if let Some(key) = cfg.auth.resolved_encryption_key() {
        sunmao_shared::crypto::encrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| AppError::Internal(format!("encryption error: {e}")))?;
    }

    let credential = sqlx::query_as::<_, Credential>(
        r#"INSERT INTO credentials (name, cred_type, data, scope, project_id)
           VALUES ($1, 'ssh_key', $2, $3, $4)
           RETURNING id, name, cred_type, data, scope, project_id, created_at"#,
    )
    .bind(name)
    .bind(&data)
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

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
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
    let mut resp = CredentialResponse::from(credential);
    resp.project_name = project_name;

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
        sunmao_shared::crypto::encrypt_sensitive_fields(&mut data, &enc_key).unwrap();
        assert!(data["private_key"].as_str().unwrap().starts_with("enc:"));
        assert_eq!(data["public_key"].as_str().unwrap(), pub_key);

        let cred = Credential {
            id: Uuid::new_v4(),
            name: "edge-ssh".to_string(),
            cred_type: "ssh_key".to_string(),
            data,
            scope: "global".to_string(),
            project_id: None,
            created_at: chrono::Utc::now(),
        };
        let resp = CredentialResponse::from(cred);
        assert_eq!(resp.public_key.as_deref(), Some(pub_key.as_str()));
    }
}
