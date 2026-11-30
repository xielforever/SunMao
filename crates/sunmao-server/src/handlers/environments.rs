//! 执行环境 API：支持本地 Docker、远程 Docker（无认证 / mTLS / SSH）与外部 Kubernetes 集群。

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Deserialize;
use sunmao_engine::clients::docker::{
    local_docker_available, probe_docker_version, redact_docker_host, DockerAuthContext,
    DockerAuthMaterial,
};
use sunmao_engine::clients::kubernetes::KubeClient;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::AuthUser;
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{
    CreateExecutionEnvironmentRequest, ExecutionCapabilitiesResponse, ExecutionEnvironmentResponse,
    TestExecutionEnvironmentRequest, TestExecutionEnvironmentResponse,
    UpdateExecutionEnvironmentRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::ExecutionEnvironment;

#[derive(Debug, Deserialize)]
pub struct DeleteEnvQuery {
    #[serde(default)]
    pub force: bool,
}

const ENV_SELECT_SQL: &str = "SELECT e.id, e.name, e.kind, e.description, e.docker_host, e.auth_mode, \
    e.credential_id, c.name AS credential_name, e.k8s_namespace, e.enabled, e.is_default, \
    e.last_tested_at, e.last_test_ok, e.last_test_message, e.created_at, e.updated_at \
    FROM execution_environments e \
    LEFT JOIN credentials c ON c.id = e.credential_id";

type EnvJoinRow = (
    Uuid,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<Uuid>,
    Option<String>,
    Option<String>,
    bool,
    bool,
    Option<chrono::DateTime<chrono::Utc>>,
    Option<bool>,
    Option<String>,
    chrono::DateTime<chrono::Utc>,
    chrono::DateTime<chrono::Utc>,
);

fn row_to_response(r: EnvJoinRow) -> ExecutionEnvironmentResponse {
    ExecutionEnvironmentResponse {
        id: r.0,
        name: r.1,
        kind: r.2,
        description: r.3,
        docker_host: r.4,
        auth_mode: r.5,
        credential_id: r.6,
        credential_name: r.7,
        k8s_namespace: r.8,
        enabled: r.9,
        is_default: r.10,
        last_tested_at: r.11,
        last_test_ok: r.12,
        last_test_message: r.13,
        created_at: r.14,
        updated_at: r.15,
    }
}

async fn validate_env_config(
    db: &sqlx::PgPool,
    kind: &str,
    docker_host: Option<&str>,
    auth_mode: &str,
    credential_id: Option<Uuid>,
    k8s_namespace: Option<&str>,
) -> AppResult<(Option<String>, String, Option<Uuid>, Option<String>)> {
    match kind {
        "local_docker" => Ok((None, "none".to_string(), None, None)),
        "remote_docker" => {
            let host = docker_host
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::Validation("remote_docker requires docker_host".into()))?;
            let mode = match auth_mode {
                "none" | "tls" | "ssh" => auth_mode.to_string(),
                _ => {
                    return Err(AppError::Validation(
                        "remote_docker auth_mode must be none, tls or ssh".into(),
                    ))
                }
            };
            let cred_id = match mode.as_str() {
                "none" => None,
                "tls" => {
                    if !(host.starts_with("tcp://") || host.starts_with("https://")) {
                        return Err(AppError::Validation(
                            "TLS 模式需要 tcp:// 或 https:// 格式的 DOCKER_HOST".into(),
                        ));
                    }
                    let cid = credential_id.ok_or_else(|| {
                        AppError::Validation("TLS 认证模式必须关联 docker_tls 凭证".into())
                    })?;
                    verify_credential_type(db, cid, "docker_tls").await?;
                    Some(cid)
                }
                "ssh" => {
                    if !host.starts_with("ssh://") {
                        return Err(AppError::Validation(
                            "SSH 认证模式需要 ssh://user@host 格式的 DOCKER_HOST".into(),
                        ));
                    }
                    let cid = credential_id.ok_or_else(|| {
                        AppError::Validation("SSH 认证模式必须关联 ssh_key 凭证".into())
                    })?;
                    verify_credential_type(db, cid, "ssh_key").await?;
                    Some(cid)
                }
                _ => unreachable!(),
            };
            Ok((Some(host.to_string()), mode, cred_id, None))
        }
        "kubernetes" => {
            let cid = credential_id.ok_or_else(|| {
                AppError::Validation("kubernetes 执行环境必须关联 kubeconfig 凭证".into())
            })?;
            verify_credential_type(db, cid, "kubeconfig").await?;
            let ns = k8s_namespace
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Ok((None, "kubeconfig".to_string(), Some(cid), ns))
        }
        _ => Err(AppError::Validation(
            "kind must be local_docker, remote_docker or kubernetes".into(),
        )),
    }
}

