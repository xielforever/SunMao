//! 统一容器集群与算力节点 API (`/api/clusters`)
//!
//! 统一纳管 `in_cluster_kubernetes`（本集群一等公民）、`kubernetes`（外部集群）、`docker_host`（本地或远程 SSH/TLS Docker/Podman），
//! 支持双角色 `build_runner` / `deploy_target`、允许命名空间白名单、工作区后端（`local_hostpath` / `kube_pvc` / `object_store`）与镜像预检。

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
use sunmao_engine::workspace::{parse_workspace_mode, S3Client, S3ClientConfig, WorkspaceMode};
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
    AssetReferenceItem, AssetReferencesResponse, ClusterCapabilitiesResponse,
    ClusterRegistryBindingInput, ClusterRegistryBindingResponse, ContainerClusterResponse,
    CreateContainerClusterRequest, EnvDiagnosticCheck, EnvDiagnostics, EnvPipelineImageRef,
    EnvPipelineImagesResponse, PrepullImageItemResult, PrepullImagesRequest,
    PrepullImagesResponse, TestContainerClusterRequest, TestContainerClusterResponse,
    UpdateContainerClusterRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::ContainerCluster;
use sunmao_shared::pipeline::{PipelineDef, PipelineImageDefaults};

#[derive(Debug, Deserialize)]
pub struct DeleteClusterQuery {
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize)]
pub struct ClusterQuery {
    pub kind: Option<String>,
    pub role: Option<String>,
    pub env_tag: Option<String>,
    pub scope: Option<String>,
    pub project_id: Option<Uuid>,
    pub q: Option<String>,
}

const CLUSTER_MODEL_COLS: &str = "id, name, kind, description, docker_host, auth_mode, \
    credential_id, ssh_host_id, default_registry_id, roles, env_tag, labels, allowed_namespaces, \
    scope, project_id, workspace_mode, workspace_config, image_profile, k8s_namespace, enabled, \
    is_default, last_tested_at, last_test_ok, last_test_message, runtime_adapter, \
    detected_runtime, last_test_details, created_at, updated_at";

const CLUSTER_SELECT_SQL: &str = "SELECT cc.id, cc.name, cc.kind, cc.description, cc.docker_host, \
    cc.auth_mode, cc.runtime_adapter, cc.detected_runtime, cc.credential_id, \
    c.name AS credential_name, cc.ssh_host_id, sh.name AS ssh_host_name, \
    cc.default_registry_id, ar.name AS default_registry_name, cc.roles, cc.env_tag, cc.labels, \
    cc.allowed_namespaces, cc.scope, cc.project_id, p.name AS project_name, \
    cc.workspace_mode, cc.workspace_config, cc.image_profile, cc.k8s_namespace, \
    cc.enabled, cc.is_default, cc.last_tested_at, cc.last_test_ok, cc.last_test_message, \
    cc.last_test_details, cc.created_at, cc.updated_at \
    FROM container_clusters cc \
    LEFT JOIN credentials c ON c.id = cc.credential_id \
    LEFT JOIN ssh_hosts sh ON sh.id = cc.ssh_host_id \
    LEFT JOIN artifact_registries ar ON ar.id = cc.default_registry_id \
    LEFT JOIN projects p ON p.id = cc.project_id";

#[derive(sqlx::FromRow)]
struct ClusterJoinRow {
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
    ssh_host_id: Option<Uuid>,
    ssh_host_name: Option<String>,
    default_registry_id: Option<Uuid>,
    default_registry_name: Option<String>,
    roles: Vec<String>,
    env_tag: String,
    labels: serde_json::Value,
    allowed_namespaces: Vec<String>,
    scope: String,
    project_id: Option<Uuid>,
    project_name: Option<String>,
    workspace_mode: String,
    workspace_config: serde_json::Value,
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
    r: ClusterJoinRow,
    registries: Vec<ClusterRegistryBindingResponse>,
) -> ContainerClusterResponse {
    ContainerClusterResponse {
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
        ssh_host_id: r.ssh_host_id,
        ssh_host_name: r.ssh_host_name,
        default_registry_id: r.default_registry_id,
        default_registry_name: r.default_registry_name,
        registries,
        roles: r.roles,
        env_tag: r.env_tag,
        labels: r.labels,
        allowed_namespaces: r.allowed_namespaces,
        scope: r.scope,
        project_id: r.project_id,
        project_name: r.project_name,
        workspace_mode: r.workspace_mode,
        workspace_config: r.workspace_config,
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

/// 当 SunMao 运行在 Kubernetes 集群内时，幂等注册一条 `in_cluster_kubernetes` 一等公民记录。
pub async fn ensure_in_cluster_bootstrap(db: &sqlx::PgPool, build_namespace: &str) -> AppResult<()> {
    let existing: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM container_clusters WHERE kind = 'in_cluster_kubernetes' LIMIT 1",
    )
    .fetch_optional(db)
    .await?;
    if existing.is_some() {
        return Ok(());
    }

    let has_k8s_default: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM container_clusters \
         WHERE is_default AND kind IN ('kubernetes', 'in_cluster_kubernetes') AND 'build_runner' = ANY(roles))",
    )
    .fetch_one(db)
    .await?;

    let ns = if build_namespace.trim().is_empty() {
        "sunmao-builds"
    } else {
        build_namespace.trim()
    };

    let candidate_name = {
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM container_clusters WHERE name = 'in-cluster')",
        )
        .fetch_one(db)
        .await?;
        if taken {
            format!("in-cluster-{}", &Uuid::new_v4().to_string()[..6])
        } else {
            "in-cluster".to_string()
        }
    };

    sqlx::query(
        "INSERT INTO container_clusters \
         (name, kind, description, auth_mode, runtime_adapter, roles, env_tag, \
          scope, workspace_mode, k8s_namespace, enabled, is_default) \
         VALUES ($1, 'in_cluster_kubernetes', $2, 'service_account', 'auto', \
                 ARRAY['build_runner', 'deploy_target']::TEXT[], 'default', 'global', \
                 'local_hostpath', $3, true, $4) \
         ON CONFLICT DO NOTHING",
    )
    .bind(&candidate_name)
    .bind("SunMao 控制面所在宿主 Kubernetes 集群（自动注册）")
    .bind(ns)
    .bind(!has_k8s_default)
    .execute(db)
    .await?;

    Ok(())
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

fn normalize_roles(raw: &[String]) -> AppResult<Vec<String>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for r in raw {
        let rt = r.trim().to_ascii_lowercase();
        if rt.is_empty() {
            continue;
        }
        if !matches!(rt.as_str(), "build_runner" | "deploy_target") {
            return Err(AppError::Validation(format!(
                "invalid cluster role '{rt}': must be 'build_runner' or 'deploy_target'"
            )));
        }
        if seen.insert(rt.clone()) {
            out.push(rt);
        }
    }
    if out.is_empty() {
        return Err(AppError::Validation(
            "roles must contain at least one of 'build_runner' or 'deploy_target'".into(),
        ));
    }
    Ok(out)
}

