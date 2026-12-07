//! 镜像仓库连通与鉴权探测（Docker Registry v2 API）及执行环境-仓库关联辅助
//!
//! 供 `POST /api/credentials/{id}/test`、`environments.rs` CRUD/预检与 `credentials.rs` 引用校验共用。

use axum::extract::{Path, State};
use axum::{Extension, Json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit_full;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{has_global_perm, require_global, visible_project_ids};
use sunmao_shared::dto::{
    EnvDiagnosticCheck, EnvDiagnostics, EnvFixCommand, EnvRegistryBindingInput,
    EnvRegistryBindingResponse, TestExecutionEnvironmentResponse, TestRegistryResponse,
};
use sunmao_shared::error::{AppError, AppResult};

#[derive(sqlx::FromRow)]
struct EnvRegistryJoinRow {
    environment_id: Uuid,
    credential_id: Uuid,
    credential_name: String,
    cred_type: String,
    data: serde_json::Value,
    repo_prefix: String,
    priority: i32,
}

/// 校验执行环境绑定的默认镜像仓与关联镜像仓列表（必须存在、为 global 作用域且类型为 swr_auth/docker_registry）
pub async fn validate_registry_bindings(
    db: &sqlx::PgPool,
    default_registry_credential_id: Option<Uuid>,
    bindings: &[EnvRegistryBindingInput],
) -> AppResult<Vec<EnvRegistryBindingInput>> {
    let mut normalized: Vec<EnvRegistryBindingInput> = Vec::with_capacity(bindings.len());
    let mut seen_pairs: HashSet<(Uuid, String)> = HashSet::new();
    let mut all_ids: Vec<Uuid> = Vec::new();

    if let Some(cid) = default_registry_credential_id {
        all_ids.push(cid);
    }
    for b in bindings {
        let prefix = b.repo_prefix.trim().trim_matches('/').to_string();
        if prefix.contains("..") || prefix.contains(char::is_whitespace) {
            return Err(AppError::Validation(format!(
                "非法的 repo_prefix '{}'",
                b.repo_prefix
            )));
        }
        if seen_pairs.insert((b.credential_id, prefix.clone())) {
            all_ids.push(b.credential_id);
            normalized.push(EnvRegistryBindingInput {
                credential_id: b.credential_id,
                repo_prefix: prefix,
                priority: b.priority,
            });
        }
    }

    let mut checked: HashSet<Uuid> = HashSet::new();
    for cid in all_ids {
        if !checked.insert(cid) {
            continue;
        }
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT cred_type, scope FROM credentials WHERE id = $1")
                .bind(cid)
                .fetch_optional(db)
                .await?;
        let Some((cred_type, scope)) = row else {
            return Err(AppError::Validation(format!(
                "关联镜像仓库凭证 {cid} 不存在"
            )));
        };
        if scope != "global" {
            return Err(AppError::Forbidden(
                "执行环境只能绑定全局作用域（global）镜像仓库凭证".into(),
            ));
        }
        if cred_type != "swr_auth" && cred_type != "docker_registry" {
            return Err(AppError::Validation(format!(
                "镜像仓库凭证类型不匹配：期望 swr_auth 或 docker_registry，实际为 '{cred_type}'"
            )));
        }
    }

    Ok(normalized)
}

/// 在事务内同步 `execution_environment_registries` 关联表
pub async fn sync_env_registries(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    env_id: Uuid,
    bindings: &[EnvRegistryBindingInput],
) -> AppResult<()> {
    sqlx::query("DELETE FROM execution_environment_registries WHERE environment_id = $1")
        .bind(env_id)
        .execute(&mut **tx)
        .await?;

    for b in bindings {
        sqlx::query(
            "INSERT INTO execution_environment_registries (environment_id, credential_id, repo_prefix, priority) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(env_id)
        .bind(b.credential_id)
        .bind(&b.repo_prefix)
        .bind(b.priority)
        .execute(&mut **tx)
        .await?;
    }

    Ok(())
}

/// 批量查询执行环境的关联镜像仓库列表（脱敏摘要）
pub async fn fetch_env_registries_map(
    db: &sqlx::PgPool,
    env_ids: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<EnvRegistryBindingResponse>>> {
    let mut map: HashMap<Uuid, Vec<EnvRegistryBindingResponse>> = HashMap::new();
    if env_ids.is_empty() {
        return Ok(map);
    }

    let rows: Vec<EnvRegistryJoinRow> = sqlx::query_as(
        "SELECT r.environment_id, r.credential_id, c.name AS credential_name, c.cred_type, \
                c.data, r.repo_prefix, r.priority \
         FROM execution_environment_registries r \
         JOIN credentials c ON c.id = r.credential_id \
         WHERE r.environment_id = ANY($1) \
         ORDER BY r.priority ASC, c.name ASC",
    )
    .bind(env_ids)
    .fetch_all(db)
    .await?;

    for r in rows {
        let registry_host = r
            .data
            .get("registry")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        map.entry(r.environment_id)
            .or_default()
            .push(EnvRegistryBindingResponse {
                credential_id: r.credential_id,
                credential_name: r.credential_name,
                cred_type: r.cred_type,
                registry_host,
                repo_prefix: r.repo_prefix,
                priority: r.priority,
            });
    }

    Ok(map)
}

/// 检查凭证是否仍被任意执行环境（连接凭证、默认镜像仓或关联镜像仓）引用，若被引用返回引用环境名列表
pub async fn find_referencing_environments(
    db: &sqlx::PgPool,
    cred_id: Uuid,
) -> AppResult<Vec<String>> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT DISTINCT e.name \
         FROM execution_environments e \
         LEFT JOIN execution_environment_registries r ON r.environment_id = e.id \
         WHERE e.credential_id = $1 \
            OR e.default_registry_credential_id = $1 \
            OR r.credential_id = $1 \
         ORDER BY e.name",
    )
    .bind(cred_id)
    .fetch_all(db)
    .await?;

    Ok(rows.into_iter().map(|(name,)| name).collect())
}

/// 在宿主连通性探测通过后，追加关联镜像仓库的 `registry_login` 预检项
pub async fn append_registry_login_checks(
    db: &sqlx::PgPool,
    result: &mut TestExecutionEnvironmentResponse,
    default_registry_credential_id: Option<Uuid>,
    registry_credential_ids: &[Uuid],
) {
    if !result.ok {
        return;
    }

    let mut ordered_ids: Vec<Uuid> = Vec::new();
    let mut seen: HashSet<Uuid> = HashSet::new();
    if let Some(cid) = default_registry_credential_id {
        if seen.insert(cid) {
            ordered_ids.push(cid);
        }
    }
    for &cid in registry_credential_ids {
        if seen.insert(cid) {
            ordered_ids.push(cid);
        }
    }
    if ordered_ids.is_empty() {
        return;
    }

    let diag = result.diagnostics.get_or_insert_with(|| EnvDiagnostics {
        remote_user: None,
        remote_groups: vec![],
        detected_runtime: None,
        recommended_adapter: None,
        effective_adapter: None,
        checks: vec![],
        fix_commands: vec![],
    });

    let mut any_failed = false;
    for cid in ordered_ids {
        match probe_registry_credential(db, cid).await {
            Ok(reg_res) => {
                let reg_label = reg_res
                    .registry
                    .clone()
                    .unwrap_or_else(|| cid.to_string());
                diag.checks.push(EnvDiagnosticCheck {
                    key: format!("registry_login:{cid}"),
                    label: format!("镜像仓库登录 ({reg_label})"),
                    status: if reg_res.ok { "ok" } else { "fail" }.to_string(),
                    detail: reg_res.message.clone(),
                });
                if !reg_res.ok {
                    any_failed = true;
                    diag.fix_commands.push(EnvFixCommand {
                        title: format!("检查镜像仓库 '{reg_label}' 账号、密码与 TLS 证书"),
                        command: format!("curl -vk https://{}/v2/", reg_label.trim_start_matches("https://").trim_start_matches("http://")),
                    });
                }
            }
            Err(err) => {
                any_failed = true;
                diag.checks.push(EnvDiagnosticCheck {
                    key: format!("registry_login:{cid}"),
                    label: "镜像仓库登录".to_string(),
                    status: "fail".to_string(),
                    detail: format!("探测异常：{err}"),
                });
            }
        }
    }

    if any_failed {
        result.ok = false;
        result.message = format!("{}；但部分关联镜像仓库登录校验未通过，请展开诊断详情", result.message);
    }
}

/// 解析 Docker Registry v2 `WWW-Authenticate: Bearer realm="...",service="...",scope="..."` 响应头
fn parse_bearer_challenge(header_val: &str) -> Option<(String, Option<String>, Option<String>)> {
    let trimmed = header_val.trim();
    let rest = if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
        &trimmed[7..]
    } else {
        return None;
    };

    let mut realm = None;
    let mut service = None;
    let mut scope = None;

    for part in rest.split(',') {
        let kv = part.trim();
        let Some((k, v)) = kv.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_matches('"').to_string();
        match key.as_str() {
            "realm" if !val.is_empty() => realm = Some(val),
            "service" if !val.is_empty() => service = Some(val),
            "scope" if !val.is_empty() => scope = Some(val),
            _ => {}
        }
    }

    realm.map(|r| (r, service, scope))
}