async fn verify_credential_type(
    db: &sqlx::PgPool,
    cred_id: Uuid,
    expected_type: &str,
) -> AppResult<()> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT cred_type, scope FROM credentials WHERE id = $1")
            .bind(cred_id)
            .fetch_optional(db)
            .await?;
    let Some((cred_type, scope)) = row else {
        return Err(AppError::Validation(format!(
            "关联凭证 {cred_id} 不存在"
        )));
    };
    if scope != "global" {
        return Err(AppError::Forbidden(
            "执行环境只能绑定全局作用域（global）凭证".into(),
        ));
    }
    if cred_type != expected_type {
        return Err(AppError::Validation(format!(
            "凭证类型不匹配：期望 '{expected_type}'，实际为 '{cred_type}'"
        )));
    }
    Ok(())
}

/// GET /api/execution-environments/capabilities
pub async fn capabilities(
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<ExecutionCapabilitiesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.read")?;

    let k8s_ok = KubeClient::new().await.is_ok();
    let local_docker = local_docker_available().await;
    let (effective_default, desc) = if k8s_ok {
        (
            "kubernetes",
            "当前 SunMao 运行在 Kubernetes 集群中；流水线留空执行环境时默认调度至本集群 Pod。",
        )
    } else if local_docker {
        (
            "local_docker",
            "当前宿主检测到可用本地 Docker；流水线留空执行环境时默认使用本机 Docker。",
        )
    } else {
        (
            "host",
            "当前宿主未检测到 Kubernetes 或本地 Docker，流水线留空执行环境时默认使用主机直跑（可在下方登记远程 Docker 或外部 K8s）。",
        )
    };

    Ok(Json(ExecutionCapabilitiesResponse {
        kubernetes: k8s_ok,
        local_docker,
        effective_default: effective_default.to_string(),
        default_tier_description: desc.to_string(),
    }))
}

/// GET /api/execution-environments
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<Vec<ExecutionEnvironmentResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.read")?;

    let sql = format!("{ENV_SELECT_SQL} ORDER BY e.is_default DESC, e.created_at ASC");
    let rows = sqlx::query_as::<_, EnvJoinRow>(&sql)
        .fetch_all(&state.db)
        .await?;

    Ok(Json(rows.into_iter().map(row_to_response).collect()))
}