fn normalize_allowed_namespaces(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in raw {
        let t = item.trim();
        if !t.is_empty() && seen.insert(t.to_string()) {
            out.push(t.to_string());
        }
    }
    out
}

fn validate_workspace_spec(
    mode: &str,
    config: Option<&serde_json::Value>,
) -> AppResult<(String, serde_json::Value)> {
    let raw_cfg = config.cloned().unwrap_or_else(|| serde_json::json!({}));
    let parsed = parse_workspace_mode(mode, &raw_cfg).map_err(AppError::Validation)?;
    match parsed {
        WorkspaceMode::LocalHostPath => Ok(("local_hostpath".to_string(), serde_json::json!({}))),
        WorkspaceMode::ObjectStore(cfg) => {
            if cfg.endpoint.trim().is_empty() || cfg.bucket.trim().is_empty() {
                return Err(AppError::Validation(
                    "object_store workspace requires non-empty endpoint and bucket".into(),
                ));
            }
            let normalized = serde_json::to_value(&cfg)
                .map_err(|e| AppError::Internal(format!("serialize object_store config error: {e}")))?;
            Ok(("object_store".to_string(), normalized))
        }
        WorkspaceMode::KubePvc(cfg) => {
            if !matches!(cfg.pvc_mode.as_str(), "dynamic_per_build" | "shared_static") {
                return Err(AppError::Validation(
                    "kube_pvc workspace pvc_mode must be 'dynamic_per_build' or 'shared_static'".into(),
                ));
            }
            if cfg.pvc_mode == "shared_static" && cfg.existing_pvc_name.trim().is_empty() {
                return Err(AppError::Validation(
                    "shared_static kube_pvc mode requires existing_pvc_name".into(),
                ));
            }
            let normalized = serde_json::to_value(&cfg)
                .map_err(|e| AppError::Internal(format!("serialize kube_pvc config error: {e}")))?;
            Ok(("kube_pvc".to_string(), normalized))
        }
    }
}

async fn verify_credential_capability(
    db: &sqlx::PgPool,
    cred_id: Uuid,
    required_capability: &str,
    cluster_scope: &str,
    cluster_project_id: Option<Uuid>,
) -> AppResult<()> {
    let row: Option<(String, String, Option<Uuid>, Vec<String>)> = sqlx::query_as(
        "SELECT c.cred_type, c.scope, c.project_id, ct.capabilities \
         FROM credentials c \
         JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await?;
    let Some((cred_type, c_scope, c_pid, capabilities)) = row else {
        return Err(AppError::Validation(format!(
            "关联凭证 {cred_id} 不存在"
        )));
    };
    let scope_ok = c_scope == "global"
        || (cluster_scope == "project" && cluster_project_id.is_some() && c_pid == cluster_project_id);
    if !scope_ok {
        return Err(AppError::Forbidden(
            "容器集群不能绑定跨项目私有凭证".into(),
        ));
    }
    if !capabilities.iter().any(|cap| cap == required_capability) {
        return Err(AppError::Validation(format!(
            "凭证能力不匹配：要求具备 '{required_capability}' 能力，当前类型 '{cred_type}' 不支持"
        )));
    }
    Ok(())
}

async fn resolve_ssh_host_for_cluster(
    db: &sqlx::PgPool,
    ssh_host_id: Uuid,
    cluster_scope: &str,
    cluster_project_id: Option<Uuid>,
) -> AppResult<(String, Uuid)> {
    let row: Option<(String, String, i32, String, Uuid, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT name, address, port, username, credential_id, scope, project_id \
         FROM ssh_hosts WHERE id = $1",
    )
    .bind(ssh_host_id)
    .fetch_optional(db)
    .await?;
    let Some((hname, addr, port, user, cred_id, h_scope, h_pid)) = row else {
        return Err(AppError::Validation(format!("关联主机 {ssh_host_id} 不存在")));
    };
    let scope_ok = h_scope == "global"
        || (cluster_scope == "project" && cluster_project_id.is_some() && h_pid == cluster_project_id);
    if !scope_ok {
        return Err(AppError::Forbidden(format!(
            "主机 '{hname}' 作用域与当前容器集群不兼容"
        )));
    }
    Ok((format!("ssh://{user}@{addr}:{port}"), cred_id))
}

#[allow(clippy::too_many_arguments)]
async fn validate_cluster_config(
    db: &sqlx::PgPool,
    kind: &str,
    docker_host: Option<&str>,
    auth_mode: &str,
    runtime_adapter: &str,
    credential_id: Option<Uuid>,
    ssh_host_id: Option<Uuid>,
    k8s_namespace: Option<&str>,
    cluster_scope: &str,
    cluster_project_id: Option<Uuid>,
) -> AppResult<(Option<String>, String, String, Option<Uuid>, Option<Uuid>, Option<String>)> {
    let parsed_adapter = parse_runtime_adapter(runtime_adapter).map_err(AppError::Validation)?;
    match kind {
        "in_cluster_kubernetes" => {
            if cluster_scope != "global" {
                return Err(AppError::Validation(
                    "in_cluster_kubernetes 集群作用域必须为 global".into(),
                ));
            }
            let ns = k8s_namespace
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Ok((None, "service_account".to_string(), "auto".to_string(), None, None, ns))
        }
        "kubernetes" => {
            let cid = credential_id.ok_or_else(|| {
                AppError::Validation("kubernetes 集群必须关联具备 kubeconfig 能力的凭证".into())
            })?;
            verify_credential_capability(db, cid, "kubeconfig", cluster_scope, cluster_project_id)
                .await?;
            let ns = k8s_namespace
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Ok((None, "kubeconfig".to_string(), "auto".to_string(), Some(cid), None, ns))
        }
        "docker_host" => {
            let mode = match auth_mode {
                "local" | "none" | "tls" | "ssh" | "ssh_host" => auth_mode.to_string(),
                _ => {
                    return Err(AppError::Validation(
                        "docker_host auth_mode must be local, none, tls, ssh or ssh_host".into(),
                    ))
                }
            };
            if mode == "local" {
                return Ok((None, "local".to_string(), "auto".to_string(), None, None, None));
            }
            if !matches!(mode.as_str(), "ssh" | "ssh_host") && parsed_adapter.is_ssh_cli() {
                return Err(AppError::Validation(format!(
                    "执行通道 '{}' 仅适用于 SSH 认证模式",
                    parsed_adapter.as_str()
                )));
            }
            if mode == "ssh_host" {
                let sh_id = ssh_host_id.ok_or_else(|| {
                    AppError::Validation("ssh_host 模式必须选择关联的主机资产".into())
                })?;
                let (ssh_url, _) =
                    resolve_ssh_host_for_cluster(db, sh_id, cluster_scope, cluster_project_id)
                        .await?;
                return Ok((
                    Some(ssh_url),
                    mode,
                    parsed_adapter.as_str().to_string(),
                    None,
                    Some(sh_id),
                    None,
                ));
            }

            let host = docker_host
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::Validation("docker_host address is required".into()))?;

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
                    verify_credential_capability(db, cid, "docker_tls", cluster_scope, cluster_project_id)
                        .await?;
                    Some(cid)
                }
                "ssh" => {
                    parse_ssh_docker_host(host).map_err(AppError::Validation)?;
                    let cid = credential_id.ok_or_else(|| {
                        AppError::Validation("SSH 认证模式必须关联具备 ssh 能力的凭证".into())
                    })?;
                    verify_credential_capability(db, cid, "ssh", cluster_scope, cluster_project_id)
                        .await?;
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
                None,
            ))
        }
        _ => Err(AppError::Validation(
            "kind must be in_cluster_kubernetes, kubernetes or docker_host".into(),
        )),
    }
}

