//! 执行环境 API：支持本地 Docker、远程 Docker（无认证 / mTLS / SSH）与外部 Kubernetes 集群。

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use sunmao_engine::clients::docker::{
    analyze_pipeline_images, build_offline_migration_script, local_docker_available,
    normalize_target_platform, parse_auth_mode, parse_runtime_adapter, parse_ssh_docker_host,
    probe_docker_version, probe_remote_ssh_runtime, pull_image_on_target, redact_docker_host,
    resolve_image, DockerAuthContext, DockerAuthMaterial, ImageAuthPolicy, ImageDependencyKind,
    ImageProfilePlan, ImagePullPolicy, PipelineImageAnalysisItem, ResolvedAuth, RuntimeAdapter,
};
use sunmao_engine::clients::kubernetes::KubeClient;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::handlers::registry_probe::{
    append_image_preflight_checks, append_registry_login_checks, cached_image_status_map,
    collect_preflight_images, fetch_env_registries_map, load_env_registry_plans_and_creds,
    load_explicit_cred_hosts, parse_and_validate_image_profile, specs_to_pipeline_inputs,
    sync_env_registries, validate_registry_bindings,
};
use crate::middleware::audit::log_audit;
use crate::middleware::auth::AuthUser;
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{
    CreateExecutionEnvironmentRequest, EnvDiagnosticCheck, EnvDiagnostics, EnvPipelineImageRef,
    EnvPipelineImagesResponse, EnvRegistryBindingInput, EnvRegistryBindingResponse,
    ExecutionCapabilitiesResponse, ExecutionEnvironmentResponse, PrepullImageItemResult,
    PrepullImagesRequest, PrepullImagesResponse, TestExecutionEnvironmentRequest,
    TestExecutionEnvironmentResponse, UpdateExecutionEnvironmentRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::ExecutionEnvironment;
use sunmao_shared::pipeline::{PipelineDef, PipelineImageDefaults};

#[derive(Debug, Deserialize)]
pub struct DeleteEnvQuery {
    #[serde(default)]
    pub force: bool,
}

const ENV_MODEL_COLS: &str = "id, name, kind, description, docker_host, auth_mode, runtime_adapter, detected_runtime, \
    credential_id, default_registry_credential_id, image_profile, k8s_namespace, enabled, is_default, \
    last_tested_at, last_test_ok, last_test_message, last_test_details, created_at, updated_at";

const ENV_SELECT_SQL: &str = "SELECT e.id, e.name, e.kind, e.description, e.docker_host, e.auth_mode, \
    e.runtime_adapter, e.detected_runtime, e.credential_id, c.name AS credential_name, \
    e.default_registry_credential_id, rc.name AS default_registry_credential_name, \
    e.image_profile, e.k8s_namespace, e.enabled, e.is_default, e.last_tested_at, e.last_test_ok, \
    e.last_test_message, e.last_test_details, e.created_at, e.updated_at \
    FROM execution_environments e \
    LEFT JOIN credentials c ON c.id = e.credential_id \
    LEFT JOIN credentials rc ON rc.id = e.default_registry_credential_id";

#[derive(sqlx::FromRow)]
struct EnvJoinRow {
    id: Uuid,
    name: String,
    kind: String,
    description: String,
    docker_host: Option<String>,
    auth_mode: String,
    runtime_adapter: String,
    detected_runtime: Option<String>,
    credential_id: Option<Uuid>,
    credential_name: Option<String>,
    default_registry_credential_id: Option<Uuid>,
    default_registry_credential_name: Option<String>,
    image_profile: serde_json::Value,
    k8s_namespace: Option<String>,
    enabled: bool,
    is_default: bool,
    last_tested_at: Option<chrono::DateTime<chrono::Utc>>,
    last_test_ok: Option<bool>,
    last_test_message: Option<String>,
    last_test_details: Option<serde_json::Value>,
    created_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
}

fn row_to_response(
    r: EnvJoinRow,
    registries: Vec<EnvRegistryBindingResponse>,
) -> ExecutionEnvironmentResponse {
    ExecutionEnvironmentResponse {
        id: r.id,
        name: r.name,
        kind: r.kind,
        description: r.description,
        docker_host: r.docker_host,
        auth_mode: r.auth_mode,
        runtime_adapter: r.runtime_adapter,
        detected_runtime: r.detected_runtime,
        credential_id: r.credential_id,
        credential_name: r.credential_name,
        default_registry_credential_id: r.default_registry_credential_id,
        default_registry_credential_name: r.default_registry_credential_name,
        registries,
        image_profile: r.image_profile,
        k8s_namespace: r.k8s_namespace,
        enabled: r.enabled,
        is_default: r.is_default,
        last_tested_at: r.last_tested_at,
        last_test_ok: r.last_test_ok,
        last_test_message: r.last_test_message,
        last_test_details: r.last_test_details,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

async fn validate_env_config(
    db: &sqlx::PgPool,
    kind: &str,
    docker_host: Option<&str>,
    auth_mode: &str,
    runtime_adapter: &str,
    credential_id: Option<Uuid>,
    k8s_namespace: Option<&str>,
) -> AppResult<(Option<String>, String, String, Option<Uuid>, Option<String>)> {
    let parsed_adapter = parse_runtime_adapter(runtime_adapter).map_err(AppError::Validation)?;
    match kind {
        "local_docker" => Ok((None, "none".to_string(), "auto".to_string(), None, None)),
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
            if mode != "ssh" && parsed_adapter.is_ssh_cli() {
                return Err(AppError::Validation(format!(
                    "执行通道 '{}' 仅适用于 SSH 认证模式",
                    parsed_adapter.as_str()
                )));
            }
            let cred_id = match mode.as_str() {
                "none" => None,
                "tls" => {
                    if !(host.starts_with("tcp://") || host.starts_with("https://")) {
                        return Err(AppError::Validation(
                            "TLS 模式需要 tcp:// 或 https:// 格式的 DOCKER_HOST".into(),
                        ));
                    }
                    let cid = credential_id.ok_or_else(|| {
                        AppError::Validation("TLS 认证模式必须关联具备 docker_tls 能力的凭证".into())
                    })?;
                    verify_credential_capability(db, cid, "docker_tls").await?;
                    Some(cid)
                }
                "ssh" => {
                    parse_ssh_docker_host(host).map_err(AppError::Validation)?;
                    let cid = credential_id.ok_or_else(|| {
                        AppError::Validation("SSH 认证模式必须关联具备 ssh 能力的凭证".into())
                    })?;
                    verify_credential_capability(db, cid, "ssh").await?;
                    Some(cid)
                }
                _ => unreachable!(),
            };
            Ok((
                Some(host.to_string()),
                mode,
                parsed_adapter.as_str().to_string(),
                cred_id,
                None,
            ))
        }
        "kubernetes" => {
            let cid = credential_id.ok_or_else(|| {
                AppError::Validation("kubernetes 执行环境必须关联具备 kubeconfig 能力的凭证".into())
            })?;
            verify_credential_capability(db, cid, "kubeconfig").await?;
            let ns = k8s_namespace
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Ok((None, "kubeconfig".to_string(), "auto".to_string(), Some(cid), ns))
        }
        _ => Err(AppError::Validation(
            "kind must be local_docker, remote_docker or kubernetes".into(),
        )),
    }
}

async fn verify_credential_capability(
    db: &sqlx::PgPool,
    cred_id: Uuid,
    required_capability: &str,
) -> AppResult<()> {
    let row: Option<(String, String, Vec<String>)> = sqlx::query_as(
        "SELECT c.cred_type, c.scope, ct.capabilities \
         FROM credentials c \
         JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await?;
    let Some((cred_type, scope, capabilities)) = row else {
        return Err(AppError::Validation(format!(
            "关联凭证 {cred_id} 不存在"
        )));
    };
    if scope != "global" {
        return Err(AppError::Forbidden(
            "执行环境只能绑定全局作用域（global）凭证".into(),
        ));
    }
    if !capabilities.iter().any(|cap| cap == required_capability) {
        return Err(AppError::Validation(format!(
            "凭证能力不匹配：要求具备 '{required_capability}' 能力，当前类型 '{cred_type}' 不支持"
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

    let env_ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut reg_map = fetch_env_registries_map(&state.db, &env_ids).await?;

    Ok(Json(
        rows.into_iter()
            .map(|r| {
                let regs = reg_map.remove(&r.id).unwrap_or_default();
                row_to_response(r, regs)
            })
            .collect(),
    ))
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
    let mut reg_map = fetch_env_registries_map(db, &[id]).await?;
    let regs = reg_map.remove(&id).unwrap_or_default();
    Ok(row_to_response(row, regs))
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

    let (docker_host, auth_mode, runtime_adapter, credential_id, k8s_namespace) =
        validate_env_config(
            &state.db,
            &req.kind,
            req.docker_host.as_deref(),
            &req.auth_mode,
            &req.runtime_adapter,
            req.credential_id,
            req.k8s_namespace.as_deref(),
        )
        .await?;

    let normalized_registries = validate_registry_bindings(
        &state.db,
        req.default_registry_credential_id,
        &req.registries,
    )
    .await?;
    let (image_profile, _) = parse_and_validate_image_profile(req.image_profile.as_ref())?;

    let mut tx = state.db.begin().await?;
    if req.is_default {
        clear_tier_default(&mut tx, &req.kind).await?;
    }
    let insert_sql = format!(
        "INSERT INTO execution_environments \
             (name, kind, description, docker_host, auth_mode, runtime_adapter, credential_id, \
              default_registry_credential_id, image_profile, k8s_namespace, enabled, is_default) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
         RETURNING {ENV_MODEL_COLS}"
    );
    let inserted: ExecutionEnvironment = sqlx::query_as(&insert_sql)
        .bind(name)
        .bind(&req.kind)
        .bind(req.description.trim())
        .bind(&docker_host)
        .bind(&auth_mode)
        .bind(&runtime_adapter)
        .bind(credential_id)
        .bind(req.default_registry_credential_id)
        .bind(&image_profile)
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

    if !normalized_registries.is_empty() {
        sync_env_registries(&mut tx, inserted.id, &normalized_registries).await?;
    }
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

#[allow(clippy::too_many_arguments)]
fn connection_config_changed(
    existing: &ExecutionEnvironment,
    new_kind: &str,
    docker_host: &Option<String>,
    auth_mode: &str,
    runtime_adapter: &str,
    credential_id: Option<Uuid>,
    default_registry_credential_id: Option<Uuid>,
    image_profile: &serde_json::Value,
    registries_changed: bool,
    k8s_namespace: &Option<String>,
) -> bool {
    existing.kind != new_kind
        || existing.docker_host != *docker_host
        || existing.auth_mode != auth_mode
        || existing.runtime_adapter != runtime_adapter
        || existing.credential_id != credential_id
        || existing.default_registry_credential_id != default_registry_credential_id
        || existing.image_profile != *image_profile
        || registries_changed
        || existing.k8s_namespace != *k8s_namespace
}

/// PUT /api/execution-environments/{id}
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateExecutionEnvironmentRequest>,
) -> AppResult<Json<ExecutionEnvironmentResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.manage")?;

    let select_sql = format!(
        "SELECT {ENV_MODEL_COLS} FROM execution_environments WHERE id = $1"
    );
    let existing: ExecutionEnvironment = sqlx::query_as(&select_sql)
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
    let new_kind = req.kind.unwrap_or_else(|| existing.kind.clone());
    let new_desc = req
        .description
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| existing.description.clone());
    let new_host_in = req.docker_host.or_else(|| existing.docker_host.clone());
    let new_auth_mode_in = req.auth_mode.unwrap_or_else(|| existing.auth_mode.clone());
    let new_adapter_in = req
        .runtime_adapter
        .unwrap_or_else(|| existing.runtime_adapter.clone());
    let new_cred_in = req.credential_id.or(existing.credential_id);
    let new_default_reg_id = if req.clear_default_registry {
        None
    } else {
        req.default_registry_credential_id
            .or(existing.default_registry_credential_id)
    };
    let (new_image_profile, _) = if let Some(ref raw_prof) = req.image_profile {
        parse_and_validate_image_profile(Some(raw_prof))?
    } else {
        parse_and_validate_image_profile(Some(&existing.image_profile))?
    };
    let new_ns_in = req.k8s_namespace.or_else(|| existing.k8s_namespace.clone());
    let new_enabled = req.enabled.unwrap_or(existing.enabled);
    let new_is_default = req.is_default.unwrap_or(existing.is_default);

    let (docker_host, auth_mode, runtime_adapter, credential_id, k8s_namespace) =
        validate_env_config(
            &state.db,
            &new_kind,
            new_host_in.as_deref(),
            &new_auth_mode_in,
            &new_adapter_in,
            new_cred_in,
            new_ns_in.as_deref(),
        )
        .await?;

    let normalized_registries = if let Some(ref regs) = req.registries {
        Some(validate_registry_bindings(&state.db, new_default_reg_id, regs).await?)
    } else {
        validate_registry_bindings(&state.db, new_default_reg_id, &[]).await?;
        None
    };

    let registries_changed = normalized_registries.is_some();

    let reset_probe = connection_config_changed(
        &existing,
        &new_kind,
        &docker_host,
        &auth_mode,
        &runtime_adapter,
        credential_id,
        new_default_reg_id,
        &new_image_profile,
        registries_changed,
        &k8s_namespace,
    );

    let mut tx = state.db.begin().await?;
    if new_is_default {
        clear_tier_default(&mut tx, &new_kind).await?;
    }
    let update_sql = if reset_probe {
        "UPDATE execution_environments \
         SET name = $2, kind = $3, description = $4, docker_host = $5, auth_mode = $6, \
             runtime_adapter = $7, credential_id = $8, default_registry_credential_id = $9, \
             image_profile = $10, k8s_namespace = $11, enabled = $12, is_default = $13, \
             detected_runtime = NULL, last_tested_at = NULL, last_test_ok = NULL, \
             last_test_message = NULL, last_test_details = NULL, updated_at = now() \
         WHERE id = $1"
    } else {
        "UPDATE execution_environments \
         SET name = $2, kind = $3, description = $4, docker_host = $5, auth_mode = $6, \
             runtime_adapter = $7, credential_id = $8, default_registry_credential_id = $9, \
             image_profile = $10, k8s_namespace = $11, enabled = $12, is_default = $13, updated_at = now() \
         WHERE id = $1"
    };
    sqlx::query(update_sql)
        .bind(id)
        .bind(&new_name)
        .bind(&new_kind)
        .bind(&new_desc)
        .bind(&docker_host)
        .bind(&auth_mode)
        .bind(&runtime_adapter)
        .bind(credential_id)
        .bind(new_default_reg_id)
        .bind(&new_image_profile)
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

    if let Some(ref regs) = normalized_registries {
        sync_env_registries(&mut tx, id, regs).await?;
    }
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

fn simple_diagnostics(
    ok: bool,
    key: &str,
    label: &str,
    detail: &str,
    detected_runtime: Option<String>,
    adapter: Option<&str>,
    target_platform: Option<String>,
) -> EnvDiagnostics {
    EnvDiagnostics {
        remote_user: None,
        remote_groups: vec![],
        target_platform,
        detected_runtime,
        recommended_adapter: adapter.map(str::to_string),
        effective_adapter: if ok { adapter.map(str::to_string) } else { None },
        checks: vec![EnvDiagnosticCheck {
            key: key.to_string(),
            label: label.to_string(),
            status: if ok { "ok" } else { "fail" }.to_string(),
            detail: detail.to_string(),
        }],
        image_checks: vec![],
        fix_commands: vec![],
    }
}

async fn run_connectivity_probe_with_auth(
    state: &AppState,
    kind: &str,
    docker_host: Option<&str>,
    auth_mode: &str,
    runtime_adapter: &str,
    credential_id: Option<Uuid>,
    k8s_namespace: Option<&str>,
) -> AppResult<(
    TestExecutionEnvironmentResponse,
    Option<String>,
    Option<DockerAuthContext>,
    String,
)> {
    let (host, mode, adapter_norm, cred_id, k8s_ns) = validate_env_config(
        &state.db,
        kind,
        docker_host,
        auth_mode,
        runtime_adapter,
        credential_id,
        k8s_namespace,
    )
    .await?;
    let requested_adapter = parse_runtime_adapter(&adapter_norm).unwrap_or(RuntimeAdapter::Auto);

    match kind {
        "local_docker" => {
            let auth_ctx = DockerAuthContext::from_material(DockerAuthMaterial::LocalConfig).ok();
            let platform = Some(normalize_target_platform(std::env::consts::ARCH));
            let res = match probe_docker_version(None, auth_ctx.as_ref()).await {
                Ok(ver) => {
                    let msg = format!("本机 Docker 连接成功 (Server {ver})");
                    TestExecutionEnvironmentResponse {
                        ok: true,
                        message: msg.clone(),
                        version: Some(ver.clone()),
                        diagnostics: Some(simple_diagnostics(
                            true,
                            "docker",
                            "本地 Docker",
                            &msg,
                            Some(format!("docker {ver}")),
                            Some("docker_socket"),
                            platform,
                        )),
                    }
                }
                Err(err) => {
                    let msg = format!("本机 Docker 不可用：{err}");
                    TestExecutionEnvironmentResponse {
                        ok: false,
                        message: msg.clone(),
                        version: None,
                        diagnostics: Some(simple_diagnostics(
                            false,
                            "docker",
                            "本地 Docker",
                            &msg,
                            None,
                            None,
                            platform,
                        )),
                    }
                }
            };
            Ok((res, None, auth_ctx, "docker_socket".to_string()))
        }
        "remote_docker" => {
            let auth_ctx = if mode == "none" {
                DockerAuthContext::from_material(DockerAuthMaterial::LocalConfig).ok()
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
                            let msg = "TLS 凭证缺少 ca_cert / client_cert / client_key".to_string();
                            return Ok((
                                TestExecutionEnvironmentResponse {
                                    ok: false,
                                    message: msg.clone(),
                                    version: None,
                                    diagnostics: Some(simple_diagnostics(
                                        false,
                                        "credential",
                                        "TLS 凭证",
                                        &msg,
                                        None,
                                        None,
                                        None,
                                    )),
                                },
                                host,
                                None,
                                adapter_norm,
                            ));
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
                            let msg = "SSH 凭证缺少 private_key".to_string();
                            return Ok((
                                TestExecutionEnvironmentResponse {
                                    ok: false,
                                    message: msg.clone(),
                                    version: None,
                                    diagnostics: Some(simple_diagnostics(
                                        false,
                                        "credential",
                                        "SSH 凭证",
                                        &msg,
                                        None,
                                        None,
                                        None,
                                    )),
                                },
                                host,
                                None,
                                adapter_norm,
                            ));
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
            let host_str = host.as_deref().unwrap_or_default().to_string();
            if mode == "ssh" {
                let outcome =
                    probe_remote_ssh_runtime(&host_str, auth_ctx.as_ref(), requested_adapter).await;
                let effective = outcome
                    .diagnostics
                    .effective_adapter
                    .clone()
                    .unwrap_or_else(|| adapter_norm.clone());
                let res = TestExecutionEnvironmentResponse {
                    ok: outcome.ok,
                    message: outcome.message,
                    version: outcome.version,
                    diagnostics: Some(outcome.diagnostics),
                };
                return Ok((res, host, auth_ctx, effective));
            }
            let res = match probe_docker_version(Some(&host_str), auth_ctx.as_ref()).await {
                Ok(ver) => {
                    let msg = format!(
                        "远程 Docker ({}) 连接成功 (Server {ver})",
                        redact_docker_host(&host_str)
                    );
                    TestExecutionEnvironmentResponse {
                        ok: true,
                        message: msg.clone(),
                        version: Some(ver.clone()),
                        diagnostics: Some(simple_diagnostics(
                            true,
                            "docker",
                            "远程 Docker (Socket)",
                            &msg,
                            Some(format!("docker {ver}")),
                            Some("docker_socket"),
                            None,
                        )),
                    }
                }
                Err(err) => {
                    let msg = format!(
                        "远程 Docker ({}) 连接失败：{err}",
                        redact_docker_host(&host_str)
                    );
                    TestExecutionEnvironmentResponse {
                        ok: false,
                        message: msg.clone(),
                        version: None,
                        diagnostics: Some(simple_diagnostics(
                            false,
                            "docker",
                            "远程 Docker (Socket)",
                            &msg,
                            None,
                            Some("docker_socket"),
                            None,
                        )),
                    }
                }
            };
            Ok((res, host, auth_ctx, "docker_socket".to_string()))
        }
        "kubernetes" => {
            let cid = cred_id.expect("validated kubeconfig credential_id");
            let data = load_decrypted_credential_data(&state.db, cid).await?;
            let kubeconfig = data["content"]
                .as_str()
                .or_else(|| data["kubeconfig"].as_str())
                .unwrap_or_default();
            if kubeconfig.trim().is_empty() {
                let msg = "Kubeconfig 凭证内容为空".to_string();
                return Ok((
                    TestExecutionEnvironmentResponse {
                        ok: false,
                        message: msg.clone(),
                        version: None,
                        diagnostics: Some(simple_diagnostics(
                            false,
                            "kubernetes",
                            "Kubeconfig 凭证",
                            &msg,
                            None,
                            None,
                            None,
                        )),
                    },
                    None,
                    None,
                    adapter_norm,
                ));
            }
            let client = match KubeClient::from_kubeconfig_yaml(kubeconfig).await {
                Ok(c) => c,
                Err(e) => {
                    let msg = format!("Kubeconfig 解析失败：{e}");
                    return Ok((
                        TestExecutionEnvironmentResponse {
                            ok: false,
                            message: msg.clone(),
                            version: None,
                            diagnostics: Some(simple_diagnostics(
                                false,
                                "kubernetes",
                                "Kubernetes 连通性",
                                &msg,
                                None,
                                None,
                                None,
                            )),
                        },
                        None,
                        None,
                        adapter_norm,
                    ));
                }
            };
            let ns = k8s_ns.as_deref().unwrap_or("default");
            let res = match client.probe_connectivity(ns).await {
                Ok(ver_str) => {
                    let msg = format!("Kubernetes 连接成功 ({ver_str}，命名空间 {ns} 可访问)");
                    TestExecutionEnvironmentResponse {
                        ok: true,
                        message: msg.clone(),
                        version: Some(ver_str.clone()),
                        diagnostics: Some(simple_diagnostics(
                            true,
                            "kubernetes",
                            "Kubernetes 连通性",
                            &msg,
                            Some(format!("kubernetes {ver_str}")),
                            None,
                            None,
                        )),
                    }
                }
                Err(msg) => TestExecutionEnvironmentResponse {
                    ok: false,
                    message: msg.clone(),
                    version: None,
                    diagnostics: Some(simple_diagnostics(
                        false,
                        "kubernetes",
                        "Kubernetes 连通性",
                        &msg,
                        None,
                        None,
                        None,
                    )),
                },
            };
            Ok((res, None, None, adapter_norm))
        }
        _ => unreachable!(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_full_probe(
    state: &AppState,
    kind: &str,
    docker_host: Option<&str>,
    auth_mode: &str,
    runtime_adapter: &str,
    credential_id: Option<Uuid>,
    k8s_namespace: Option<&str>,
    default_registry_credential_id: Option<Uuid>,
    registries: &[EnvRegistryBindingInput],
    profile: &ImageProfilePlan,
) -> AppResult<(
    TestExecutionEnvironmentResponse,
    Option<String>,
    Option<DockerAuthContext>,
    String,
)> {
    let (mut result, host_opt, auth_ctx, effective_adapter) = run_connectivity_probe_with_auth(
        state,
        kind,
        docker_host,
        auth_mode,
        runtime_adapter,
        credential_id,
        k8s_namespace,
    )
    .await?;

    let reg_ids: Vec<Uuid> = registries.iter().map(|r| r.credential_id).collect();
    append_registry_login_checks(
        &state.db,
        &mut result,
        default_registry_credential_id,
        &reg_ids,
    )
    .await;

    append_image_preflight_checks(
        &state.db,
        &mut result,
        kind,
        host_opt.as_deref(),
        auth_ctx.as_ref(),
        &effective_adapter,
        default_registry_credential_id,
        registries,
        profile,
    )
    .await;

    Ok((result, host_opt, auth_ctx, effective_adapter))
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

    let normalized_regs = validate_registry_bindings(
        &state.db,
        req.default_registry_credential_id,
        &req.registries,
    )
    .await?;
    let (_, profile_plan) = parse_and_validate_image_profile(req.image_profile.as_ref())?;

    let (result, _host, _auth, _adapter) = execute_full_probe(
        &state,
        &req.kind,
        req.docker_host.as_deref(),
        &req.auth_mode,
        &req.runtime_adapter,
        req.credential_id,
        req.k8s_namespace.as_deref(),
        req.default_registry_credential_id,
        &normalized_regs,
        &profile_plan,
    )
    .await?;

    Ok(Json(result))
}

async fn run_and_persist_existing_probe(
    state: &AppState,
    existing: &ExecutionEnvironment,
    registries: &[EnvRegistryBindingInput],
    profile_plan: &ImageProfilePlan,
) -> AppResult<TestExecutionEnvironmentResponse> {
    let (result, _host, _auth, _adapter) = execute_full_probe(
        state,
        &existing.kind,
        existing.docker_host.as_deref(),
        &existing.auth_mode,
        &existing.runtime_adapter,
        existing.credential_id,
        existing.k8s_namespace.as_deref(),
        existing.default_registry_credential_id,
        registries,
        profile_plan,
    )
    .await?;

    let detected_runtime = result
        .diagnostics
        .as_ref()
        .and_then(|d| d.detected_runtime.clone());
    let details_json = result
        .diagnostics
        .as_ref()
        .and_then(|d| serde_json::to_value(d).ok());

    sqlx::query(
        "UPDATE execution_environments \
         SET last_tested_at = now(), last_test_ok = $2, last_test_message = $3, \
             detected_runtime = COALESCE($4, detected_runtime), last_test_details = $5, updated_at = now() \
         WHERE id = $1",
    )
    .bind(existing.id)
    .bind(result.ok)
    .bind(&result.message)
    .bind(&detected_runtime)
    .bind(&details_json)
    .execute(&state.db)
    .await?;

    Ok(result)
}

async fn load_existing_reg_inputs(
    db: &sqlx::PgPool,
    env_id: Uuid,
) -> AppResult<Vec<EnvRegistryBindingInput>> {
    let reg_map = fetch_env_registries_map(db, &[env_id]).await?;
    Ok(reg_map
        .get(&env_id)
        .map(|items| {
            items
                .iter()
                .map(|i| EnvRegistryBindingInput {
                    credential_id: i.credential_id,
                    repo_prefix: i.repo_prefix.clone(),
                    priority: i.priority,
                })
                .collect()
        })
        .unwrap_or_default())
}

/// POST /api/execution-environments/{id}/test
pub async fn test_existing(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<TestExecutionEnvironmentResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.manage")?;

    let select_sql = format!(
        "SELECT {ENV_MODEL_COLS} FROM execution_environments WHERE id = $1"
    );
    let existing: ExecutionEnvironment = sqlx::query_as(&select_sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("execution environment {id} not found")))?;

    let registries = load_existing_reg_inputs(&state.db, id).await?;
    let (_, profile_plan) = parse_and_validate_image_profile(Some(&existing.image_profile))?;
    let result = run_and_persist_existing_probe(&state, &existing, &registries, &profile_plan).await?;
    Ok(Json(result))
}

fn validate_prepull_preconditions(kind: &str, profile: &ImageProfilePlan) -> AppResult<()> {
    if kind != "local_docker" && kind != "remote_docker" {
        return Err(AppError::Validation(format!(
            "仅 local_docker / remote_docker 执行环境支持宿主机预拉取镜像（当前类型: {kind}）"
        )));
    }
    if profile.pull_policy == ImagePullPolicy::Never
        || profile.image_auth_policy == ImageAuthPolicy::LocalOnly
    {
        return Err(AppError::Validation(
            "当前环境处于离线策略（pull_policy=never 或 image_auth_policy=local_only），禁止在线预拉取".to_string(),
        ));
    }
    Ok(())
}

fn resolve_prepull_targets(
    requested: &[String],
    last_test_details: Option<&serde_json::Value>,
    profile: &ImageProfilePlan,
) -> AppResult<Vec<String>> {
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    if !requested.is_empty() {
        for raw in requested {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                targets.push(trimmed.to_string());
            }
        }
    } else if let Some(diag_val) = last_test_details {
        if let Ok(diag) = serde_json::from_value::<EnvDiagnostics>(diag_val.clone()) {
            if !diag.image_checks.is_empty() {
                for chk in diag.image_checks {
                    if chk.status != "READY" && chk.status != "SKIPPED" {
                        let trimmed = chk.image.trim();
                        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                            targets.push(trimmed.to_string());
                        }
                    }
                }
                if targets.is_empty() {
                    return Err(AppError::Validation(
                        "当前环境所有预检镜像均已就绪或已跳过，无需预拉取".to_string(),
                    ));
                }
            }
        }
    }

    if targets.is_empty() && requested.is_empty() {
        for raw in collect_preflight_images(profile) {
            if seen.insert(raw.clone()) {
                targets.push(raw);
            }
        }
    }

    if targets.is_empty() {
        return Err(AppError::Validation(
            "未指定要预拉取的镜像，且当前环境未配置预检清单或工具镜像".to_string(),
        ));
    }
    if targets.len() > 10 {
        return Err(AppError::Validation(format!(
            "单次最多预拉取 10 个镜像（当前 {} 个），请分批执行",
            targets.len()
        )));
    }
    Ok(targets)
}

/// POST /api/execution-environments/{id}/prepull
pub async fn prepull_images(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Json(req): Json<PrepullImagesRequest>,
) -> AppResult<Json<PrepullImagesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.manage")?;

    let select_sql = format!(
        "SELECT {ENV_MODEL_COLS} FROM execution_environments WHERE id = $1"
    );
    let existing: ExecutionEnvironment = sqlx::query_as(&select_sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("execution environment {id} not found")))?;

    let (_, profile_plan) = parse_and_validate_image_profile(Some(&existing.image_profile))?;
    validate_prepull_preconditions(&existing.kind, &profile_plan)?;
    let targets = resolve_prepull_targets(
        &req.images,
        existing.last_test_details.as_ref(),
        &profile_plan,
    )?;

    let registries = load_existing_reg_inputs(&state.db, id).await?;
    let (binding_plans, cred_map) = load_env_registry_plans_and_creds(
        &state.db,
        existing.default_registry_credential_id,
        &registries,
    )
    .await?;

    let (probe_res, host_opt, auth_ctx, effective_adapter) = run_connectivity_probe_with_auth(
        &state,
        &existing.kind,
        existing.docker_host.as_deref(),
        &existing.auth_mode,
        &existing.runtime_adapter,
        existing.credential_id,
        existing.k8s_namespace.as_deref(),
    )
    .await?;

    if !probe_res.ok {
        return Err(AppError::Validation(format!(
            "宿主机连通性未就绪，无法执行预拉取：{}",
            probe_res.message
        )));
    }

    let auth_mode_enum = parse_auth_mode(&existing.auth_mode).unwrap_or(sunmao_engine::clients::docker::DockerAuthMode::None);
    let configured_adapter = parse_runtime_adapter(&existing.runtime_adapter).unwrap_or(RuntimeAdapter::Auto);
    let recommended_adapter = parse_runtime_adapter(&effective_adapter)
        .ok()
        .filter(|a| *a != RuntimeAdapter::Auto);
    let adapter_enum = RuntimeAdapter::resolve_effective(configured_adapter, recommended_adapter, auth_mode_enum);

    let mut results = Vec::with_capacity(targets.len());
    for raw_image in targets {
        let resolved = match resolve_image(&raw_image, None, None, &profile_plan, &binding_plans) {
            Ok(r) => r,
            Err(err) => {
                results.push(PrepullImageItemResult {
                    image: raw_image.clone(),
                    resolved_image: raw_image,
                    ok: false,
                    message: err,
                });
                continue;
            }
        };

        let matched_cred = match &resolved.auth {
            ResolvedAuth::EnvBinding {
                credential_id,
                is_anonymous: false,
                ..
            } => cred_map.get(credential_id),
            _ => None,
        };
        let reg_auth = matched_cred
            .filter(|c| !c.username.is_empty() && !c.password.is_empty())
            .map(|c| (c.registry.as_str(), c.username.as_str(), c.password.as_str()));

        match pull_image_on_target(
            host_opt.as_deref(),
            auth_ctx.as_ref(),
            adapter_enum,
            &resolved.effective_image,
            reg_auth,
        )
        .await
        {
            Ok(msg) => results.push(PrepullImageItemResult {
                image: resolved.original_image,
                resolved_image: resolved.effective_image,
                ok: true,
                message: msg,
            }),
            Err(err) => results.push(PrepullImageItemResult {
                image: resolved.original_image,
                resolved_image: resolved.effective_image,
                ok: false,
                message: err,
            }),
        }
    }

    drop(auth_ctx);
    let refreshed = run_and_persist_existing_probe(&state, &existing, &registries, &profile_plan).await?;

    let ok_count = results.iter().filter(|r| r.ok).count();
    let total = results.len();
    let all_ok = ok_count == total;
    let message = if all_ok {
        format!("预拉取完成：{ok_count}/{total} 个镜像已就绪")
    } else {
        format!("部分镜像预拉取失败：{ok_count}/{total} 成功")
    };

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "prepull_execution_environment_images",
        "execution_environment",
        Some(&id.to_string()),
        &actor,
    )
    .await;

    Ok(Json(PrepullImagesResponse {
        ok: all_ok,
        message,
        results,
        diagnostics: refreshed.diagnostics,
    }))
}

fn aggregate_env_pipeline_images(
    per_pipeline_items: Vec<(String, Vec<PipelineImageAnalysisItem>)>,
    profile: &ImageProfilePlan,
    cached_status_map: &std::collections::HashMap<String, String>,
    target_platform: Option<&str>,
    effective_adapter: &str,
) -> (
    Vec<EnvPipelineImageRef>,
    Vec<EnvPipelineImageRef>,
    String,
    String,
) {
    let is_offline = profile.pull_policy == ImagePullPolicy::Never
        || profile.image_auth_policy == ImageAuthPolicy::LocalOnly;
    let mut static_map: BTreeMap<String, EnvPipelineImageRef> = BTreeMap::new();
    let mut dynamic_map: BTreeMap<String, EnvPipelineImageRef> = BTreeMap::new();

    for (pipeline_name, items) in per_pipeline_items {
        for item in items {
            let preferred_image = if is_offline {
                item.original_image.clone()
            } else {
                item.resolved_image.clone()
            };
            let key = format!("{preferred_image}|{}", item.resolved_image);
            let target_map = match item.dependency_kind {
                ImageDependencyKind::StaticDependency => &mut static_map,
                ImageDependencyKind::DynamicArtifact => &mut dynamic_map,
            };
            let entry = target_map.entry(key).or_insert_with(|| EnvPipelineImageRef {
                image: preferred_image,
                resolved_image: item.resolved_image.clone(),
                dependency_kind: item.dependency_kind.as_str().to_string(),
                credential_name: item.credential_name.clone(),
                pipelines: vec![],
                steps: vec![],
                cached_status: cached_status_map
                    .get(&item.resolved_image)
                    .or_else(|| cached_status_map.get(&item.original_image))
                    .cloned(),
            });
            if !entry.pipelines.iter().any(|p| p == &pipeline_name) {
                entry.pipelines.push(pipeline_name.clone());
            }
            let step_ref = format!("{pipeline_name}/{}", item.step_name);
            if !entry.steps.iter().any(|s| s == &step_ref) {
                entry.steps.push(step_ref);
            }
            if entry.credential_name.is_none() {
                entry.credential_name = item.credential_name;
            }
        }
    }

    let static_images: Vec<EnvPipelineImageRef> = static_map.into_values().collect();
    let dynamic_artifacts: Vec<EnvPipelineImageRef> = dynamic_map.into_values().collect();

    let mut script_targets: Vec<String> = static_images
        .iter()
        .map(|s| s.image.clone())
        .collect();
    for raw in &profile.required_images {
        let t = raw.trim();
        if !t.is_empty() && !t.contains("${") {
            let resolved_str = resolve_image(t, None, None, profile, &[])
                .map(|r| if is_offline { r.original_image } else { r.effective_image })
                .unwrap_or_else(|_| t.to_string());
            if !script_targets.iter().any(|x| x == &resolved_str) {
                script_targets.push(resolved_str);
            }
        }
    }

    let (export_script, import_script) = build_offline_migration_script(
        &script_targets,
        target_platform,
        Some(effective_adapter),
    );
    (static_images, dynamic_artifacts, export_script, import_script)
}

/// GET /api/execution-environments/{id}/pipeline-images
/// 汇总所有引用该执行环境的项目流水线静态依赖镜像，并按目标机架构生成批量离线迁移脚本
pub async fn pipeline_images(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<EnvPipelineImagesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "environment.read")?;

    let select_sql = format!(
        "SELECT {ENV_MODEL_COLS} FROM execution_environments WHERE id = $1"
    );
    let existing: ExecutionEnvironment = sqlx::query_as(&select_sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("execution environment {id} not found")))?;

    let (_, profile_plan) = parse_and_validate_image_profile(Some(&existing.image_profile))?;
    let registries = load_existing_reg_inputs(&state.db, id).await?;
    let (binding_plans, _) = load_env_registry_plans_and_creds(
        &state.db,
        existing.default_registry_credential_id,
        &registries,
    )
    .await?;

    let (target_platform, cached_adapter, cached_status_map) =
        cached_image_status_map(existing.last_test_details.as_ref());
    let platform = target_platform.or_else(|| {
        if existing.kind == "local_docker" {
            Some(normalize_target_platform(std::env::consts::ARCH))
        } else {
            None
        }
    });
    let effective_adapter = cached_adapter.unwrap_or_else(|| existing.runtime_adapter.clone());

    let include_default = existing.is_default && existing.enabled;
    let pipeline_rows: Vec<(String, Uuid, serde_json::Value)> = sqlx::query_as(
        "SELECT name, project_id, definition FROM pipelines \
         WHERE definition->>'environment' = $1 \
            OR ($2 AND (definition->>'environment' IS NULL OR btrim(definition->>'environment') = '')) \
         ORDER BY name ASC",
    )
    .bind(&existing.name)
    .bind(include_default)
    .fetch_all(&state.db)
    .await?;

    let defaults = PipelineImageDefaults::from(&state.config_manager.current().executor);
    let mut per_pipeline_items = Vec::new();
    for (p_name, p_project_id, def_val) in &pipeline_rows {
        let Ok(def) = PipelineDef::from_json(def_val) else {
            continue;
        };
        let specs = def.referenced_image_specs(&defaults);
        let (explicit_hosts, _) =
            load_explicit_cred_hosts(&state.db, Some(*p_project_id), &specs).await?;
        let inputs = specs_to_pipeline_inputs(specs, &explicit_hosts);
        let analyzed = analyze_pipeline_images(&inputs, &profile_plan, &binding_plans, false);
        per_pipeline_items.push((p_name.clone(), analyzed));
    }

    let (static_images, dynamic_artifacts, offline_export_script, offline_import_script) =
        aggregate_env_pipeline_images(
            per_pipeline_items,
            &profile_plan,
            &cached_status_map,
            platform.as_deref(),
            &effective_adapter,
        );

    Ok(Json(EnvPipelineImagesResponse {
        environment_id: existing.id,
        environment_name: existing.name,
        kind: existing.kind,
        target_platform: platform,
        runtime_adapter: effective_adapter,
        pipeline_count: pipeline_rows.len(),
        static_images,
        dynamic_artifacts,
        offline_export_script,
        offline_import_script,
    }))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_environment_runtime_adapter_and_ssh_host_validation() {
        assert_eq!(parse_runtime_adapter("auto").unwrap(), RuntimeAdapter::Auto);
        assert_eq!(
            parse_runtime_adapter("ssh_cli_podman").unwrap(),
            RuntimeAdapter::SshCliPodman
        );
        assert!(parse_runtime_adapter("bash -c id").is_err());
        assert!(parse_ssh_docker_host("ssh://root@10.240.125.113").is_ok());
        assert!(parse_ssh_docker_host("ssh://-oProxyCommand=id@10.0.0.1").is_err());
    }

    #[test]
    fn test_connection_config_changed_detects_only_connection_edits() {
        let now = chrono::Utc::now();
        let cred_a = Uuid::new_v4();
        let cred_b = Uuid::new_v4();
        let reg_a = Uuid::new_v4();
        let existing = ExecutionEnvironment {
            id: Uuid::new_v4(),
            name: "edge-docker".to_string(),
            kind: "remote_docker".to_string(),
            description: "desc".to_string(),
            docker_host: Some("ssh://root@10.0.0.2".to_string()),
            auth_mode: "ssh".to_string(),
            runtime_adapter: "auto".to_string(),
            detected_runtime: Some("podman 4.9.3".to_string()),
            credential_id: Some(cred_a),
            default_registry_credential_id: Some(reg_a),
            image_profile: serde_json::json!({}),
            k8s_namespace: None,
            enabled: true,
            is_default: false,
            last_tested_at: Some(now),
            last_test_ok: Some(true),
            last_test_message: Some("ok".to_string()),
            last_test_details: None,
            created_at: now,
            updated_at: now,
        };
        let empty_profile = serde_json::json!({});

        // Metadata-only changes must keep cached probe diagnostics
        assert!(!connection_config_changed(
            &existing,
            "remote_docker",
            &Some("ssh://root@10.0.0.2".to_string()),
            "ssh",
            "auto",
            Some(cred_a),
            Some(reg_a),
            &empty_profile,
            false,
            &None,
        ));

        // Any connection or registry/profile change must invalidate cached probe diagnostics
        assert!(connection_config_changed(
            &existing,
            "kubernetes",
            &Some("ssh://root@10.0.0.2".to_string()),
            "ssh",
            "auto",
            Some(cred_a),
            Some(reg_a),
            &empty_profile,
            false,
            &None,
        ));
        assert!(connection_config_changed(
            &existing,
            "remote_docker",
            &Some("ssh://ops@10.0.0.2".to_string()),
            "ssh",
            "auto",
            Some(cred_a),
            Some(reg_a),
            &empty_profile,
            false,
            &None,
        ));
        assert!(connection_config_changed(
            &existing,
            "remote_docker",
            &Some("ssh://root@10.0.0.2".to_string()),
            "tls",
            "auto",
            Some(cred_a),
            Some(reg_a),
            &empty_profile,
            false,
            &None,
        ));
        assert!(connection_config_changed(
            &existing,
            "remote_docker",
            &Some("ssh://root@10.0.0.2".to_string()),
            "ssh",
            "ssh_cli_podman",
            Some(cred_a),
            Some(reg_a),
            &empty_profile,
            false,
            &None,
        ));
        assert!(connection_config_changed(
            &existing,
            "remote_docker",
            &Some("ssh://root@10.0.0.2".to_string()),
            "ssh",
            "auto",
            Some(cred_b),
            Some(reg_a),
            &empty_profile,
            false,
            &None,
        ));
        assert!(connection_config_changed(
            &existing,
            "remote_docker",
            &Some("ssh://root@10.0.0.2".to_string()),
            "ssh",
            "auto",
            Some(cred_a),
            None,
            &empty_profile,
            false,
            &None,
        ));
        assert!(connection_config_changed(
            &existing,
            "remote_docker",
            &Some("ssh://root@10.0.0.2".to_string()),
            "ssh",
            "auto",
            Some(cred_a),
            Some(reg_a),
            &empty_profile,
            true,
            &None,
        ));
        assert!(connection_config_changed(
            &existing,
            "remote_docker",
            &Some("ssh://root@10.0.0.2".to_string()),
            "ssh",
            "auto",
            Some(cred_a),
            Some(reg_a),
            &empty_profile,
            false,
            &Some("prod".to_string()),
        ));
    }

    #[test]
    fn test_validate_prepull_preconditions_blocks_k8s_host_and_offline() {
        let online = ImageProfilePlan::default();
        assert!(validate_prepull_preconditions("local_docker", &online).is_ok());
        assert!(validate_prepull_preconditions("remote_docker", &online).is_ok());
        assert!(validate_prepull_preconditions("kubernetes", &online).is_err());
        assert!(validate_prepull_preconditions("host", &online).is_err());

        let offline_pull = ImageProfilePlan {
            pull_policy: ImagePullPolicy::Never,
            ..Default::default()
        };
        assert!(validate_prepull_preconditions("remote_docker", &offline_pull).is_err());

        let offline_auth = ImageProfilePlan {
            image_auth_policy: ImageAuthPolicy::LocalOnly,
            ..Default::default()
        };
        assert!(validate_prepull_preconditions("local_docker", &offline_auth).is_err());
    }

    #[test]
    fn test_resolve_prepull_targets_uses_non_ready_diagnostics_and_caps_at_ten() {
        let profile = ImageProfilePlan {
            git_clone_image: Some("harbor.corp/ci/git:v1".to_string()),
            required_images: vec!["nginx:alpine".to_string(), "redis:7".to_string()],
            ..Default::default()
        };
        let diag = serde_json::json!({
            "remote_user": "root",
            "image_checks": [
                {
                    "image": "nginx:alpine",
                    "resolved_image": "harbor.corp/cache/nginx:alpine",
                    "status": "READY",
                    "detail": "ok",
                    "fix_commands": []
                },
                {
                    "image": "redis:7",
                    "resolved_image": "harbor.corp/cache/redis:7",
                    "status": "PULLABLE",
                    "detail": "pullable",
                    "fix_commands": []
                }
            ]
        });
        let targets = resolve_prepull_targets(&[], Some(&diag), &profile).expect("non-ready target");
        assert_eq!(targets, vec!["redis:7".to_string()]);

        let eleven: Vec<String> = (0..11).map(|i| format!("alpine:3.{i}")).collect();
        assert!(resolve_prepull_targets(&eleven, None, &profile).is_err());
    }

    #[test]
    fn test_aggregate_env_pipeline_images_merges_pipelines_and_builds_offline_scripts() {
        let mut profile = ImageProfilePlan::default();
        profile.required_images = vec!["harbor.corp/base/extra:1.0".to_string()];
        let mut cached = std::collections::HashMap::new();
        cached.insert("nginx:alpine".to_string(), "READY".to_string());

        let items = vec![
            (
                "pipe-a".to_string(),
                vec![
                    PipelineImageAnalysisItem {
                        step_name: "run-a".to_string(),
                        step_type: "container_deploy".to_string(),
                        role: "deploy".to_string(),
                        dependency_kind: ImageDependencyKind::StaticDependency,
                        original_image: "nginx:alpine".to_string(),
                        resolved_image: "nginx:alpine".to_string(),
                        registry_host: Some("docker.io".to_string()),
                        credential_name: None,
                        auth_source: Some("anonymous".to_string()),
                        pull_policy: "if_not_present".to_string(),
                        status: "OK".to_string(),
                        detail: "ok".to_string(),
                    },
                    PipelineImageAnalysisItem {
                        step_name: "build-a".to_string(),
                        step_type: "kaniko_build".to_string(),
                        role: "build_destination".to_string(),
                        dependency_kind: ImageDependencyKind::DynamicArtifact,
                        original_image: "harbor.corp/app:${TAG}".to_string(),
                        resolved_image: "harbor.corp/app:${TAG}".to_string(),
                        registry_host: Some("harbor.corp".to_string()),
                        credential_name: Some("harbor-cred".to_string()),
                        auth_source: Some("env_binding".to_string()),
                        pull_policy: "if_not_present".to_string(),
                        status: "OK".to_string(),
                        detail: "dynamic".to_string(),
                    },
                ],
            ),
            (
                "pipe-b".to_string(),
                vec![PipelineImageAnalysisItem {
                    step_name: "run-b".to_string(),
                    step_type: "container_deploy".to_string(),
                    role: "deploy".to_string(),
                    dependency_kind: ImageDependencyKind::StaticDependency,
                    original_image: "nginx:alpine".to_string(),
                    resolved_image: "nginx:alpine".to_string(),
                    registry_host: Some("docker.io".to_string()),
                    credential_name: None,
                    auth_source: Some("anonymous".to_string()),
                    pull_policy: "if_not_present".to_string(),
                    status: "OK".to_string(),
                    detail: "ok".to_string(),
                }],
            ),
        ];

        let (statics, dynamics, exp, imp) = aggregate_env_pipeline_images(
            items,
            &profile,
            &cached,
            Some("linux/arm64"),
            "ssh_cli_podman",
        );
        assert_eq!(statics.len(), 1);
        assert_eq!(statics[0].pipelines, vec!["pipe-a", "pipe-b"]);
        assert_eq!(statics[0].cached_status.as_deref(), Some("READY"));
        assert_eq!(dynamics.len(), 1);
        assert!(exp.contains("PLATFORM='linux/arm64'"));
        assert!(exp.contains("'nginx:alpine'"));
        assert!(exp.contains("'harbor.corp/base/extra:1.0'"));
        assert!(imp.contains("podman load -i"));
    }
}