async fn clear_tier_default(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, kind: &str) -> AppResult<()> {
    if kind == "kubernetes" {
        sqlx::query(
            "UPDATE execution_environments SET is_default = false WHERE is_default AND kind = 'kubernetes'",
        )
        .execute(&mut **tx)
        .await?;
    } else {
        sqlx::query(
            "UPDATE execution_environments SET is_default = false WHERE is_default AND kind <> 'kubernetes'",
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn fetch_one_response(db: &sqlx::PgPool, id: Uuid) -> AppResult<ExecutionEnvironmentResponse> {
    let sql = format!("{ENV_SELECT_SQL} WHERE e.id = $1");
    let row = sqlx::query_as::<_, EnvJoinRow>(&sql)
        .bind(id)
        .fetch_one(db)
        .await?;
    Ok(row_to_response(row))
}

/// POST /api/execution-environments
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<CreateExecutionEnvironmentRequest>,
) -> AppResult<(StatusCode, Json<ExecutionEnvironmentResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.manage")?;

    let name = req.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }
    let (docker_host, auth_mode, credential_id, k8s_namespace) = validate_env_config(
        &state.db,
        &req.kind,
        req.docker_host.as_deref(),
        &req.auth_mode,
        req.credential_id,
        req.k8s_namespace.as_deref(),
    )
    .await?;

    let mut tx = state.db.begin().await?;
    if req.is_default {
        clear_tier_default(&mut tx, &req.kind).await?;
    }
    let inserted: ExecutionEnvironment = sqlx::query_as(
        "INSERT INTO execution_environments \
             (name, kind, description, docker_host, auth_mode, credential_id, k8s_namespace, enabled, is_default) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
         RETURNING id, name, kind, description, docker_host, auth_mode, credential_id, k8s_namespace, \
                   enabled, is_default, last_tested_at, last_test_ok, last_test_message, created_at, updated_at",
    )
    .bind(name)
    .bind(&req.kind)
    .bind(req.description.trim())
    .bind(&docker_host)
    .bind(&auth_mode)
    .bind(credential_id)
    .bind(&k8s_namespace)
    .bind(req.enabled)
    .bind(req.is_default)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if let Some(db_err) = err.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("execution environment '{name}' already exists"));
            }
        }
        AppError::from(err)
    })?;
    tx.commit().await?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "create_execution_environment",
        "execution_environment",
        Some(&inserted.id.to_string()),
        &actor,
    )
    .await;

    Ok((StatusCode::CREATED, Json(fetch_one_response(&state.db, inserted.id).await?)))
}

/// PUT /api/execution-environments/{id}
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateExecutionEnvironmentRequest>,
) -> AppResult<Json<ExecutionEnvironmentResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.manage")?;

    let existing: ExecutionEnvironment = sqlx::query_as(
        "SELECT id, name, kind, description, docker_host, auth_mode, credential_id, k8s_namespace, \
                enabled, is_default, last_tested_at, last_test_ok, last_test_message, created_at, updated_at \
         FROM execution_environments WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("execution environment {id} not found")))?;

    let new_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.name)
        .to_string();
    let new_kind = req.kind.unwrap_or(existing.kind);
    let new_desc = req
        .description
        .map(|s| s.trim().to_string())
        .unwrap_or(existing.description);
    let new_host_in = req.docker_host.or(existing.docker_host);
    let new_auth_mode_in = req.auth_mode.unwrap_or(existing.auth_mode);
    let new_cred_in = req.credential_id.or(existing.credential_id);
    let new_ns_in = req.k8s_namespace.or(existing.k8s_namespace);
    let new_enabled = req.enabled.unwrap_or(existing.enabled);
    let new_is_default = req.is_default.unwrap_or(existing.is_default);

    let (docker_host, auth_mode, credential_id, k8s_namespace) = validate_env_config(
        &state.db,
        &new_kind,
        new_host_in.as_deref(),
        &new_auth_mode_in,
        new_cred_in,
        new_ns_in.as_deref(),
    )
    .await?;

    let mut tx = state.db.begin().await?;
    if new_is_default {
        clear_tier_default(&mut tx, &new_kind).await?;
    }
    sqlx::query(
        "UPDATE execution_environments \
         SET name = $2, kind = $3, description = $4, docker_host = $5, auth_mode = $6, \
             credential_id = $7, k8s_namespace = $8, enabled = $9, is_default = $10, updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&new_name)
    .bind(&new_kind)
    .bind(&new_desc)
    .bind(&docker_host)
    .bind(&auth_mode)
    .bind(credential_id)
    .bind(&k8s_namespace)
    .bind(new_enabled)
    .bind(new_is_default)
    .execute(&mut *tx)
    .await
    .map_err(|err| {
        if let Some(db_err) = err.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("execution environment '{new_name}' already exists"));
            }
        }
        AppError::from(err)
    })?;
    tx.commit().await?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "update_execution_environment",
        "execution_environment",
        Some(&id.to_string()),
        &actor,
    )
    .await;

    Ok(Json(fetch_one_response(&state.db, id).await?))
}