/// GET /api/clusters/capabilities
pub async fn capabilities(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<ClusterCapabilitiesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.read")?;

    let k8s_ok = KubeClient::new().await.is_ok();
    let local_docker = local_docker_available().await;
    let has_in_cluster_record: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM container_clusters WHERE kind = 'in_cluster_kubernetes')",
    )
    .fetch_one(&state.db)
    .await?;

    let (effective_default, desc) = if k8s_ok {
        (
            "in_cluster_kubernetes",
            "当前 SunMao 运行在 Kubernetes 集群中；流水线留空构建集群时默认调度至本集群 Pod。",
        )
    } else if local_docker {
        (
            "docker_host",
            "当前宿主检测到可用本地 Docker；流水线留空构建集群时默认使用本机 Docker。",
        )
    } else {
        (
            "host",
            "控制面未处于 K8s 集群且无可用本地 Docker；建议登记容器集群或以宿主机进程模式运行。",
        )
    };

    Ok(Json(ClusterCapabilitiesResponse {
        kubernetes: k8s_ok,
        local_docker,
        has_in_cluster_record,
        effective_default: effective_default.to_string(),
        default_tier_description: desc.to_string(),
    }))
}

/// GET /api/clusters
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<ClusterQuery>,
) -> AppResult<Json<Vec<ContainerClusterResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.read")?;

    let mut qb = sqlx::QueryBuilder::new(format!("{CLUSTER_SELECT_SQL} WHERE 1=1"));
    if let Some(ref kind) = query.kind {
        let kt = kind.trim().to_ascii_lowercase();
        if !kt.is_empty() {
            qb.push(" AND cc.kind = ");
            qb.push_bind(kt);
        }
    }
    if let Some(ref role) = query.role {
        let rt = role.trim().to_ascii_lowercase();
        if !rt.is_empty() {
            qb.push(" AND ");
            qb.push_bind(rt);
            qb.push(" = ANY(cc.roles)");
        }
    }
    if let Some(ref tag) = query.env_tag {
        let t = tag.trim();
        if !t.is_empty() {
            qb.push(" AND cc.env_tag = ");
            qb.push_bind(t.to_string());
        }
    }
    if let Some(ref s) = query.scope {
        let st = s.trim().to_ascii_lowercase();
        if !st.is_empty() {
            qb.push(" AND cc.scope = ");
            qb.push_bind(st);
        }
    }
    if let Some(pid) = query.project_id {
        qb.push(" AND (cc.scope = 'global' OR cc.project_id = ");
        qb.push_bind(pid);
        qb.push(")");
    }
    if let Some(ref q) = query.q {
        let qt = q.trim();
        if !qt.is_empty() {
            qb.push(" AND (cc.name ILIKE ");
            qb.push_bind(format!("%{qt}%"));
            qb.push(" OR cc.description ILIKE ");
            qb.push_bind(format!("%{qt}%"));
            qb.push(")");
        }
    }
    qb.push(" ORDER BY (cc.kind = 'in_cluster_kubernetes') DESC, cc.is_default DESC, cc.created_at DESC");

    let rows: Vec<ClusterJoinRow> = qb.build_query_as().fetch_all(&state.db).await?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut reg_map = fetch_env_registries_map(&state.db, &ids).await?;

    let items = rows
        .into_iter()
        .map(|r| {
            let regs = reg_map.remove(&r.id).unwrap_or_default();
            row_to_response(r, regs)
        })
        .collect();
    Ok(Json(items))
}

/// GET /api/clusters/{id}
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ContainerClusterResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.read")?;
    Ok(Json(fetch_one_response(&state.db, id).await?))
}

async fn clear_tier_default(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kind: &str,
) -> AppResult<()> {
    if matches!(kind, "kubernetes" | "in_cluster_kubernetes") {
        sqlx::query(
            "UPDATE container_clusters SET is_default = false \
             WHERE is_default AND kind IN ('kubernetes', 'in_cluster_kubernetes') AND 'build_runner' = ANY(roles)",
        )
        .execute(&mut **tx)
        .await?;
    } else {
        sqlx::query(
            "UPDATE container_clusters SET is_default = false \
             WHERE is_default AND kind NOT IN ('kubernetes', 'in_cluster_kubernetes') AND 'build_runner' = ANY(roles)",
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

pub async fn fetch_one_response(db: &sqlx::PgPool, id: Uuid) -> AppResult<ContainerClusterResponse> {
    let sql = format!("{CLUSTER_SELECT_SQL} WHERE cc.id = $1");
    let row: ClusterJoinRow = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("container_cluster {id} not found")))?;
    let mut reg_map = fetch_env_registries_map(db, &[id]).await?;
    let regs = reg_map.remove(&id).unwrap_or_default();
    Ok(row_to_response(row, regs))
}

/// POST /api/clusters
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<CreateContainerClusterRequest>,
) -> AppResult<(StatusCode, Json<ContainerClusterResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.manage")?;

    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }
    let kind = req.kind.trim().to_ascii_lowercase();
    let roles = normalize_roles(&req.roles)?;
    let (scope, project_id) = normalize_scope(Some(&req.scope), req.project_id)?;
    let allowed_namespaces = normalize_allowed_namespaces(&req.allowed_namespaces);
    let labels = if req.labels.is_object() {
        req.labels
    } else {
        serde_json::json!({})
    };

    let (docker_host, auth_mode, runtime_adapter, credential_id, ssh_host_id, k8s_namespace) =
        validate_cluster_config(
            &state.db,
            &kind,
            req.docker_host.as_deref(),
            &req.auth_mode,
            &req.runtime_adapter,
            req.credential_id,
            req.ssh_host_id,
            req.k8s_namespace.as_deref(),
            &scope,
            project_id,
        )
        .await?;

    let normalized_registries = validate_registry_bindings(
        &state.db,
        &scope,
        project_id,
        req.default_registry_id,
        &req.registries,
    )
    .await?;
    let (image_profile, _) = parse_and_validate_image_profile(req.image_profile.as_ref())?;
    let (workspace_mode, workspace_config) =
        validate_workspace_spec(&req.workspace_mode, req.workspace_config.as_ref())?;

    let mut tx = state.db.begin().await?;
    if req.is_default && roles.iter().any(|r| r == "build_runner") {
        clear_tier_default(&mut tx, &kind).await?;
    }

    let inserted_id: Uuid = sqlx::query_scalar(
        "INSERT INTO container_clusters \
         (name, kind, description, docker_host, auth_mode, runtime_adapter, credential_id, \
          ssh_host_id, default_registry_id, roles, env_tag, labels, allowed_namespaces, \
          scope, project_id, workspace_mode, workspace_config, image_profile, k8s_namespace, \
          enabled, is_default) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21) \
         RETURNING id",
    )
    .bind(&name)
    .bind(&kind)
    .bind(req.description.trim())
    .bind(&docker_host)
    .bind(&auth_mode)
    .bind(&runtime_adapter)
    .bind(credential_id)
    .bind(ssh_host_id)
    .bind(req.default_registry_id)
    .bind(&roles)
    .bind(req.env_tag.trim())
    .bind(&labels)
    .bind(&allowed_namespaces)
    .bind(&scope)
    .bind(project_id)
    .bind(&workspace_mode)
    .bind(&workspace_config)
    .bind(&image_profile)
    .bind(&k8s_namespace)
    .bind(req.enabled)
    .bind(req.is_default)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if let Some(db_err) = err.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("container cluster '{name}' already exists or violates uniqueness constraint"));
            }
        }
        AppError::from(err)
    })?;

    sync_env_registries(&mut tx, inserted_id, &normalized_registries).await?;
    tx.commit().await?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "create_container_cluster",
        "container_cluster",
        Some(&inserted_id.to_string()),
        &actor,
    )
    .await;

    Ok((StatusCode::CREATED, Json(fetch_one_response(&state.db, inserted_id).await?)))
}

