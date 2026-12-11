//! 镜像仓库连通与鉴权探测（Docker Registry v2 API）及执行环境-仓库关联辅助
//!
//! 供 `POST /api/credentials/{id}/test`、`environments.rs` CRUD/预检与 `credentials.rs` 引用校验共用。

use std::collections::{HashMap, HashSet};
use std::time::Duration;
use uuid::Uuid;

use sunmao_engine::clients::docker::{
    self, DockerAuthContext, ImageAuthPolicy, ImageProfilePlan, ImagePullPolicy,
    RegistryBindingPlan, ResolvedAuth, RuntimeAdapter,
};
use sunmao_shared::dto::{
    ClusterRegistryBindingInput, ClusterRegistryBindingResponse, EnvDiagnosticCheck, EnvDiagnostics,
    EnvFixCommand, EnvImageCheck, ImageProfile, TestContainerClusterResponse, TestRegistryResponse,
};
use sunmao_shared::error::{AppError, AppResult};

#[derive(sqlx::FromRow)]
struct ClusterRegistryJoinRow {
    cluster_id: Uuid,
    registry_id: Uuid,
    registry_name: String,
    registry_kind: String,
    endpoint: String,
    credential_id: Option<Uuid>,
    credential_name: Option<String>,
    repo_prefix: String,
    priority: i32,
}

/// 校验容器集群绑定的默认制品仓库与关联仓库列表（必须存在、`kind == 'oci'`、且与集群作用域兼容）
pub async fn validate_registry_bindings(
    db: &sqlx::PgPool,
    cluster_scope: &str,
    cluster_project_id: Option<Uuid>,
    default_registry_id: Option<Uuid>,
    bindings: &[ClusterRegistryBindingInput],
) -> AppResult<Vec<ClusterRegistryBindingInput>> {
    let mut normalized: Vec<ClusterRegistryBindingInput> = Vec::with_capacity(bindings.len());
    let mut seen_pairs: HashSet<(Uuid, String)> = HashSet::new();
    let mut all_ids: Vec<Uuid> = Vec::new();

    if let Some(rid) = default_registry_id {
        all_ids.push(rid);
    }
    for b in bindings {
        let prefix = b.repo_prefix.trim().trim_matches('/').to_string();
        if prefix.contains("..") || prefix.contains(char::is_whitespace) {
            return Err(AppError::Validation(format!(
                "非法的 repo_prefix '{}'",
                b.repo_prefix
            )));
        }
        if seen_pairs.insert((b.registry_id, prefix.clone())) {
            all_ids.push(b.registry_id);
            normalized.push(ClusterRegistryBindingInput {
                registry_id: b.registry_id,
                repo_prefix: prefix,
                priority: b.priority,
            });
        }
    }

    let mut checked: HashSet<Uuid> = HashSet::new();
    for rid in all_ids {
        if !checked.insert(rid) {
            continue;
        }
        let row: Option<(String, String, String, Option<Uuid>)> = sqlx::query_as(
            "SELECT name, kind, scope, project_id FROM artifact_registries WHERE id = $1",
        )
        .bind(rid)
        .fetch_optional(db)
        .await?;
        let Some((reg_name, reg_kind, reg_scope, reg_pid)) = row else {
            return Err(AppError::Validation(format!(
                "关联制品仓库 {rid} 不存在"
            )));
        };
        if reg_kind != "oci" {
            return Err(AppError::Validation(format!(
                "制品仓库 '{reg_name}' 类型为 '{reg_kind}'，容器集群仅支持绑定 oci 镜像仓库"
            )));
        }
        let scope_ok = reg_scope == "global"
            || (cluster_scope == "project" && cluster_project_id.is_some() && reg_pid == cluster_project_id);
        if !scope_ok {
            return Err(AppError::Forbidden(format!(
                "制品仓库 '{reg_name}' 属于其他项目或私有作用域，不能绑定到当前容器集群"
            )));
        }
    }

    Ok(normalized)
}