async fn run_connectivity_probe(
    state: &AppState,
    kind: &str,
    docker_host: Option<&str>,
    auth_mode: &str,
    credential_id: Option<Uuid>,
    k8s_namespace: Option<&str>,
) -> AppResult<TestExecutionEnvironmentResponse> {
    let (host, mode, cred_id, k8s_ns) = validate_env_config(
        &state.db,
        kind,
        docker_host,
        auth_mode,
        credential_id,
        k8s_namespace,
    )
    .await?;

    match kind {
        "local_docker" => match probe_docker_version(None, None).await {
            Ok(ver) => Ok(TestExecutionEnvironmentResponse {
                ok: true,
                message: format!("本机 Docker 连接成功 (Server {ver})"),
                version: Some(ver),
            }),
            Err(err) => Ok(TestExecutionEnvironmentResponse {
                ok: false,
                message: format!("本机 Docker 不可用：{err}"),
                version: None,
            }),
        },
        "remote_docker" => {
            let auth_ctx = if mode == "none" {
                None
            } else {
                let cid = cred_id.expect("validated credential_id");
                let data = load_decrypted_credential_data(&state.db, cid).await?;
                let material = match mode.as_str() {
                    "tls" => {
                        let ca_cert = data["ca_cert"].as_str().unwrap_or_default().to_string();
                        let client_cert = data["client_cert"].as_str().unwrap_or_default().to_string();
                        let client_key = data["client_key"]
                            .as_str()
                            .or_else(|| data["client_private_key"].as_str())
                            .unwrap_or_default()
                            .to_string();
                        if ca_cert.trim().is_empty()
                            || client_cert.trim().is_empty()
                            || client_key.trim().is_empty()
                        {
                            return Ok(TestExecutionEnvironmentResponse {
                                ok: false,
                                message: "TLS 凭证缺少 ca_cert / client_cert / client_key".to_string(),
                                version: None,
                            });
                        }
                        DockerAuthMaterial::Tls {
                            ca_cert,
                            client_cert,
                            client_key,
                        }
                    }
                    "ssh" => {
                        let private_key = data["private_key"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string();
                        if private_key.trim().is_empty() {
                            return Ok(TestExecutionEnvironmentResponse {
                                ok: false,
                                message: "SSH 凭证缺少 private_key".to_string(),
                                version: None,
                            });
                        }
                        let passphrase = data["passphrase"].as_str().map(str::to_string);
                        DockerAuthMaterial::Ssh {
                            private_key,
                            passphrase,
                        }
                    }
                    _ => unreachable!(),
                };
                Some(DockerAuthContext::from_material(material).map_err(|e| AppError::Internal(e.to_string()))?)
            };
            let host_str = host.as_deref().unwrap_or_default();
            match probe_docker_version(Some(host_str), auth_ctx.as_ref()).await {
                Ok(ver) => Ok(TestExecutionEnvironmentResponse {
                    ok: true,
                    message: format!(
                        "远程 Docker ({}) 连接成功 (Server {ver})",
                        redact_docker_host(host_str)
                    ),
                    version: Some(ver),
                }),
                Err(err) => Ok(TestExecutionEnvironmentResponse {
                    ok: false,
                    message: format!(
                        "远程 Docker ({}) 连接失败：{err}",
                        redact_docker_host(host_str)
                    ),
                    version: None,
                }),
            }
        }
        "kubernetes" => {
            let cid = cred_id.expect("validated kubeconfig credential_id");
            let data = load_decrypted_credential_data(&state.db, cid).await?;
            let kubeconfig = data["content"]
                .as_str()
                .or_else(|| data["kubeconfig"].as_str())
                .unwrap_or_default();
            if kubeconfig.trim().is_empty() {
                return Ok(TestExecutionEnvironmentResponse {
                    ok: false,
                    message: "Kubeconfig 凭证内容为空".to_string(),
                    version: None,
                });
            }
            let client = match KubeClient::from_kubeconfig_yaml(kubeconfig).await {
                Ok(c) => c,
                Err(e) => {
                    return Ok(TestExecutionEnvironmentResponse {
                        ok: false,
                        message: format!("Kubeconfig 解析失败：{e}"),
                        version: None,
                    });
                }
            };
            let ns = k8s_ns.as_deref().unwrap_or("default");
            match client.probe_connectivity(ns).await {
                Ok(ver_str) => Ok(TestExecutionEnvironmentResponse {
                    ok: true,
                    message: format!("Kubernetes 连接成功 ({ver_str}，命名空间 {ns} 可访问)"),
                    version: Some(ver_str),
                }),
                Err(msg) => Ok(TestExecutionEnvironmentResponse {
                    ok: false,
                    message: msg,
                    version: None,
                }),
            }
        }
        _ => unreachable!(),
    }
}

async fn load_decrypted_credential_data(
    db: &sqlx::PgPool,
    cred_id: Uuid,
) -> AppResult<serde_json::Value> {
    let row: (serde_json::Value,) =
        sqlx::query_as("SELECT data FROM credentials WHERE id = $1")
            .bind(cred_id)
            .fetch_optional(db)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("credential {cred_id} not found")))?;
    let mut data = row.0;
    if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| AppError::Internal(format!("Failed to decrypt credential: {e}")))?;
    }
    Ok(data)
}

