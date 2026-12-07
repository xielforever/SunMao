//! 镜像仓库连通与鉴权探测（Docker Registry v2 API）
//!
//! 供 `POST /api/credentials/{id}/test` 与执行环境 `registry_login` 预检共用。

use axum::extract::{Path, State};
use axum::{Extension, Json};
use std::time::Duration;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit_full;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{has_global_perm, require_global, visible_project_ids};
use sunmao_shared::dto::TestRegistryResponse;
use sunmao_shared::error::{AppError, AppResult};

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

    // 1) Bearer Token 交换（Docker Hub / GHCR / Harbor / SWR）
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
                message: format!("镜像仓库 '{registry}' 鉴权失败（Token 服务返回 HTTP {token_code}），请检查账号/密码"),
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

    // 2) Basic Auth 直连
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