/// 在事务内同步 `container_cluster_registries` 关联表
pub async fn sync_env_registries(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cluster_id: Uuid,
    bindings: &[ClusterRegistryBindingInput],
) -> AppResult<()> {
    sqlx::query("DELETE FROM container_cluster_registries WHERE cluster_id = $1")
        .bind(cluster_id)
        .execute(&mut **tx)
        .await?;

    for b in bindings {
        sqlx::query(
            "INSERT INTO container_cluster_registries (cluster_id, registry_id, repo_prefix, priority) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(cluster_id)
        .bind(b.registry_id)
        .bind(&b.repo_prefix)
        .bind(b.priority)
        .execute(&mut **tx)
        .await?;
    }

    Ok(())
}

/// 批量查询容器集群关联的制品仓库列表（脱敏摘要）
pub async fn fetch_env_registries_map(
    db: &sqlx::PgPool,
    cluster_ids: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<ClusterRegistryBindingResponse>>> {
    let mut map: HashMap<Uuid, Vec<ClusterRegistryBindingResponse>> = HashMap::new();
    if cluster_ids.is_empty() {
        return Ok(map);
    }

    let rows: Vec<ClusterRegistryJoinRow> = sqlx::query_as(
        "SELECT r.cluster_id, r.registry_id, ar.name AS registry_name, ar.kind AS registry_kind, \
                ar.endpoint, ar.credential_id, c.name AS credential_name, r.repo_prefix, r.priority \
         FROM container_cluster_registries r \
         JOIN artifact_registries ar ON ar.id = r.registry_id \
         LEFT JOIN credentials c ON c.id = ar.credential_id \
         WHERE r.cluster_id = ANY($1) \
         ORDER BY r.priority ASC, ar.name ASC",
    )
    .bind(cluster_ids)
    .fetch_all(db)
    .await?;

    for r in rows {
        map.entry(r.cluster_id)
            .or_default()
            .push(ClusterRegistryBindingResponse {
                registry_id: r.registry_id,
                registry_name: r.registry_name,
                registry_kind: r.registry_kind,
                endpoint: r.endpoint,
                has_credential: r.credential_id.is_some(),
                credential_name: r.credential_name,
                repo_prefix: r.repo_prefix,
                priority: r.priority,
            });
    }

    Ok(map)
}

/// 在宿主连通性探测通过后，追加关联镜像仓库的 `registry_login` 预检项
pub async fn append_registry_login_checks(
    db: &sqlx::PgPool,
    result: &mut TestContainerClusterResponse,
    default_registry_id: Option<Uuid>,
    registry_ids: &[Uuid],
) {
    if !result.ok {
        return;
    }

    let mut ordered_ids: Vec<Uuid> = Vec::new();
    let mut seen: HashSet<Uuid> = HashSet::new();
    if let Some(rid) = default_registry_id {
        if seen.insert(rid) {
            ordered_ids.push(rid);
        }
    }
    for &rid in registry_ids {
        if seen.insert(rid) {
            ordered_ids.push(rid);
        }
    }
    if ordered_ids.is_empty() {
        return;
    }

    let diag = result.diagnostics.get_or_insert_with(|| EnvDiagnostics {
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

    let mut any_failed = false;
    for rid in ordered_ids {
        match probe_artifact_registry_oci(db, rid).await {
            Ok(reg_res) => {
                let reg_label = reg_res
                    .registry
                    .clone()
                    .unwrap_or_else(|| rid.to_string());
                diag.checks.push(EnvDiagnosticCheck {
                    key: format!("registry_login:{rid}"),
                    label: format!("镜像仓库连通与鉴权 ({reg_label})"),
                    status: if reg_res.ok { "ok" } else { "fail" }.to_string(),
                    detail: reg_res.message.clone(),
                });
                if !reg_res.ok {
                    any_failed = true;
                    diag.fix_commands.push(EnvFixCommand {
                        title: format!("检查镜像仓库 '{reg_label}' 账号、密码与 TLS 证书"),
                        command: format!(
                            "curl -vk https://{}/v2/",
                            reg_label.trim_start_matches("https://").trim_start_matches("http://")
                        ),
                    });
                }
            }
            Err(err) => {
                any_failed = true;
                diag.checks.push(EnvDiagnosticCheck {
                    key: format!("registry_login:{rid}"),
                    label: "镜像仓库连通与鉴权".to_string(),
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

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) struct LoadedRegistryCred {
    pub credential_id: Uuid,
    pub credential_name: String,
    pub registry: String,
    pub repo_prefix: String,
    pub auth_mode: String,
    pub username: String,
    pub password: String,
    pub tls_verify: bool,
    pub ca_cert: Option<String>,
}

/// 按项目/全局作用域批量查询步骤显式凭证的 `registry` 域名与存在性（零解密，不泄露敏感信息）
pub(crate) async fn load_explicit_cred_hosts(
    db: &sqlx::PgPool,
    project_id: Option<Uuid>,
    specs: &[sunmao_shared::PipelineImageSpec],
) -> AppResult<(HashMap<String, Option<String>>, HashSet<String>)> {
    let names: Vec<String> = specs
        .iter()
        .filter_map(|s| s.explicit_credential.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("${"))
        .map(str::to_string)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    if names.is_empty() {
        return Ok((HashMap::new(), HashSet::new()));
    }

    let rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT name, data FROM credentials \
         WHERE name = ANY($1) \
           AND (scope = 'global' OR ($2::uuid IS NOT NULL AND scope = 'project' AND project_id = $2))",
    )
    .bind(&names)
    .bind(project_id)
    .fetch_all(db)
    .await?;

    let mut host_map = HashMap::new();
    let mut found_names = HashSet::new();
    for (name, data) in rows {
        found_names.insert(name.clone());
        let host = data
            .get("registry")
            .or_else(|| data.get("account_url"))
            .and_then(|v| v.as_str())
            .map(docker::normalize_registry_host_token)
            .filter(|s| !s.is_empty());
        host_map.insert(name, host);
    }

    let missing: HashSet<String> = names
        .into_iter()
        .filter(|n| !found_names.contains(n))
        .collect();
    Ok((host_map, missing))
}

pub(crate) fn specs_to_pipeline_inputs(
    specs: Vec<sunmao_shared::PipelineImageSpec>,
    explicit_hosts: &HashMap<String, Option<String>>,
) -> Vec<docker::PipelineImageInput> {
    specs
        .into_iter()
        .map(|s| {
            let explicit_host = s
                .explicit_credential
                .as_deref()
                .and_then(|c| explicit_hosts.get(c.trim()).cloned().flatten());
            docker::PipelineImageInput {
                step_name: s.step_name,
                step_type: s.step_type,
                role: s.role,
                raw_image: s.raw_image,
                is_default_slot: s.is_default_slot,
                explicit_credential: s.explicit_credential,
                explicit_credential_host: explicit_host,
                pull_policy: s.pull_policy,
                is_build_artifact: s.is_build_artifact,
            }
        })
        .collect()
}

/// 从 `execution_environments.last_test_details` 提取 `(target_platform, cached_adapter, 镜像->预检状态映射)`
pub(crate) fn cached_image_status_map(
    last_test_details: Option<&serde_json::Value>,
) -> (Option<String>, Option<String>, HashMap<String, String>) {
    let Some(val) = last_test_details else {
        return (None, None, HashMap::new());
    };
    let Ok(diag) = serde_json::from_value::<EnvDiagnostics>(val.clone()) else {
        return (None, None, HashMap::new());
    };
    let adapter = diag
        .effective_adapter
        .or(diag.recommended_adapter)
        .filter(|s| !s.trim().is_empty() && s != "auto");
    let mut status_map = HashMap::new();
    for chk in diag.image_checks {
        if !chk.resolved_image.trim().is_empty() {
            status_map.insert(chk.resolved_image.clone(), chk.status.clone());
        }
        if !chk.image.trim().is_empty() {
            status_map.entry(chk.image).or_insert(chk.status);
        }
    }
    (diag.target_platform, adapter, status_map)
}

/// 校验并归一化环境 `image_profile` JSONB（白名单拒绝空白/控制字符/`..`/非法策略），返回清洗后 JSONB 与规划结构体
pub fn parse_and_validate_image_profile(
    raw: Option<&serde_json::Value>,
) -> AppResult<(serde_json::Value, ImageProfilePlan)> {
    let Some(val) = raw else {
        return Ok((serde_json::json!({}), ImageProfilePlan::default()));
    };
    if val.is_null() {
        return Ok((serde_json::json!({}), ImageProfilePlan::default()));
    }
    let obj = val
        .as_object()
        .ok_or_else(|| AppError::Validation("image_profile 必须是 JSON 对象".to_string()))?;
    if obj.is_empty() {
        return Ok((serde_json::json!({}), ImageProfilePlan::default()));
    }

    let dto: ImageProfile = serde_json::from_value(val.clone())
        .map_err(|e| AppError::Validation(format!("image_profile 字段格式无效: {e}")))?;

    let image_auth_policy_enum =
        docker::parse_image_auth_policy(&dto.image_auth_policy).map_err(AppError::Validation)?;
    let pull_policy_enum =
        docker::parse_image_pull_policy(&dto.pull_policy).map_err(AppError::Validation)?;

    let clean_opt = |opt: Option<String>| -> Option<String> {
        opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    let clean_git = clean_opt(dto.git_clone_image);
    let clean_kaniko = clean_opt(dto.kaniko_image);
    let clean_helm = clean_opt(dto.helm_image);
    let clean_build = clean_opt(dto.default_build_image);
    let clean_runtime = clean_opt(dto.default_runtime_image);

    let mut clean_aliases = HashMap::new();
    for (k, v) in dto.image_aliases {
        let ks = k.trim().to_string();
        let vs = v.trim().to_string();
        if !ks.is_empty() && !vs.is_empty() {
            clean_aliases.insert(ks, vs);
        }
    }

    let mut clean_mirrors = HashMap::new();
    for (k, v) in dto.registry_mirrors {
        let host = docker::normalize_registry_host_token(&k);
        let target = v.trim().trim_end_matches('/').to_string();
        if !host.is_empty() && !target.is_empty() {
            clean_mirrors.insert(host, target);
        }
    }

    let mut seen_req = HashSet::new();
    let mut clean_required = Vec::new();
    for item in dto.required_images {
        let trimmed = item.trim().to_string();
        if !trimmed.is_empty() && seen_req.insert(trimmed.clone()) {
            clean_required.push(trimmed);
        }
    }

    let mut clean_helm_images = HashMap::new();
    for (k, v) in dto.helm_images {
        let kt = k.trim().to_string();
        let vt = v.trim().to_string();
        if !kt.is_empty() && !vt.is_empty() {
            clean_helm_images.insert(kt, vt);
        }
    }

    let mut plan = ImageProfilePlan {
        image_auth_policy: image_auth_policy_enum,
        pull_policy: pull_policy_enum,
        git_clone_image: clean_git,
        kaniko_image: clean_kaniko,
        helm_image: clean_helm,
        helm_images: clean_helm_images,
        default_build_image: clean_build,
        default_runtime_image: clean_runtime,
        image_aliases: clean_aliases,
        registry_mirrors: clean_mirrors,
        required_images: clean_required,
    };
    docker::validate_image_profile_plan(&mut plan).map_err(AppError::Validation)?;

    let sanitized = ImageProfile {
        image_auth_policy: plan.image_auth_policy.as_str().to_string(),
        pull_policy: plan.pull_policy.as_str().to_string(),
        git_clone_image: plan.git_clone_image.clone(),
        kaniko_image: plan.kaniko_image.clone(),
        helm_image: plan.helm_image.clone(),
        helm_images: plan.helm_images.clone(),
        default_build_image: plan.default_build_image.clone(),
        default_runtime_image: plan.default_runtime_image.clone(),
        image_aliases: plan.image_aliases.clone(),
        registry_mirrors: plan.registry_mirrors.clone(),
        required_images: plan.required_images.clone(),
    };
    let json_val = serde_json::to_value(&sanitized)
        .map_err(|e| AppError::Internal(format!("序列化 image_profile 失败: {e}")))?;
    Ok((json_val, plan))
}

/// 批量加载容器集群关联制品仓库与纯规划摘要（供诊断与预拉取复用，不回传明文给前端）
pub(crate) async fn load_env_registry_plans_and_creds(
    db: &sqlx::PgPool,
    default_registry_id: Option<Uuid>,
    bindings: &[ClusterRegistryBindingInput],
) -> AppResult<(Vec<RegistryBindingPlan>, HashMap<String, LoadedRegistryCred>)> {
    let mut ordered: Vec<(Uuid, String, i32, bool)> = Vec::new();
    for b in bindings {
        ordered.push((
            b.registry_id,
            b.repo_prefix.trim().trim_matches('/').to_string(),
            b.priority,
            default_registry_id == Some(b.registry_id),
        ));
    }
    if let Some(def_id) = default_registry_id {
        if !ordered.iter().any(|(id, _, _, _)| *id == def_id) {
            ordered.push((def_id, String::new(), 100, true));
        }
    }
    if ordered.is_empty() {
        return Ok((vec![], HashMap::new()));
    }

    let ids: Vec<Uuid> = ordered
        .iter()
        .map(|(id, _, _, _)| *id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    #[derive(sqlx::FromRow)]
    struct RegWithCredRow {
        id: Uuid,
        name: String,
        endpoint: String,
        tls_verify: bool,
        ca_cert: Option<String>,
        credential_id: Option<Uuid>,
        credential_name: Option<String>,
        cred_data: Option<serde_json::Value>,
    }

    let rows: Vec<RegWithCredRow> = sqlx::query_as(
        "SELECT ar.id, ar.name, ar.endpoint, ar.tls_verify, ar.ca_cert, \
                ar.credential_id, c.name AS credential_name, c.data AS cred_data \
         FROM artifact_registries ar \
         LEFT JOIN credentials c ON c.id = ar.credential_id \
         WHERE ar.id = ANY($1) AND ar.kind = 'oci'",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;

    let enc_key = sunmao_shared::crypto::load_encryption_key();
    let mut by_id: HashMap<Uuid, RegWithCredRow> = HashMap::new();
    for mut row in rows {
        if let Some(ref key) = enc_key {
            if let Some(ref mut data) = row.cred_data {
                sunmao_shared::crypto::decrypt_sensitive_fields(data, key)
                    .map_err(|e| AppError::Internal(format!("Failed to decrypt credential: {e}")))?;
            }
        }
        by_id.insert(row.id, row);
    }

    let mut plans = Vec::new();
    let mut cred_map = HashMap::new();
    for (rid, prefix, priority, is_default) in ordered {
        let Some(row) = by_id.get(&rid) else {
            continue;
        };
        let registry = docker::normalize_registry_host_token(&row.endpoint);
        if registry.is_empty() {
            continue;
        }
        let (auth_mode, username, password) = if let Some(ref data) = row.cred_data {
            let am = data
                .get("auth_mode")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("credentials")
                .to_string();
            let u = data
                .get("username")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let p = data
                .get("password")
                .or_else(|| data.get("token"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            (am, u, p)
        } else {
            ("anonymous".to_string(), String::new(), String::new())
        };
        let is_anonymous = auth_mode == "anonymous" || username.is_empty() || password.is_empty();
        let label = row
            .credential_name
            .clone()
            .unwrap_or_else(|| row.name.clone());

        plans.push(RegistryBindingPlan {
            credential_id: rid.to_string(),
            credential_name: label.clone(),
            registry_host: registry.clone(),
            repo_prefix: prefix.clone(),
            priority,
            is_default,
            is_anonymous,
        });
        cred_map.entry(rid.to_string()).or_insert_with(|| LoadedRegistryCred {
            credential_id: row.credential_id.unwrap_or(rid),
            credential_name: label,
            registry,
            repo_prefix: prefix,
            auth_mode,
            username,
            password,
            tls_verify: row.tls_verify,
            ca_cert: row
                .ca_cert
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        });
    }

    Ok((plans, cred_map))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ManifestProbeOutcome {
    Pullable(String),
    AuthFailed(String),
    NotFound(String),
    RateLimited(String),
    TlsError(String),
    NetworkError(String),
}

fn build_registry_http_client(
    tls_verify: bool,
    ca_cert: Option<&str>,
    timeout_secs: u64,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(timeout_secs));
    if !tls_verify {
        builder = builder.danger_accept_invalid_certs(true);
    }
    if let Some(pem) = ca_cert.map(str::trim).filter(|s| !s.is_empty()) {
        let cert = reqwest::Certificate::from_pem(pem.as_bytes())
            .map_err(|e| format!("自定义 CA 证书 PEM 解析失败: {e}"))?;
        builder = builder.add_root_certificate(cert);
    }
    builder
        .build()
        .map_err(|e| format!("构建 HTTP 客户端失败: {e}"))
}

fn classify_reqwest_error(registry_host: &str, err: &reqwest::Error) -> ManifestProbeOutcome {
    let raw = err.to_string();
    let lower = raw.to_ascii_lowercase();
    if lower.contains("certificate")
        || lower.contains("x509")
        || lower.contains("unknown issuer")
        || lower.contains("self-signed")
        || lower.contains("self signed")
        || lower.contains("tls")
    {
        ManifestProbeOutcome::TlsError(format!("镜像仓库 '{registry_host}' TLS 证书校验失败: {raw}"))
    } else {
        ManifestProbeOutcome::NetworkError(format!("无法访问镜像仓库 '{registry_host}': {raw}"))
    }
}

async fn probe_registry_manifest(
    norm: &docker::NormalizedImageRef,
    cred: Option<&LoadedRegistryCred>,
) -> ManifestProbeOutcome {
    let tls_verify = cred.map(|c| c.tls_verify).unwrap_or(true);
    let ca_cert = cred.and_then(|c| c.ca_cert.as_deref());
    let client = match build_registry_http_client(tls_verify, ca_cert, 8) {
        Ok(c) => c,
        Err(msg) => return ManifestProbeOutcome::TlsError(msg),
    };

    let base_url = if docker::hosts_match(&norm.registry_host, "docker.io") {
        "https://registry-1.docker.io".to_string()
    } else {
        normalize_registry_base(&norm.registry_host)
    };
    let reference = norm
        .digest
        .as_deref()
        .or(norm.tag.as_deref())
        .unwrap_or("latest");
    let manifest_url = format!("{base_url}/v2/{}/manifests/{reference}", norm.repository);
    let accept_val = "application/vnd.oci.image.manifest.v1+json, application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.v2+json, application/vnd.docker.distribution.manifest.list.v2+json";

    let initial = match client
        .head(&manifest_url)
        .header(reqwest::header::ACCEPT, accept_val)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return classify_reqwest_error(&norm.registry_host, &e),
    };

    let code = initial.status().as_u16();
    if initial.status().is_success() {
        return ManifestProbeOutcome::Pullable(format!(
            "仓库 Manifest 可达（HTTP {code}）"
        ));
    }

    if code == 401 {
        let www_auth = initial
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let has_login = cred.is_some_and(|c| c.auth_mode != "anonymous" && !c.username.is_empty());

        let retry = if let Some((realm, service, scope)) = parse_bearer_challenge(&www_auth) {
            let mut token_req = client.get(&realm);
            let mut query_params: Vec<(&str, String)> = Vec::new();
            if let Some(svc) = service {
                query_params.push(("service", svc));
            }
            let effective_scope = scope.unwrap_or_else(|| format!("repository:{}:pull", norm.repository));
            query_params.push(("scope", effective_scope));
            token_req = token_req.query(&query_params);
            if has_login {
                if let Some(c) = cred {
                    token_req = token_req.basic_auth(&c.username, Some(&c.password));
                }
            }
            let token_resp = match token_req.send().await {
                Ok(r) => r,
                Err(e) => return classify_reqwest_error(&norm.registry_host, &e),
            };
            if !token_resp.status().is_success() {
                let tcode = token_resp.status().as_u16();
                return ManifestProbeOutcome::AuthFailed(format!(
                    "仓库 '{}' Token 鉴权失败（HTTP {tcode}）",
                    norm.registry_host
                ));
            }
            let token_json: serde_json::Value = token_resp.json().await.unwrap_or_default();
            let bearer = token_json
                .get("token")
                .or_else(|| token_json.get("access_token"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if bearer.is_empty() {
                return ManifestProbeOutcome::AuthFailed(format!(
                    "仓库 '{}' Token 响应缺少 token 字段",
                    norm.registry_host
                ));
            }
            match client
                .head(&manifest_url)
                .header(reqwest::header::ACCEPT, accept_val)
                .bearer_auth(bearer)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => return classify_reqwest_error(&norm.registry_host, &e),
            }
        } else if has_login {
            let c = cred.expect("has_login checked");
            match client
                .head(&manifest_url)
                .header(reqwest::header::ACCEPT, accept_val)
                .basic_auth(&c.username, Some(&c.password))
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => return classify_reqwest_error(&norm.registry_host, &e),
            }
        } else {
            return ManifestProbeOutcome::AuthFailed(format!(
                "仓库 '{}' 需要登录凭证（HTTP 401）",
                norm.registry_host
            ));
        };

        let retry_code = retry.status().as_u16();
        if retry.status().is_success() {
            return ManifestProbeOutcome::Pullable(format!(
                "仓库 Manifest 与鉴权可达（HTTP {retry_code}）"
            ));
        }
        return match retry_code {
            401 | 403 => ManifestProbeOutcome::AuthFailed(format!(
                "仓库 '{}' 鉴权未通过或无拉取权限（HTTP {retry_code}）",
                norm.registry_host
            )),
            404 => ManifestProbeOutcome::NotFound(format!(
                "仓库 '{}' 中未找到镜像 Manifest（HTTP 404）",
                norm.registry_host
            )),
            429 => ManifestProbeOutcome::RateLimited(format!(
                "仓库 '{}' 请求限流（HTTP 429）",
                norm.registry_host
            )),
            _ => ManifestProbeOutcome::NetworkError(format!(
                "仓库 '{}' Manifest 探测返回 HTTP {retry_code}",
                norm.registry_host
            )),
        };
    }

    match code {
        403 => ManifestProbeOutcome::AuthFailed(format!(
            "仓库 '{}' 访问被拒绝（HTTP 403）",
            norm.registry_host
        )),
        404 => ManifestProbeOutcome::NotFound(format!(
            "仓库 '{}' 中未找到镜像 Manifest（HTTP 404）",
            norm.registry_host
        )),
        429 => ManifestProbeOutcome::RateLimited(format!(
            "仓库 '{}' 请求限流（HTTP 429）",
            norm.registry_host
        )),
        _ => ManifestProbeOutcome::NetworkError(format!(
            "仓库 '{}' Manifest 探测返回异常 HTTP {code}",
            norm.registry_host
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageFixReason {
    OfflineMissing,
    TlsCert,
    Auth,
    NotFound,
    RateLimited,
    Network,
}

pub(crate) fn build_image_fix_commands(
    env_kind: &str,
    adapter: Option<&str>,
    remote_user: Option<&str>,
    target_platform: Option<&str>,
    original_image: &str,
    effective_image: &str,
    registry_host: &str,
    reason: ImageFixReason,
) -> Vec<EnvFixCommand> {
    let platform = target_platform
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("linux/amd64");
    let adapter_lower = adapter
        .map(|a| a.to_ascii_lowercase())
        .unwrap_or_default();
    let is_podman = adapter_lower.contains("podman");
    let runtime_bin = if is_podman { "podman" } else { "docker" };
    let is_rootless = is_podman
        && !adapter_lower.contains("sudo")
        && remote_user
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .is_some_and(|u| u != "root");

    let mut cmds = Vec::new();
    let offline_export_cmd = format!(
        "# 1. 在联网机器按目标架构拉取并导出\ndocker pull --platform {platform} {original_image}\ndocker save -o sunmao-image.tar {original_image}\n# 2. 拷贝到目标节点导入\n{runtime_bin} load -i sunmao-image.tar"
    );

    if env_kind == "kubernetes" {
        if matches!(reason, ImageFixReason::Auth) {
            cmds.push(EnvFixCommand {
                title: "在 K8s 目标命名空间配置 imagePullSecret".to_string(),
                command: format!(
                    "kubectl create secret docker-registry regcred \\\n  --docker-server={registry_host} \\\n  --docker-username=<USER> --docker-password=<PASS> -n <NAMESPACE>"
                ),
            });
        }
        cmds.push(EnvFixCommand {
            title: "验证 K8s 节点侧镜像拉取或预加载".to_string(),
            command: format!(
                "# 在联网环境验证 Manifest 并按节点架构导出：\ndocker manifest inspect {effective_image}\ndocker pull --platform {platform} {effective_image}"
            ),
        });
        return cmds;
    }

    match reason {
        ImageFixReason::OfflineMissing => {
            cmds.push(EnvFixCommand {
                title: format!("按目标架构 {platform} 离线导出并导入镜像"),
                command: offline_export_cmd,
            });
        }
        ImageFixReason::TlsCert => {
            if is_podman {
                let (certs_dir, registries_conf) = if is_rootless {
                    (
                        format!("~/.config/containers/certs.d/{registry_host}/ca.crt"),
                        "~/.config/containers/registries.conf",
                    )
                } else {
                    (
                        format!("/etc/containers/certs.d/{registry_host}/ca.crt"),
                        "/etc/containers/registries.conf",
                    )
                };
                cmds.push(EnvFixCommand {
                    title: if is_rootless {
                        "配置 Podman Rootless CA 证书与 registries.conf"
                    } else {
                        "配置 Podman Rootful CA 证书与 registries.conf"
                    }
                    .to_string(),
                    command: format!(
                        "mkdir -p $(dirname {certs_dir}) && cp registry-ca.crt {certs_dir}\n# 若需自签/Mirror 重写，检查 {registries_conf} 中 [[registry]] 配置：\n# [[registry]]\n# location = \"{registry_host}\"\n# insecure = true"
                    ),
                });
            } else {
                cmds.push(EnvFixCommand {
                    title: "安装 Docker 私有仓库 CA 证书".to_string(),
                    command: format!(
                        "sudo mkdir -p /etc/docker/certs.d/{registry_host}\nsudo cp registry-ca.crt /etc/docker/certs.d/{registry_host}/ca.crt"
                    ),
                });
            }
            cmds.push(EnvFixCommand {
                title: format!("或改用离线导入（{platform}）"),
                command: offline_export_cmd,
            });
        }
        ImageFixReason::Auth => {
            cmds.push(EnvFixCommand {
                title: "检查环境关联凭证或配置节点显式凭证".to_string(),
                command: format!(
                    "printf '%s\\n' \"<PASSWORD>\" | {runtime_bin} login {registry_host} -u <USERNAME> --password-stdin && {runtime_bin} pull {effective_image}"
                ),
            });
        }
        ImageFixReason::NotFound => {
            cmds.push(EnvFixCommand {
                title: "核对镜像名称、Tag 与 registry_mirrors / image_aliases 映射".to_string(),
                command: format!("{runtime_bin} pull {effective_image}"),
            });
        }
        ImageFixReason::RateLimited => {
            cmds.push(EnvFixCommand {
                title: "配置 registry_mirrors 内网加速镜像或关联仓库认证凭证".to_string(),
                command: offline_export_cmd,
            });
        }
        ImageFixReason::Network => {
            cmds.push(EnvFixCommand {
                title: "排查宿主机到仓库网络，或使用离线包导入".to_string(),
                command: offline_export_cmd,
            });
        }
    }

    cmds
}

pub(crate) fn collect_preflight_images(profile: &ImageProfilePlan) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in profile
        .required_images
        .iter()
        .chain(profile.git_clone_image.iter())
        .chain(profile.kaniko_image.iter())
        .chain(profile.helm_image.iter())
        .chain(profile.default_build_image.iter())
        .chain(profile.default_runtime_image.iter())
    {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
            if out.len() >= 20 {
                break;
            }
        }
    }
    out
}

/// 在宿主机连通性与仓库凭据探测之后，追加 4 态镜像可用性预检（`READY` / `PULLABLE` / `ACTION_REQUIRED` / `SKIPPED`）
pub async fn append_image_preflight_checks(
    db: &sqlx::PgPool,
    result: &mut TestContainerClusterResponse,
    kind: &str,
    docker_host: Option<&str>,
    auth_ctx: Option<&DockerAuthContext>,
    runtime_adapter: &str,
    default_registry_id: Option<Uuid>,
    bindings: &[ClusterRegistryBindingInput],
    profile: &ImageProfilePlan,
) {
    let target_images = collect_preflight_images(profile);
    if target_images.is_empty() {
        return;
    }

    let (binding_plans, cred_map) =
        match load_env_registry_plans_and_creds(db, default_registry_id, bindings).await {
            Ok(v) => v,
            Err(e) => {
                let diag = result.diagnostics.get_or_insert_with(|| EnvDiagnostics {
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
                diag.image_checks.push(EnvImageCheck {
                    image: target_images[0].clone(),
                    resolved_image: target_images[0].clone(),
                    status: "SKIPPED".to_string(),
                    credential_name: None,
                    detail: format!("加载环境关联仓库凭证失败：{e}"),
                    fix_commands: vec![],
                });
                return;
            }
        };

    let diag = result.diagnostics.get_or_insert_with(|| EnvDiagnostics {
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
    let target_platform = diag.target_platform.clone();
    let remote_user = diag.remote_user.clone();
    let effective_adapter_str = diag
        .effective_adapter
        .as_deref()
        .unwrap_or(runtime_adapter)
        .to_string();
    let adapter_enum = docker::parse_runtime_adapter(&effective_adapter_str).unwrap_or(RuntimeAdapter::DockerSocket);

    let mut resolved_items: Vec<(String, Result<docker::ResolvedImage, String>)> = Vec::with_capacity(target_images.len());
    for raw in &target_images {
        let res = docker::resolve_image(raw, None, None, profile, &binding_plans);
        resolved_items.push((raw.clone(), res));
    }

    if kind == "host" || !result.ok {
        let reason = if kind == "host" {
            "Host 直接执行环境不使用容器镜像".to_string()
        } else {
            "执行环境连通性尚未就绪，跳过镜像预检".to_string()
        };
        for (raw, res) in resolved_items {
            let (effective, cred_label) = match res {
                Ok(r) => (
                    r.effective_image.clone(),
                    r.auth.credential_label().map(str::to_string),
                ),
                Err(_) => (raw.clone(), None),
            };
            diag.image_checks.push(EnvImageCheck {
                image: raw,
                resolved_image: effective,
                status: "SKIPPED".to_string(),
                credential_name: cred_label,
                detail: reason.clone(),
                fix_commands: vec![],
            });
        }
        return;
    }

    let is_offline = profile.pull_policy == ImagePullPolicy::Never
        || profile.image_auth_policy == ImageAuthPolicy::LocalOnly;

    if matches!(kind, "kubernetes" | "in_cluster_kubernetes") {
        for (raw, res) in resolved_items {
            let resolved = match res {
                Ok(r) => r,
                Err(err) => {
                    diag.image_checks.push(EnvImageCheck {
                        image: raw.clone(),
                        resolved_image: raw,
                        status: "ACTION_REQUIRED".to_string(),
                        credential_name: None,
                        detail: err,
                        fix_commands: vec![],
                    });
                    continue;
                }
            };
            let cred_label = resolved.auth.credential_label().map(str::to_string);
            if is_offline {
                diag.image_checks.push(EnvImageCheck {
                    image: resolved.original_image,
                    resolved_image: resolved.effective_image,
                    status: "SKIPPED".to_string(),
                    credential_name: cred_label,
                    detail: "K8s 节点本地镜像缓存无法从控制面直接探测；离线/local_only 模式请确认 Worker 节点已预加载该镜像".to_string(),
                    fix_commands: vec![],
                });
                continue;
            }
            let matched_cred = match &resolved.auth {
                ResolvedAuth::EnvBinding { credential_id, .. } => cred_map.get(credential_id),
                _ => None,
            };
            match probe_registry_manifest(&resolved.normalized_effective, matched_cred).await {
                ManifestProbeOutcome::Pullable(msg) => {
                    diag.image_checks.push(EnvImageCheck {
                        image: resolved.original_image,
                        resolved_image: resolved.effective_image,
                        status: "PULLABLE".to_string(),
                        credential_name: cred_label,
                        detail: format!("{msg}（K8s 节点实际拉取仍依赖集群网络/CA 与 ImagePullSecret）"),
                        fix_commands: vec![],
                    });
                }
                other => {
                    let (reason, msg) = match other {
                        ManifestProbeOutcome::AuthFailed(m) => (ImageFixReason::Auth, m),
                        ManifestProbeOutcome::NotFound(m) => (ImageFixReason::NotFound, m),
                        ManifestProbeOutcome::RateLimited(m) => (ImageFixReason::RateLimited, m),
                        ManifestProbeOutcome::TlsError(m) => (ImageFixReason::TlsCert, m),
                        ManifestProbeOutcome::NetworkError(m) => (ImageFixReason::Network, m),
                        ManifestProbeOutcome::Pullable(_) => unreachable!(),
                    };
                    let fixes = build_image_fix_commands(
                        kind,
                        None,
                        None,
                        target_platform.as_deref(),
                        &resolved.original_image,
                        &resolved.effective_image,
                        &resolved.normalized_effective.registry_host,
                        reason,
                    );
                    diag.image_checks.push(EnvImageCheck {
                        image: resolved.original_image,
                        resolved_image: resolved.effective_image,
                        status: "ACTION_REQUIRED".to_string(),
                        credential_name: cred_label,
                        detail: msg,
                        fix_commands: fixes,
                    });
                }
            }
        }
        return;
    }

    // local_docker / remote_docker: batch local inspect first
    let mut valid_indices: Vec<usize> = Vec::new();
    let mut candidate_groups: Vec<Vec<String>> = Vec::new();
    for (idx, (_, res)) in resolved_items.iter().enumerate() {
        if let Ok(r) = res {
            valid_indices.push(idx);
            candidate_groups.push(r.local_candidates.clone());
        }
    }

    let local_hits: Vec<Option<String>> = if candidate_groups.is_empty() {
        vec![]
    } else {
        docker::inspect_local_images(docker_host, auth_ctx, adapter_enum, &candidate_groups)
            .await
            .unwrap_or_else(|_| vec![None; candidate_groups.len()])
    };
    let mut hit_by_idx: HashMap<usize, Option<String>> = HashMap::new();
    for (pos, orig_idx) in valid_indices.into_iter().enumerate() {
        hit_by_idx.insert(orig_idx, local_hits.get(pos).cloned().unwrap_or(None));
    }

    for (idx, (raw, res)) in resolved_items.into_iter().enumerate() {
        let resolved = match res {
            Ok(r) => r,
            Err(err) => {
                diag.image_checks.push(EnvImageCheck {
                    image: raw.clone(),
                    resolved_image: raw,
                    status: "ACTION_REQUIRED".to_string(),
                    credential_name: None,
                    detail: err,
                    fix_commands: vec![],
                });
                continue;
            }
        };
        let cred_label = resolved.auth.credential_label().map(str::to_string);
        if let Some(Some(hit)) = hit_by_idx.get(&idx) {
            diag.image_checks.push(EnvImageCheck {
                image: resolved.original_image,
                resolved_image: resolved.effective_image,
                status: "READY".to_string(),
                credential_name: cred_label,
                detail: format!("宿主机本地已缓存（命中: {hit}）"),
                fix_commands: vec![],
            });
            continue;
        }

        if is_offline {
            let fixes = build_image_fix_commands(
                kind,
                Some(&effective_adapter_str),
                remote_user.as_deref(),
                target_platform.as_deref(),
                &resolved.original_image,
                &resolved.effective_image,
                &resolved.normalized_effective.registry_host,
                ImageFixReason::OfflineMissing,
            );
            diag.image_checks.push(EnvImageCheck {
                image: resolved.original_image,
                resolved_image: resolved.effective_image,
                status: "ACTION_REQUIRED".to_string(),
                credential_name: cred_label,
                detail: format!(
                    "离线/local_only 策略下宿主机缺少本地镜像（已检查: {}）",
                    resolved.local_candidates.join(", ")
                ),
                fix_commands: fixes,
            });
            continue;
        }

        let matched_cred = match &resolved.auth {
            ResolvedAuth::EnvBinding { credential_id, .. } => cred_map.get(credential_id),
            _ => None,
        };
        match probe_registry_manifest(&resolved.normalized_effective, matched_cred).await {
            ManifestProbeOutcome::Pullable(msg) => {
                diag.image_checks.push(EnvImageCheck {
                    image: resolved.original_image,
                    resolved_image: resolved.effective_image,
                    status: "PULLABLE".to_string(),
                    credential_name: cred_label,
                    detail: format!("宿主机尚未缓存；{msg}（可在构建时按需拉取或点击预拉取）"),
                    fix_commands: vec![],
                });
            }
            other => {
                let (reason, msg) = match other {
                    ManifestProbeOutcome::AuthFailed(m) => (ImageFixReason::Auth, m),
                    ManifestProbeOutcome::NotFound(m) => (ImageFixReason::NotFound, m),
                    ManifestProbeOutcome::RateLimited(m) => (ImageFixReason::RateLimited, m),
                    ManifestProbeOutcome::TlsError(m) => (ImageFixReason::TlsCert, m),
                    ManifestProbeOutcome::NetworkError(m) => (ImageFixReason::Network, m),
                    ManifestProbeOutcome::Pullable(_) => unreachable!(),
                };
                let fixes = build_image_fix_commands(
                    kind,
                    Some(&effective_adapter_str),
                    remote_user.as_deref(),
                    target_platform.as_deref(),
                    &resolved.original_image,
                    &resolved.effective_image,
                    &resolved.normalized_effective.registry_host,
                    reason,
                );
                diag.image_checks.push(EnvImageCheck {
                    image: resolved.original_image,
                    resolved_image: resolved.effective_image,
                    status: "ACTION_REQUIRED".to_string(),
                    credential_name: cred_label,
                    detail: msg,
                    fix_commands: fixes,
                });
            }
        }
    }
}

/// 探测单个 OCI 制品仓库的 `/v2/` 连通性与鉴权（零明文凭据外泄）
pub async fn probe_artifact_registry_oci(
    db: &sqlx::PgPool,
    registry_id: Uuid,
) -> AppResult<TestRegistryResponse> {
    #[derive(sqlx::FromRow)]
    struct RegProbeRow {
        endpoint: String,
        kind: String,
        tls_verify: bool,
        ca_cert: Option<String>,
        cred_data: Option<serde_json::Value>,
    }

    let row: Option<RegProbeRow> = sqlx::query_as(
        "SELECT ar.endpoint, ar.kind, ar.tls_verify, ar.ca_cert, c.data AS cred_data \
         FROM artifact_registries ar \
         LEFT JOIN credentials c ON c.id = ar.credential_id \
         WHERE ar.id = $1",
    )
    .bind(registry_id)
    .fetch_optional(db)
    .await?;

    let Some(mut row) = row else {
        return Err(AppError::NotFound(format!("artifact_registry {registry_id} not found")));
    };
    if row.kind != "oci" {
        return Err(AppError::Validation(format!(
            "制品仓库类型为 '{}'，不支持 OCI /v2/ 探测",
            row.kind
        )));
    }
    if let Some(ref mut data) = row.cred_data {
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(data, &key)
                .map_err(|e| AppError::Internal(format!("Failed to decrypt credential: {e}")))?;
        }
    }
    let (auth_mode, username, password) = if let Some(ref data) = row.cred_data {
        let am = data
            .get("auth_mode")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("credentials");
        let u = data
            .get("username")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        let p = data
            .get("password")
            .or_else(|| data.get("token"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        (am.to_string(), u.to_string(), p.to_string())
    } else {
        ("anonymous".to_string(), String::new(), String::new())
    };
    probe_oci_registry_endpoint(
        &row.endpoint,
        &auth_mode,
        &username,
        &password,
        row.tls_verify,
        row.ca_cert.as_deref(),
    )
    .await
}

/// 探测单个镜像仓库凭证的 `/v2/` 连通性与鉴权（零明文凭据外泄）
pub async fn probe_registry_credential(
    db: &sqlx::PgPool,
    cred_id: Uuid,
) -> AppResult<TestRegistryResponse> {
    let row: Option<(String, String, serde_json::Value, Vec<String>)> = sqlx::query_as(
        "SELECT c.name, c.cred_type, c.data, ct.capabilities \
         FROM credentials c JOIN credential_types ct ON ct.type_key = c.cred_type \
         WHERE c.id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await?;

    let Some((cred_name, cred_type, mut data, capabilities)) = row else {
        return Err(AppError::NotFound(format!("credential {cred_id} not found")));
    };

    if !capabilities.iter().any(|cap| cap == "registry_auth") {
        return Err(AppError::Validation(format!(
            "凭证 '{}' 类型为 '{}'，不具备 registry_auth 能力",
            cred_name, cred_type
        )));
    }

    if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
            .map_err(|e| AppError::Internal(format!("Failed to decrypt credential: {e}")))?;
    }

    probe_registry_data(&cred_name, &data).await
}

/// 根据明文镜像仓库凭证字段执行 `/v2/` 连通性与鉴权探测（供已保存测试与草稿测试共用）
pub async fn probe_registry_data(
    cred_name: &str,
    data: &serde_json::Value,
) -> AppResult<TestRegistryResponse> {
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
        .or_else(|| data.get("token"))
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

    probe_oci_registry_endpoint(&registry, auth_mode, username, password, tls_verify, ca_cert).await
}

/// 执行 Docker Registry v2 `/v2/` 握手与鉴权探测
pub async fn probe_oci_registry_endpoint(
    endpoint: &str,
    auth_mode: &str,
    username: &str,
    password: &str,
    tls_verify: bool,
    ca_cert: Option<&str>,
) -> AppResult<TestRegistryResponse> {
    let registry = endpoint.trim().to_string();
    if registry.is_empty() {
        return Err(AppError::Validation("registry endpoint is required".into()));
    }

    let client = match build_registry_http_client(tls_verify, ca_cert, 10) {
        Ok(c) => c,
        Err(msg) => {
            return Ok(TestRegistryResponse {
                ok: false,
                message: msg,
                registry: Some(registry),
                status_code: None,
            });
        }
    };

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

    #[test]
    fn test_parse_and_validate_image_profile_sanitizes_and_rejects_invalid() {
        let (empty_val, empty_plan) = parse_and_validate_image_profile(None).expect("empty ok");
        assert_eq!(empty_val, serde_json::json!({}));
        assert_eq!(empty_plan.pull_policy, ImagePullPolicy::IfNotPresent);

        let valid = serde_json::json!({
            "image_auth_policy": "explicit",
            "pull_policy": "never",
            "git_clone_image": "  harbor.corp/ci/git:v2  ",
            "registry_mirrors": {
                "https://Docker.io/": "harbor.corp/dockerhub-cache/"
            },
            "image_aliases": {
                "alpine:3.19": "harbor.corp/base/alpine:3.19"
            },
            "required_images": ["nginx:alpine", "nginx:alpine", "  "]
        });
        let (sanitized, plan) = parse_and_validate_image_profile(Some(&valid)).expect("valid profile");
        assert_eq!(plan.image_auth_policy, ImageAuthPolicy::Explicit);
        assert_eq!(plan.pull_policy, ImagePullPolicy::Never);
        assert_eq!(plan.git_clone_image.as_deref(), Some("harbor.corp/ci/git:v2"));
        assert_eq!(plan.required_images, vec!["nginx:alpine"]);
        assert_eq!(
            sanitized["registry_mirrors"]["docker.io"].as_str(),
            Some("harbor.corp/dockerhub-cache")
        );

        let bad_policy = serde_json::json!({ "image_auth_policy": "magic" });
        assert!(parse_and_validate_image_profile(Some(&bad_policy)).is_err());

        let bad_injection = serde_json::json!({ "kaniko_image": "alpine:3.19;rm -rf /" });
        assert!(parse_and_validate_image_profile(Some(&bad_injection)).is_err());
    }

    #[test]
    fn test_build_image_fix_commands_covers_platform_and_podman_ca_paths() {
        let offline = build_image_fix_commands(
            "remote_docker",
            Some("ssh_cli_docker"),
            Some("ubuntu"),
            Some("linux/arm64"),
            "nginx:alpine",
            "harbor.corp/cache/nginx:alpine",
            "harbor.corp",
            ImageFixReason::OfflineMissing,
        );
        assert_eq!(offline.len(), 1);
        assert!(offline[0].command.contains("docker pull --platform linux/arm64 nginx:alpine"));
        assert!(offline[0].command.contains("docker load -i sunmao-image.tar"));

        let rootless_podman_tls = build_image_fix_commands(
            "remote_docker",
            Some("ssh_cli_podman"),
            Some("deployer"),
            Some("linux/amd64"),
            "nginx:alpine",
            "harbor.corp:8443/lib/nginx:alpine",
            "harbor.corp:8443",
            ImageFixReason::TlsCert,
        );
        assert!(rootless_podman_tls[0]
            .command
            .contains("~/.config/containers/certs.d/harbor.corp:8443/ca.crt"));
        assert!(rootless_podman_tls[0]
            .command
            .contains("~/.config/containers/registries.conf"));

        let rootful_podman_tls = build_image_fix_commands(
            "remote_docker",
            Some("ssh_cli_podman"),
            Some("root"),
            Some("linux/amd64"),
            "nginx:alpine",
            "harbor.corp/lib/nginx:alpine",
            "harbor.corp",
            ImageFixReason::TlsCert,
        );
        assert!(rootful_podman_tls[0]
            .command
            .contains("/etc/containers/certs.d/harbor.corp/ca.crt"));
    }
}