/// POST /api/execution-environments/test（保存前草稿测试）
pub async fn test_draft(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<TestExecutionEnvironmentRequest>,
) -> AppResult<Json<TestExecutionEnvironmentResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.manage")?;

    let result = run_connectivity_probe(
        &state,
        &req.kind,
        req.docker_host.as_deref(),
        &req.auth_mode,
        req.credential_id,
        req.k8s_namespace.as_deref(),
    )
    .await?;
    Ok(Json(result))
}

/// POST /api/execution-environments/{id}/test
pub async fn test_existing(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<TestExecutionEnvironmentResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.manage")?;

    let existing: ExecutionEnvironment = sqlx::query_as(
        "SELECT id, name, kind, description, docker_host, auth_mode, credential_id, k8s_namespace, \
                enabled, is_default, last_tested_at, last_test_ok, last_test_message, created_at, updated_at \
         FROM execution_environments WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("execution environment {id} not found")))?;

    let result = run_connectivity_probe(
        &state,
        &existing.kind,
        existing.docker_host.as_deref(),
        &existing.auth_mode,
        existing.credential_id,
        existing.k8s_namespace.as_deref(),
    )
    .await?;

    sqlx::query(
        "UPDATE execution_environments \
         SET last_tested_at = now(), last_test_ok = $2, last_test_message = $3, updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(result.ok)
    .bind(&result.message)
    .execute(&state.db)
    .await?;

    Ok(Json(result))
}

/// DELETE /api/execution-environments/{id}
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Query(query): Query<DeleteEnvQuery>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.manage")?;

    let existing: Option<(String,)> =
        sqlx::query_as("SELECT name FROM execution_environments WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;

    let Some((env_name,)) = existing else {
        return Err(AppError::NotFound(format!(
            "execution environment {id} not found"
        )));
    };

    if !query.force {
        let refs: Vec<(String,)> = sqlx::query_as(
            "SELECT name FROM pipelines WHERE definition->>'environment' = $1 ORDER BY name",
        )
        .bind(&env_name)
        .fetch_all(&state.db)
        .await?;

        if !refs.is_empty() {
            let names: Vec<String> = refs.into_iter().map(|(n,)| n).collect();
            return Err(AppError::Conflict(format!(
                "执行环境「{}」正被以下管道引用：{}（确认强删请加 force=true）",
                env_name,
                names.join("、")
            )));
        }
    }

    sqlx::query("DELETE FROM execution_environments WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "delete_execution_environment",
        "execution_environment",
        Some(&id.to_string()),
        &actor,
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}