#[allow(clippy::too_many_arguments)]
fn connection_config_changed(
    existing: &ContainerCluster,
    new_kind: &str,
    docker_host: &Option<String>,
    auth_mode: &str,
    runtime_adapter: &str,
    credential_id: Option<Uuid>,
    ssh_host_id: Option<Uuid>,
    default_registry_id: Option<Uuid>,
    image_profile: &serde_json::Value,
    registries_changed: bool,
    k8s_namespace: &Option<String>,
    allowed_namespaces: &[String],
    workspace_mode: &str,
    workspace_config: &serde_json::Value,
) -> bool {
    existing.kind != new_kind
        || existing.docker_host != *docker_host
        || existing.auth_mode != auth_mode
        || existing.runtime_adapter != runtime_adapter
        || existing.credential_id != credential_id
        || existing.ssh_host_id != ssh_host_id
        || existing.default_registry_id != default_registry_id
        || existing.image_profile != *image_profile
        || registries_changed
        || existing.k8s_namespace != *k8s_namespace
        || existing.allowed_namespaces != allowed_namespaces
        || existing.workspace_mode != workspace_mode
        || existing.workspace_config != *workspace_config
}

/// PUT /api/clusters/{id}
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateContainerClusterRequest>,
) -> AppResult<Json<ContainerClusterResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.manage")?;

    let select_sql = format!("SELECT {CLUSTER_MODEL_COLS} FROM container_clusters WHERE id = $1");
    let existing: ContainerCluster = sqlx::query_as(&select_sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("container_cluster {id} not found")))?;

    let new_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.name)
        .to_string();
    let new_kind = if existing.kind == "in_cluster_kubernetes" {
        "in_cluster_kubernetes".to_string()
    } else {
        req.kind
            .map(|k| k.trim().to_ascii_lowercase())
            .unwrap_or_else(|| existing.kind.clone())
    };
    let new_desc = req
        .description
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| existing.description.clone());
    let new_roles = match req.roles {
        Some(ref r) => normalize_roles(r)?,
        None => existing.roles.clone(),
    };
    let (new_scope, new_project_id) = match (&req.scope, req.project_id) {
        (Some(s), p) => normalize_scope(Some(s), p.or(existing.project_id))?,
        (None, Some(p)) => normalize_scope(Some(&existing.scope), Some(p))?,
        (None, None) => (existing.scope.clone(), existing.project_id),
    };
    let new_env_tag = req
        .env_tag
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| existing.env_tag.clone());
    let new_labels = req
        .labels
        .filter(|v| v.is_object())
        .unwrap_or_else(|| existing.labels.clone());
    let new_allowed_namespaces = match req.allowed_namespaces {
        Some(ref ns) => normalize_allowed_namespaces(ns),
        None => existing.allowed_namespaces.clone(),
    };

    let new_host_in = req.docker_host.or_else(|| existing.docker_host.clone());
    let new_auth_mode_in = req.auth_mode.unwrap_or_else(|| existing.auth_mode.clone());
    let new_adapter_in = req
        .runtime_adapter
        .unwrap_or_else(|| existing.runtime_adapter.clone());
    let new_cred_in = if req.clear_credential {
        None
    } else {
        req.credential_id.or(existing.credential_id)
    };
    let new_ssh_host_in = if req.clear_ssh_host {
        None
    } else {
        req.ssh_host_id.or(existing.ssh_host_id)
    };
    let new_default_reg_id = if req.clear_default_registry {
        None
    } else {
        req.default_registry_id.or(existing.default_registry_id)
    };
    let (new_image_profile, _) = if let Some(ref raw_prof) = req.image_profile {
        parse_and_validate_image_profile(Some(raw_prof))?
    } else {
        parse_and_validate_image_profile(Some(&existing.image_profile))?
    };
    let (new_ws_mode, new_ws_cfg) = validate_workspace_spec(
        req.workspace_mode
            .as_deref()
            .unwrap_or(&existing.workspace_mode),
        req.workspace_config
            .as_ref()
            .or(Some(&existing.workspace_config)),
    )?;
    let new_ns_in = req.k8s_namespace.or_else(|| existing.k8s_namespace.clone());
    let new_enabled = req.enabled.unwrap_or(existing.enabled);
    let new_is_default = req.is_default.unwrap_or(existing.is_default);

    let (docker_host, auth_mode, runtime_adapter, credential_id, ssh_host_id, k8s_namespace) =
        validate_cluster_config(
            &state.db,
            &new_kind,
            new_host_in.as_deref(),
            &new_auth_mode_in,
            &new_adapter_in,
            new_cred_in,
            new_ssh_host_in,
            new_ns_in.as_deref(),
            &new_scope,
            new_project_id,
        )
        .await?;

    let normalized_registries = if let Some(ref regs) = req.registries {
        Some(
            validate_registry_bindings(&state.db, &new_scope, new_project_id, new_default_reg_id, regs)
                .await?,
        )
    } else {
        validate_registry_bindings(&state.db, &new_scope, new_project_id, new_default_reg_id, &[])
            .await?;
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
        ssh_host_id,
        new_default_reg_id,
        &new_image_profile,
        registries_changed,
        &k8s_namespace,
        &new_allowed_namespaces,
        &new_ws_mode,
        &new_ws_cfg,
    );

    let mut tx = state.db.begin().await?;
    if new_is_default && new_roles.iter().any(|r| r == "build_runner") {
        clear_tier_default(&mut tx, &new_kind).await?;
    }

    let reset_clause = if reset_probe {
        ", detected_runtime = NULL, last_tested_at = NULL, last_test_ok = NULL, \
         last_test_message = NULL, last_test_details = NULL"
    } else {
        ""
    };
    let update_sql = format!(
        "UPDATE container_clusters \
         SET name = $2, kind = $3, description = $4, docker_host = $5, auth_mode = $6, \
             runtime_adapter = $7, credential_id = $8, ssh_host_id = $9, default_registry_id = $10, \
             roles = $11, env_tag = $12, labels = $13, allowed_namespaces = $14, scope = $15, \
             project_id = $16, workspace_mode = $17, workspace_config = $18, image_profile = $19, \
             k8s_namespace = $20, enabled = $21, is_default = $22, updated_at = now() \
             {reset_clause} \
         WHERE id = $1"
    );
    sqlx::query(&update_sql)
        .bind(id)
        .bind(&new_name)
        .bind(&new_kind)
        .bind(&new_desc)
        .bind(&docker_host)
        .bind(&auth_mode)
        .bind(&runtime_adapter)
        .bind(credential_id)
        .bind(ssh_host_id)
        .bind(new_default_reg_id)
        .bind(&new_roles)
        .bind(&new_env_tag)
        .bind(&new_labels)
        .bind(&new_allowed_namespaces)
        .bind(&new_scope)
        .bind(new_project_id)
        .bind(&new_ws_mode)
        .bind(&new_ws_cfg)
        .bind(&new_image_profile)
        .bind(&k8s_namespace)
        .bind(new_enabled)
        .bind(new_is_default)
        .execute(&mut *tx)
        .await
        .map_err(|err| {
            if let Some(db_err) = err.as_database_error() {
                if db_err.code().as_deref() == Some("23505") {
                    return AppError::Conflict(format!("container cluster '{new_name}' already exists or violates uniqueness constraint"));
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
        "update_container_cluster",
        "container_cluster",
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

async fn probe_workspace_backend(
    db: &sqlx::PgPool,
    kube_opt: Option<&KubeClient>,
    build_ns: &str,
    ws_mode: &WorkspaceMode,
    diag: &mut EnvDiagnostics,
) -> bool {
    match ws_mode {
        WorkspaceMode::LocalHostPath => true,
        WorkspaceMode::KubePvc(cfg) => {
            let Some(kube) = kube_opt else {
                diag.checks.push(EnvDiagnosticCheck {
                    key: "workspace_kube_pvc".to_string(),
                    label: "工作区共享 PVC (kube_pvc)".to_string(),
                    status: "fail".to_string(),
                    detail: "Kubernetes 客户端未连接，无法校验 PVC / StorageClass".to_string(),
                });
                return false;
            };
            if cfg.pvc_mode == "shared_static" {
                match kube.check_pvc_bound(build_ns, &cfg.existing_pvc_name).await {
                    Ok(msg) => {
                        diag.checks.push(EnvDiagnosticCheck {
                            key: "workspace_kube_pvc".to_string(),
                            label: format!("工作区静态 PVC ({})", cfg.existing_pvc_name),
                            status: "ok".to_string(),
                            detail: msg,
                        });
                        true
                    }
                    Err(e) => {
                        diag.checks.push(EnvDiagnosticCheck {
                            key: "workspace_kube_pvc".to_string(),
                            label: format!("工作区静态 PVC ({})", cfg.existing_pvc_name),
                            status: "fail".to_string(),
                            detail: e,
                        });
                        false
                    }
                }
            } else if !cfg.storage_class.trim().is_empty() {
                match kube.check_storage_class_exists(&cfg.storage_class).await {
                    Ok(msg) => {
                        diag.checks.push(EnvDiagnosticCheck {
                            key: "workspace_kube_pvc".to_string(),
                            label: format!("工作区 StorageClass ({})", cfg.storage_class),
                            status: "ok".to_string(),
                            detail: msg,
                        });
                        true
                    }
                    Err(e) => {
                        diag.checks.push(EnvDiagnosticCheck {
                            key: "workspace_kube_pvc".to_string(),
                            label: format!("工作区 StorageClass ({})", cfg.storage_class),
                            status: "fail".to_string(),
                            detail: e,
                        });
                        false
                    }
                }
            } else {
                diag.checks.push(EnvDiagnosticCheck {
                    key: "workspace_kube_pvc".to_string(),
                    label: "工作区动态 PVC (kube_pvc)".to_string(),
                    status: "ok".to_string(),
                    detail: "将使用集群默认 StorageClass 动态创建 RWX PVC".to_string(),
                });
                true
            }
        }
        WorkspaceMode::ObjectStore(cfg) => {
            let (ak, sk) = match cfg.credential_id {
                Some(cid) => match load_decrypted_credential_data(db, cid).await {
                    Ok(data) => {
                        let ak = data["access_key"]
                            .as_str()
                            .or_else(|| data["access_key_id"].as_str())
                            .or_else(|| data["username"].as_str())
                            .unwrap_or("")
                            .to_string();
                        let sk = data["secret_key"]
                            .as_str()
                            .or_else(|| data["secret_access_key"].as_str())
                            .or_else(|| data["password"].as_str())
                            .unwrap_or("")
                            .to_string();
                        (ak, sk)
                    }
                    Err(e) => {
                        diag.checks.push(EnvDiagnosticCheck {
                            key: "workspace_object_store".to_string(),
                            label: "工作区对象存储 (object_store)".to_string(),
                            status: "fail".to_string(),
                            detail: format!("加载 S3 凭证失败: {e}"),
                        });
                        return false;
                    }
                },
                None => {
                    diag.checks.push(EnvDiagnosticCheck {
                        key: "workspace_object_store".to_string(),
                        label: "工作区对象存储 (object_store)".to_string(),
                        status: "fail".to_string(),
                        detail: "object_store 模式必须绑定 s3 凭证 credential_id".to_string(),
                    });
                    return false;
                }
            };
            let s3_cfg = S3ClientConfig {
                endpoint: cfg.endpoint.clone(),
                region: cfg.region.clone(),
                bucket: cfg.bucket.clone(),
                access_key: ak,
                secret_key: sk,
                force_path_style: cfg.force_path_style,
                tls_verify: cfg.tls_verify,
                ca_cert: if cfg.ca_cert.trim().is_empty() {
                    None
                } else {
                    Some(cfg.ca_cert.clone())
                },
            };
            let client = match S3Client::new(s3_cfg) {
                Ok(c) => c,
                Err(e) => {
                    diag.checks.push(EnvDiagnosticCheck {
                        key: "workspace_object_store".to_string(),
                        label: "工作区对象存储 (object_store)".to_string(),
                        status: "fail".to_string(),
                        detail: format!("初始化 S3 客户端失败: {e}"),
                    });
                    return false;
                }
            };
            match client.probe_read_write_delete(&cfg.prefix).await {
                Ok(steps) => {
                    diag.checks.push(EnvDiagnosticCheck {
                        key: "workspace_object_store".to_string(),
                        label: format!("工作区对象存储 ({})", cfg.bucket),
                        status: "ok".to_string(),
                        detail: steps.join("；"),
                    });
                    true
                }
                Err(e) => {
                    diag.checks.push(EnvDiagnosticCheck {
                        key: "workspace_object_store".to_string(),
                        label: format!("工作区对象存储 ({})", cfg.bucket),
                        status: "fail".to_string(),
                        detail: format!("读写删探测失败: {e}"),
                    });
                    false
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_connectivity_probe_with_auth(
    state: &AppState,
    kind: &str,
    docker_host: Option<&str>,
    auth_mode: &str,
    runtime_adapter: &str,
    credential_id: Option<Uuid>,
    ssh_host_id: Option<Uuid>,
    k8s_namespace: Option<&str>,
    allowed_namespaces: &[String],
    ws_mode: &WorkspaceMode,
    cluster_scope: &str,
    cluster_project_id: Option<Uuid>,
) -> AppResult<(
    TestContainerClusterResponse,
    Option<String>,
    Option<DockerAuthContext>,
    String,
)> {
    let (host, mode, adapter_norm, cred_id, sh_id, k8s_ns) = validate_cluster_config(
        &state.db,
        kind,
        docker_host,
        auth_mode,
        runtime_adapter,
        credential_id,
        ssh_host_id,
        k8s_namespace,
        cluster_scope,
        cluster_project_id,
    )
    .await?;
    let requested_adapter = parse_runtime_adapter(&adapter_norm).unwrap_or(RuntimeAdapter::Auto);

    match kind {
        "docker_host" if mode == "local" => {
            let auth_ctx = DockerAuthContext::from_material(DockerAuthMaterial::LocalConfig).ok();
            let platform = Some(normalize_target_platform(std::env::consts::ARCH));
            let res = match probe_docker_version(None, auth_ctx.as_ref()).await {
                Ok(ver) => {
                    let msg = format!("本机 Docker 连接成功 (Server {ver})");
                    TestContainerClusterResponse {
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
                    TestContainerClusterResponse {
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
        "docker_host" => {
            let effective_cred_id = if mode == "ssh_host" {
                let (_, sh_cid) = resolve_ssh_host_for_cluster(
                    &state.db,
                    sh_id.expect("validated ssh_host_id"),
                    cluster_scope,
                    cluster_project_id,
                )
                .await?;
                Some(sh_cid)
            } else {
                cred_id
            };

            let auth_ctx = if mode == "none" {
                DockerAuthContext::from_material(DockerAuthMaterial::LocalConfig).ok()
            } else {
                let cid = effective_cred_id.expect("validated credential_id");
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
                                TestContainerClusterResponse {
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
                    "ssh" | "ssh_host" => {
                        let private_key = data["private_key"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string();
                        if private_key.trim().is_empty() {
                            let msg = "SSH 凭证缺少 private_key".to_string();
                            return Ok((
                                TestContainerClusterResponse {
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
            if mode == "ssh" || mode == "ssh_host" {
                let outcome =
                    probe_remote_ssh_runtime(&host_str, auth_ctx.as_ref(), requested_adapter).await;
                let effective = outcome
                    .diagnostics
                    .effective_adapter
                    .clone()
                    .unwrap_or_else(|| adapter_norm.clone());
                let res = TestContainerClusterResponse {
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
                    TestContainerClusterResponse {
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
                    TestContainerClusterResponse {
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
        "in_cluster_kubernetes" | "kubernetes" => {
            let cfg_build_ns = state.current_config().executor.build_namespace.clone();
            let ns = k8s_ns
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(if kind == "in_cluster_kubernetes" {
                    &cfg_build_ns
                } else {
                    "default"
                });

            let client = if kind == "in_cluster_kubernetes" {
                match KubeClient::new().await {
                    Ok(c) => c,
                    Err(e) => {
                        let msg = format!("本集群 In-Cluster ServiceAccount 初始化失败：{e}");
                        return Ok((
                            TestContainerClusterResponse {
                                ok: false,
                                message: msg.clone(),
                                version: None,
                                diagnostics: Some(simple_diagnostics(
                                    false,
                                    "kubernetes",
                                    "In-Cluster 连通性",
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
                }
            } else {
                let cid = cred_id.expect("validated kubeconfig credential_id");
                let data = load_decrypted_credential_data(&state.db, cid).await?;
                let kubeconfig = data["content"]
                    .as_str()
                    .or_else(|| data["kubeconfig"].as_str())
                    .unwrap_or_default();
                if kubeconfig.trim().is_empty() {
                    let msg = "Kubeconfig 凭证内容为空".to_string();
                    return Ok((
                        TestContainerClusterResponse {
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
                match KubeClient::from_kubeconfig_yaml(kubeconfig).await {
                    Ok(c) => c,
                    Err(e) => {
                        let msg = format!("Kubeconfig 解析失败：{e}");
                        return Ok((
                            TestContainerClusterResponse {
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
                }
            };

            let mut res = match client.probe_connectivity(ns).await {
                Ok(ver_str) => {
                    let msg = format!("Kubernetes 连接成功 ({ver_str}，命名空间 {ns} 可访问)");
                    TestContainerClusterResponse {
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
                Err(msg) => TestContainerClusterResponse {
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

            if res.ok {
                let diag = res.diagnostics.get_or_insert_with(|| EnvDiagnostics {
                    remote_user: None,
                    remote_groups: vec![],
                    target_platform: None,
                    detected_runtime: None,
                    recommended_adapter: None,
                    effective_adapter: None,
                    checks: vec![],
                    image_checks: vec![],
                    fix_commands: vec![],
                });

                for (res_name, _verb, allowed, detail) in client.check_namespace_rbac(ns).await {
                    diag.checks.push(EnvDiagnosticCheck {
                        key: format!("rbac:{res_name}"),
                        label: format!("RBAC 权限 ({ns}/{res_name})"),
                        status: if allowed { "ok" } else { "warn" }.to_string(),
                        detail,
                    });
                }

                for allowed_ns in allowed_namespaces {
                    match client.check_namespace_exists(allowed_ns).await {
                        Ok(true) => diag.checks.push(EnvDiagnosticCheck {
                            key: format!("allowed_ns:{allowed_ns}"),
                            label: format!("目标命名空间 ({allowed_ns})"),
                            status: "ok".to_string(),
                            detail: "Namespace 存在且可访问".to_string(),
                        }),
                        Ok(false) => {
                            res.ok = false;
                            diag.checks.push(EnvDiagnosticCheck {
                                key: format!("allowed_ns:{allowed_ns}"),
                                label: format!("目标命名空间 ({allowed_ns})"),
                                status: "fail".to_string(),
                                detail: format!("Namespace '{allowed_ns}' 不存在"),
                            });
                        }
                        Err(err) => {
                            diag.checks.push(EnvDiagnosticCheck {
                                key: format!("allowed_ns:{allowed_ns}"),
                                label: format!("目标命名空间 ({allowed_ns})"),
                                status: "warn".to_string(),
                                detail: err,
                            });
                        }
                    }
                }

                if !probe_workspace_backend(&state.db, Some(&client), ns, ws_mode, diag).await {
                    res.ok = false;
                    res.message = format!("{}；但共享工作区或命名空间预检未通过", res.message);
                }
            }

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
    ssh_host_id: Option<Uuid>,
    k8s_namespace: Option<&str>,
    allowed_namespaces: &[String],
    ws_mode: &WorkspaceMode,
    cluster_scope: &str,
    cluster_project_id: Option<Uuid>,
    default_registry_id: Option<Uuid>,
    registries: &[ClusterRegistryBindingInput],
    profile: &ImageProfilePlan,
) -> AppResult<(
    TestContainerClusterResponse,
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
        ssh_host_id,
        k8s_namespace,
        allowed_namespaces,
        ws_mode,
        cluster_scope,
        cluster_project_id,
    )
    .await?;

    let reg_ids: Vec<Uuid> = registries.iter().map(|r| r.registry_id).collect();
    append_registry_login_checks(&state.db, &mut result, default_registry_id, &reg_ids).await;

    append_image_preflight_checks(
        &state.db,
        &mut result,
        kind,
        host_opt.as_deref(),
        auth_ctx.as_ref(),
        &effective_adapter,
        default_registry_id,
        registries,
        profile,
    )
    .await;

    Ok((result, host_opt, auth_ctx, effective_adapter))
}

/// POST /api/clusters/test-draft
pub async fn test_draft(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<TestContainerClusterRequest>,
) -> AppResult<Json<TestContainerClusterResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.manage")?;

    let kind = req.kind.trim().to_ascii_lowercase();
    let normalized_regs = validate_registry_bindings(
        &state.db,
        "global",
        None,
        req.default_registry_id,
        &req.registries,
    )
    .await?;
    let (_, profile_plan) = parse_and_validate_image_profile(req.image_profile.as_ref())?;
    let (ws_mode_str, ws_cfg_val) =
        validate_workspace_spec(&req.workspace_mode, req.workspace_config.as_ref())?;
    let ws_mode = parse_workspace_mode(&ws_mode_str, &ws_cfg_val).map_err(AppError::Validation)?;
    let allowed_ns = normalize_allowed_namespaces(&req.allowed_namespaces);

    let (result, _host, _auth, _adapter) = execute_full_probe(
        &state,
        &kind,
        req.docker_host.as_deref(),
        &req.auth_mode,
        &req.runtime_adapter,
        req.credential_id,
        req.ssh_host_id,
        req.k8s_namespace.as_deref(),
        &allowed_ns,
        &ws_mode,
        "global",
        None,
        req.default_registry_id,
        &normalized_regs,
        &profile_plan,
    )
    .await?;

    Ok(Json(result))
}

async fn run_and_persist_existing_probe(
    state: &AppState,
    existing: &ContainerCluster,
    registries: &[ClusterRegistryBindingInput],
    profile_plan: &ImageProfilePlan,
) -> AppResult<TestContainerClusterResponse> {
    let ws_mode = parse_workspace_mode(&existing.workspace_mode, &existing.workspace_config)
        .map_err(AppError::Validation)?;
    let (result, _host, _auth, _adapter) = execute_full_probe(
        state,
        &existing.kind,
        existing.docker_host.as_deref(),
        &existing.auth_mode,
        &existing.runtime_adapter,
        existing.credential_id,
        existing.ssh_host_id,
        existing.k8s_namespace.as_deref(),
        &existing.allowed_namespaces,
        &ws_mode,
        &existing.scope,
        existing.project_id,
        existing.default_registry_id,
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
        "UPDATE container_clusters \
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
    cluster_id: Uuid,
) -> AppResult<Vec<ClusterRegistryBindingInput>> {
    let reg_map = fetch_env_registries_map(db, &[cluster_id]).await?;
    Ok(reg_map
        .get(&cluster_id)
        .map(|items| {
            items
                .iter()
                .map(|i| ClusterRegistryBindingInput {
                    registry_id: i.registry_id,
                    repo_prefix: i.repo_prefix.clone(),
                    priority: i.priority,
                })
                .collect()
        })
        .unwrap_or_default())
}

/// POST /api/clusters/{id}/test
pub async fn test_existing(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<TestContainerClusterResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.manage")?;

    let select_sql = format!("SELECT {CLUSTER_MODEL_COLS} FROM container_clusters WHERE id = $1");
    let existing: ContainerCluster = sqlx::query_as(&select_sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("container_cluster {id} not found")))?;

    let registries = load_existing_reg_inputs(&state.db, id).await?;
    let (_, profile_plan) = parse_and_validate_image_profile(Some(&existing.image_profile))?;
    let result =
        run_and_persist_existing_probe(&state, &existing, &registries, &profile_plan).await?;
    Ok(Json(result))
}

fn validate_prepull_preconditions(kind: &str, profile: &ImageProfilePlan) -> AppResult<()> {
    if kind != "docker_host" {
        return Err(AppError::Validation(format!(
            "仅 docker_host 容器集群支持宿主机预拉取镜像（当前类型: {kind}）"
        )));
    }
    if profile.pull_policy == ImagePullPolicy::Never
        || profile.image_auth_policy == ImageAuthPolicy::LocalOnly
    {
        return Err(AppError::Validation(
            "当前集群处于离线策略（pull_policy=never 或 image_auth_policy=local_only），禁止在线预拉取".to_string(),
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
                        "当前集群所有预检镜像均已就绪或已跳过，无需预拉取".to_string(),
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
            "未指定要预拉取的镜像，且当前集群未配置预检清单或工具镜像".to_string(),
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

/// POST /api/clusters/{id}/prepull
pub async fn prepull_images(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Json(req): Json<PrepullImagesRequest>,
) -> AppResult<Json<PrepullImagesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.manage")?;

    let select_sql = format!("SELECT {CLUSTER_MODEL_COLS} FROM container_clusters WHERE id = $1");
    let existing: ContainerCluster = sqlx::query_as(&select_sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("container_cluster {id} not found")))?;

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
        existing.default_registry_id,
        &registries,
    )
    .await?;
    let ws_mode = parse_workspace_mode(&existing.workspace_mode, &existing.workspace_config)
        .map_err(AppError::Validation)?;

    let (probe_res, host_opt, auth_ctx, effective_adapter) = run_connectivity_probe_with_auth(
        &state,
        &existing.kind,
        existing.docker_host.as_deref(),
        &existing.auth_mode,
        &existing.runtime_adapter,
        existing.credential_id,
        existing.ssh_host_id,
        existing.k8s_namespace.as_deref(),
        &existing.allowed_namespaces,
        &ws_mode,
        &existing.scope,
        existing.project_id,
    )
    .await?;

    if !probe_res.ok {
        return Err(AppError::Validation(format!(
            "宿主机连通性未就绪，无法执行预拉取：{}",
            probe_res.message
        )));
    }

    let auth_mode_enum = parse_auth_mode(&existing.auth_mode)
        .unwrap_or(sunmao_engine::clients::docker::DockerAuthMode::None);
    let configured_adapter = parse_runtime_adapter(&existing.runtime_adapter).unwrap_or(RuntimeAdapter::Auto);
    let recommended_adapter = parse_runtime_adapter(&effective_adapter)
        .ok()
        .filter(|a| *a != RuntimeAdapter::Auto);
    let adapter_enum =
        RuntimeAdapter::resolve_effective(configured_adapter, recommended_adapter, auth_mode_enum);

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
    let refreshed =
        run_and_persist_existing_probe(&state, &existing, &registries, &profile_plan).await?;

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
        "prepull_cluster_images",
        "container_cluster",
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

    let mut script_targets: Vec<String> = static_images.iter().map(|s| s.image.clone()).collect();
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

    let (export_script, import_script) =
        build_offline_migration_script(&script_targets, target_platform, Some(effective_adapter));
    (static_images, dynamic_artifacts, export_script, import_script)
}

/// GET /api/clusters/{id}/pipeline-images
pub async fn pipeline_images(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<EnvPipelineImagesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.read")?;

    let select_sql = format!("SELECT {CLUSTER_MODEL_COLS} FROM container_clusters WHERE id = $1");
    let existing: ContainerCluster = sqlx::query_as(&select_sql)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("container_cluster {id} not found")))?;

    let (_, profile_plan) = parse_and_validate_image_profile(Some(&existing.image_profile))?;
    let registries = load_existing_reg_inputs(&state.db, id).await?;
    let (binding_plans, _) =
        load_env_registry_plans_and_creds(&state.db, existing.default_registry_id, &registries)
            .await?;

    let (target_platform, cached_adapter, cached_status_map) =
        cached_image_status_map(existing.last_test_details.as_ref());
    let platform = target_platform.or_else(|| {
        if existing.kind == "docker_host" && existing.auth_mode == "local" {
            Some(normalize_target_platform(std::env::consts::ARCH))
        } else {
            None
        }
    });
    let effective_adapter = cached_adapter.unwrap_or_else(|| existing.runtime_adapter.clone());

    let include_default = existing.is_default && existing.enabled;
    let all_pipelines: Vec<(String, Uuid, serde_json::Value)> =
        sqlx::query_as("SELECT name, project_id, definition FROM pipelines ORDER BY name ASC")
            .fetch_all(&state.db)
            .await?;

    let defaults = PipelineImageDefaults::from(&state.config_manager.current().executor);
    let mut matched_count = 0usize;
    let mut per_pipeline_items = Vec::new();
    for (p_name, p_project_id, def_val) in &all_pipelines {
        let Ok(def) = PipelineDef::from_json(def_val) else {
            continue;
        };
        let build_cluster = def.effective_build_cluster().map(str::trim);
        let is_match = build_cluster == Some(existing.name.as_str())
            || (include_default && build_cluster.is_none_or(|s| s.is_empty()));
        if !is_match {
            continue;
        }
        matched_count += 1;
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
        pipeline_count: matched_count,
        static_images,
        dynamic_artifacts,
        offline_export_script,
        offline_import_script,
    }))
}

async fn collect_cluster_pipeline_references(
    db: &sqlx::PgPool,
    cluster_name: &str,
) -> AppResult<Vec<AssetReferenceItem>> {
    let rows: Vec<(Uuid, String, String, serde_json::Value)> = sqlx::query_as(
        "SELECT pl.id, pl.name, p.name, pl.definition \
         FROM pipelines pl JOIN projects p ON p.id = pl.project_id \
         ORDER BY p.name, pl.name",
    )
    .fetch_all(db)
    .await?;

    let mut refs = Vec::new();
    for (pl_id, pl_name, proj_name, def_json) in rows {
        if let Ok(def) = PipelineDef::from_json(&def_json) {
            if def.referenced_cluster_names().iter().any(|c| c == cluster_name) {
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

/// GET /api/clusters/{id}/references
pub async fn references(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<AssetReferencesResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.read")?;
    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM container_clusters WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(name) = name else {
        return Err(AppError::NotFound(format!("container_cluster {id} not found")));
    };
    let references = collect_cluster_pipeline_references(&state.db, &name).await?;
    Ok(Json(AssetReferencesResponse {
        resource_type: "container_cluster".to_string(),
        resource_id: id,
        resource_name: name,
        references,
    }))
}

/// DELETE /api/clusters/{id}
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    Query(query): Query<DeleteClusterQuery>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "cluster.manage")?;

    let existing: Option<(String, String)> =
        sqlx::query_as("SELECT name, kind FROM container_clusters WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;

    let Some((cluster_name, kind)) = existing else {
        return Err(AppError::NotFound(format!("container_cluster {id} not found")));
    };

    if kind == "in_cluster_kubernetes" {
        return Err(AppError::Conflict(
            "本集群内建记录 (in_cluster_kubernetes) 不允许删除，如需停用可将其 enabled 设为 false".into(),
        ));
    }

    if !query.force {
        let refs = collect_cluster_pipeline_references(&state.db, &cluster_name).await?;
        if !refs.is_empty() {
            let names: Vec<String> = refs.into_iter().map(|r| r.name).collect();
            return Err(AppError::Conflict(format!(
                "容器集群「{}」正被以下流水线引用：{}（确认强删请加 force=true）",
                cluster_name,
                names.join("、")
            )));
        }
    }

    sqlx::query("DELETE FROM container_clusters WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let actor = auth
        .as_ref()
        .map(|e| e.0.username.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "delete_container_cluster",
        "container_cluster",
        Some(&id.to_string()),
        &actor,
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}