fn normalize_registry_base(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

/// 探测单个镜像仓库凭证的 `/v2/` 连通性与鉴权（零明文凭据外泄）
pub async fn probe_registry_credential(
    db: &sqlx::PgPool,
    cred_id: Uuid,
) -> AppResult<TestRegistryResponse> {
    let row: Option<(String, String, serde_json::Value)> =
        sqlx::query_as("SELECT name, cred_type, data FROM credentials WHERE id = $1")
            .bind(cred_id)
            .fetch_optional(db)
            .await?;

    let Some((cred_name, cred_type, mut data)) = row else {
        return Err(AppError::NotFound(format!("credential {cred_id} not found")));
    };

    if cred_type != "swr_auth" && cred_type != "docker_registry" {
        return Err(AppError::Validation(format!(
            "凭证 '{}' 类型为 '{}'，仅支持 swr_auth / docker_registry 镜像仓库测试",
            cred_name, cred_type
        )));
    }

    if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| AppError::Internal(format!("Failed to decrypt credential: {e}")))?;
    }

    let registry = data
        .get("registry")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation(format!("凭证 '{}' 缺少 registry 地址", cred_name)))?
        .to_string();

    let auth_mode = data
        .get("auth_mode")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("credentials");
    let username = data
        .get("username")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let password = data
        .get("password")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let tls_verify = data
        .get("tls_verify")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let ca_cert = data
        .get("ca_cert")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(10));
    if !tls_verify {
        builder = builder.danger_accept_invalid_certs(true);
    }
    if let Some(pem) = ca_cert {
        match reqwest::Certificate::from_pem(pem.as_bytes()) {
            Ok(cert) => {
                builder = builder.add_root_certificate(cert);
            }
            Err(e) => {
                return Ok(TestRegistryResponse {
                    ok: false,
                    message: format!("自定义 CA 证书 PEM 解析失败: {e}"),
                    registry: Some(registry),
                    status_code: None,
                });
            }
        }
    }

    let client = builder
        .build()
        .map_err(|e| AppError::Internal(format!("Failed to build HTTP client: {e}")))?;

    let base_url = normalize_registry_base(&registry);
    let v2_url = format!("{base_url}/v2/");

    let initial = match client.get(&v2_url).send().await {
        Ok(resp) => resp,
        Err(e) => {
            return Ok(TestRegistryResponse {
                ok: false,
                message: format!("无法连接镜像仓库 '{registry}': {e}"),
                registry: Some(registry),
                status_code: None,
            });
        }
    };

    let code = initial.status().as_u16();
    if initial.status().is_success() {
        return Ok(TestRegistryResponse {
            ok: true,
            message: format!("镜像仓库 '{registry}' 连通成功（HTTP {code}）"),
            registry: Some(registry),
            status_code: Some(code),
        });
    }

    if code != 401 {
        return Ok(TestRegistryResponse {
            ok: false,
            message: format!("镜像仓库 '{registry}' 返回异常状态 HTTP {code}"),
            registry: Some(registry),
            status_code: Some(code),
        });
    }

    let www_auth = initial
        .headers()
        .get(reqwest::header::WWW_AUTHENTICATE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    if let Some((realm, service, scope)) = parse_bearer_challenge(&www_auth) {
        let mut token_req = client.get(&realm);
        let mut query_params: Vec<(&str, String)> = Vec::new();
        if let Some(svc) = service {
            query_params.push(("service", svc));
        }
        if let Some(sc) = scope {
            query_params.push(("scope", sc));
        }
        if !query_params.is_empty() {
            token_req = token_req.query(&query_params);
        }
        if auth_mode != "anonymous" && !username.is_empty() {
            token_req = token_req.basic_auth(username, Some(password));
        }

        let token_resp = match token_req.send().await {
            Ok(r) => r,
            Err(e) => {
                return Ok(TestRegistryResponse {
                    ok: false,
                    message: format!("镜像仓库 '{registry}' 鉴权服务请求失败: {e}"),
                    registry: Some(registry),
                    status_code: None,
                });
            }
        };

        let token_code = token_resp.status().as_u16();
        if !token_resp.status().is_success() {
            return Ok(TestRegistryResponse {
                ok: false,
                message: format!(
                    "镜像仓库 '{registry}' 鉴权失败（Token 服务返回 HTTP {token_code}），请检查账号/密码"
                ),
                registry: Some(registry),
                status_code: Some(token_code),
            });
        }

        let token_json: serde_json::Value = token_resp.json().await.unwrap_or_default();
        let bearer = token_json
            .get("token")
            .or_else(|| token_json.get("access_token"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if bearer.is_empty() {
            return Ok(TestRegistryResponse {
                ok: false,
                message: format!("镜像仓库 '{registry}' Token 响应缺少有效 token 字段"),
                registry: Some(registry),
                status_code: Some(token_code),
            });
        }

        let retry = match client.get(&v2_url).bearer_auth(bearer).send().await {
            Ok(r) => r,
            Err(e) => {
                return Ok(TestRegistryResponse {
                    ok: false,
                    message: format!("镜像仓库 '{registry}' Bearer 复检失败: {e}"),
                    registry: Some(registry),
                    status_code: None,
                });
            }
        };
        let retry_code = retry.status().as_u16();
        if retry.status().is_success() {
            return Ok(TestRegistryResponse {
                ok: true,
                message: format!("镜像仓库 '{registry}' 鉴权与连通测试通过（HTTP {retry_code}）"),
                registry: Some(registry),
                status_code: Some(retry_code),
            });
        }
        return Ok(TestRegistryResponse {
            ok: false,
            message: format!("镜像仓库 '{registry}' Bearer 鉴权未通过（HTTP {retry_code}）"),
            registry: Some(registry),
            status_code: Some(retry_code),
        });
    }

    if auth_mode != "anonymous" && !username.is_empty() {
        let retry = match client
            .get(&v2_url)
            .basic_auth(username, Some(password))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return Ok(TestRegistryResponse {
                    ok: false,
                    message: format!("镜像仓库 '{registry}' Basic 鉴权请求失败: {e}"),
                    registry: Some(registry),
                    status_code: None,
                });
            }
        };
        let retry_code = retry.status().as_u16();
        if retry.status().is_success() {
            return Ok(TestRegistryResponse {
                ok: true,
                message: format!("镜像仓库 '{registry}' 鉴权与连通测试通过（HTTP {retry_code}）"),
                registry: Some(registry),
                status_code: Some(retry_code),
            });
        }
        return Ok(TestRegistryResponse {
            ok: false,
            message: format!("镜像仓库 '{registry}' 用户名或密码认证失败（HTTP {retry_code}）"),
            registry: Some(registry),
            status_code: Some(retry_code),
        });
    }

    Ok(TestRegistryResponse {
        ok: false,
        message: format!("镜像仓库 '{registry}' 需要认证（HTTP 401），当前为匿名模式或未提供用户名"),
        registry: Some(registry),
        status_code: Some(401),
    })
}

/// POST /api/credentials/{id}/test
pub async fn test_credential(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<Json<TestRegistryResponse>> {
    let meta: Option<(String, Option<Uuid>)> =
        sqlx::query_as("SELECT scope, project_id FROM credentials WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;

    let Some((scope, project_id)) = meta else {
        return Err(AppError::NotFound(format!("credential {id} not found")));
    };

    if scope == "global" {
        require_global(auth.as_ref().map(|e| &e.0), "credential.read")?;
    } else if let Some(pid) = project_id {
        if let Some(user) = auth.as_ref().map(|e| &e.0) {
            if !has_global_perm(user, "credential.read") {
                if let Some(allowed) = visible_project_ids(&state.db, Some(user)).await? {
                    if !allowed.contains(&pid) {
                        return Err(AppError::Forbidden("no access to this project credential".into()));
                    }
                }
            }
        }
    }

    let res = probe_registry_credential(&state.db, id).await?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "test_registry_credential",
        "credential",
        Some(&id.to_string()),
        &username,
        "",
        serde_json::json!({ "ok": res.ok, "registry": res.registry, "status_code": res.status_code }),
    )
    .await;

    Ok(Json(res))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_bearer_challenge_extracts_realm_and_service() {
        let h = r#"Bearer realm="https://auth.docker.io/token",service="registry.docker.io",scope="repository:library/nginx:pull""#;
        let (realm, service, scope) = parse_bearer_challenge(h).unwrap();
        assert_eq!(realm, "https://auth.docker.io/token");
        assert_eq!(service.as_deref(), Some("registry.docker.io"));
        assert_eq!(scope.as_deref(), Some("repository:library/nginx:pull"));
    }

    #[test]
    fn test_normalize_registry_base_adds_https() {
        assert_eq!(normalize_registry_base("ghcr.io/"), "https://ghcr.io");
        assert_eq!(normalize_registry_base("http://10.0.0.5:5000/"), "http://10.0.0.5:5000");
    }
}
