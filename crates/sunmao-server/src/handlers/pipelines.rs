//! Pipeline 管理 API

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use std::collections::HashMap;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::handlers::registry_probe::{
    cached_image_status_map, fetch_env_registries_map, load_env_registry_plans_and_creds,
    load_explicit_cred_hosts, parse_and_validate_image_profile, specs_to_pipeline_inputs,
};
use crate::middleware::audit::log_audit;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{require_pipeline, require_project};
use sunmao_engine::clients::docker::{
    analyze_pipeline_images, normalize_target_platform, ImageDependencyKind, ImageProfilePlan,
    RegistryBindingPlan,
};
use sunmao_shared::dto::{
    ClusterRegistryBindingInput, CreatePipelineRequest, LastBuildSummary, ListResponse,
    PaginationParams, PipelineImageAnalysisItemResponse, PipelineResponse,
    PipelineValidateEnvSummary, PipelineValidateResponse, UpdatePipelineRequest,
};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::{ContainerCluster, Pipeline};
use sunmao_shared::pipeline::{PipelineDef, PipelineImageDefaults};

/// GET /api/projects/:project_id/pipelines
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(project_id): Path<Uuid>,
    Query(pagination): Query<PaginationParams>,
) -> AppResult<Json<ListResponse<PipelineResponse>>> {
    require_project(&state.db, auth.as_ref().map(|e| &e.0), project_id, "project.read").await?;

    let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM pipelines WHERE project_id = $1")
        .bind(project_id)
        .fetch_one(&state.db)
        .await?;

    let rows = sqlx::query_as::<_, Pipeline>(
        "SELECT id, project_id, name, definition, version, created_at, updated_at FROM pipelines WHERE project_id = $1 ORDER BY created_at DESC LIMIT $2 OFFSET $3"
    )
    .bind(project_id)
    .bind(pagination.limit())
    .bind(pagination.offset())
    .fetch_all(&state.db)
    .await?;

    let ids: Vec<Uuid> = rows.iter().map(|p| p.id).collect();
    let last: Vec<LastBuildSummary> = if ids.is_empty() {
        vec![]
    } else {
        sqlx::query_as::<_, LastBuildSummary>(
            "SELECT DISTINCT ON (pipeline_id) pipeline_id, id, number, status, branch, created_at, started_at, finished_at \
             FROM builds WHERE pipeline_id = ANY($1) ORDER BY pipeline_id, created_at DESC, number DESC",
        )
        .bind(&ids)
        .fetch_all(&state.db)
        .await?
    };

    let mut map: HashMap<Uuid, LastBuildSummary> =
        last.into_iter().map(|b| (b.pipeline_id, b)).collect();
    let items = rows
        .into_iter()
        .map(|p| {
            let id = p.id;
            let mut resp = PipelineResponse::from(p);
            resp.last_build = Some(map.remove(&id));
            resp
        })
        .collect();

    Ok(Json(ListResponse { items, total: total.0, page: pagination.page, page_size: pagination.limit() }))
}

/// GET /api/pipelines/:id
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<PipelineResponse>> {
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), id, "project.read").await?;

    let pipeline = sqlx::query_as::<_, Pipeline>(
        "SELECT id, project_id, name, definition, version, created_at, updated_at FROM pipelines WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("pipeline {} not found", id)))?;

    Ok(Json(PipelineResponse::from(pipeline)))
}

/// POST /api/projects/:project_id/pipelines
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(project_id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreatePipelineRequest>,
) -> AppResult<(StatusCode, Json<PipelineResponse>)> {
    require_project(&state.db, auth.as_ref().map(|e| &e.0), project_id, "pipeline.manage").await?;
    if req.name.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.definition_yaml.trim().is_empty() {
        return Err(sunmao_shared::AppError::Validation("definition_yaml is required".into()));
    }

    // 解析 YAML 为 JSON 存储
    let definition: serde_json::Value = serde_yaml::from_str(&req.definition_yaml)
        .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid YAML: {}", e)))?;

    // 验证 Pipeline 结构
    let pipeline_def = sunmao_shared::PipelineDef::from_json(&definition)
        .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid pipeline definition: {}", e)))?;
    pipeline_def.validate()
        .map_err(sunmao_shared::AppError::Validation)?;
    validate_pipeline_credentials(&state.db, project_id, &pipeline_def).await?;
    validate_pipeline_infra_assets(&state.db, Some(project_id), &pipeline_def).await?;

    let pipeline = sqlx::query_as::<_, Pipeline>(
        r#"INSERT INTO pipelines (project_id, name, definition)
           VALUES ($1, $2, $3)
           RETURNING id, project_id, name, definition, version, created_at, updated_at"#
    )
    .bind(project_id)
    .bind(&req.name)
    .bind(&definition)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!(
                    "pipeline name '{}' already exists in this project",
                    req.name
                ));
            }
            if db_err.code().as_deref() == Some("23503") {
                return sunmao_shared::AppError::NotFound(format!("project {} not found", project_id));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "create_pipeline", "pipeline", Some(&pipeline.id.to_string()), &username).await;

    Ok((StatusCode::CREATED, Json(PipelineResponse::from(pipeline))))
}

/// PUT /api/pipelines/:id
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdatePipelineRequest>,
) -> AppResult<Json<PipelineResponse>> {
    let project_id = require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), id, "pipeline.manage").await?;
    // 解析新 YAML（如果提供）
    let definition: Option<serde_json::Value> = match &req.definition_yaml {
        Some(yaml) if !yaml.trim().is_empty() => {
            let def: serde_json::Value = serde_yaml::from_str(yaml)
                .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid YAML: {}", e)))?;
            // 验证 Pipeline 结构
            let pipeline_def = sunmao_shared::PipelineDef::from_json(&def)
                .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid pipeline definition: {}", e)))?;
            pipeline_def.validate()
                .map_err(sunmao_shared::AppError::Validation)?;
            validate_pipeline_credentials(&state.db, project_id, &pipeline_def).await?;
            validate_pipeline_infra_assets(&state.db, Some(project_id), &pipeline_def).await?;
            Some(def)
        }
        _ => None,
    };

    let pipeline = sqlx::query_as::<_, Pipeline>(
        r#"UPDATE pipelines SET
             name = COALESCE($2, name),
             definition = COALESCE($3, definition),
             version = CASE WHEN $3 IS NOT NULL THEN version + 1 ELSE version END,
             updated_at = now()
           WHERE id = $1
           RETURNING id, project_id, name, definition, version, created_at, updated_at"#
    )
    .bind(id)
    .bind(&req.name)
    .bind(&definition)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("pipeline {} not found", id)))?;

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "update_pipeline", "pipeline", Some(&pipeline.id.to_string()), &username).await;

    Ok(Json(PipelineResponse::from(pipeline)))
}

/// DELETE /api/pipelines/:id
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), id, "pipeline.manage").await?;
    let result = sqlx::query("DELETE FROM pipelines WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!("pipeline {} not found", id)));
    }

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_pipeline", "pipeline", Some(&id.to_string()), &username).await;

    Ok(StatusCode::NO_CONTENT)
}

async fn validate_pipeline_credentials(
    db: &sqlx::PgPool,
    project_id: Uuid,
    pipeline_def: &PipelineDef,
) -> AppResult<()> {
    let refs = pipeline_def.referenced_credential_refs();
    for item in refs {
        let accessible: Option<(Uuid, String, serde_json::Value, Vec<String>)> = sqlx::query_as(
            "SELECT c.id, c.cred_type, c.data, ct.capabilities \
             FROM credentials c \
             JOIN credential_types ct ON ct.type_key = c.cred_type \
             WHERE c.name = $1 AND ((c.scope = 'project' AND c.project_id = $2) OR c.scope = 'global') \
             ORDER BY (c.scope = 'project') DESC \
             LIMIT 1",
        )
        .bind(&item.credential)
        .bind(project_id)
        .fetch_optional(db)
        .await?;

        let Some((_id, cred_type, data, capabilities)) = accessible else {
            let foreign: Option<(Uuid,)> = sqlx::query_as(
                "SELECT id FROM credentials WHERE name = $1 LIMIT 1",
            )
            .bind(&item.credential)
            .fetch_optional(db)
            .await?;
            if foreign.is_some() {
                return Err(sunmao_shared::AppError::Forbidden(format!(
                    "credential '{}' belongs to another project and cannot be used in this pipeline",
                    item.credential
                )));
            }
            return Err(sunmao_shared::AppError::Validation(format!(
                "引用的凭证 '{}' 不存在或当前项目不可见",
                item.credential
            )));
        };

        if let Some(ref req_cap) = item.required_capability {
            if !capabilities.iter().any(|c| c == req_cap) {
                return Err(sunmao_shared::AppError::Validation(format!(
                    "凭证 '{}' (类型 {}) 不具备所需能力 '{}'，无法绑定到该步骤",
                    item.credential, cred_type, req_cap
                )));
            }
        }

        if let Some(ref field) = item.field {
            let has_field = data.as_object().is_some_and(|m| m.contains_key(field));
            if !has_field {
                let mut available: Vec<String> = data
                    .as_object()
                    .map(|m| m.keys().filter(|k| k.as_str() != "account_url").cloned().collect())
                    .unwrap_or_default();
                available.sort();
                return Err(sunmao_shared::AppError::Validation(format!(
                    "凭证 '{}' 不包含字段 '{}'（可用字段: {}）",
                    item.credential,
                    field,
                    if available.is_empty() { "无".to_string() } else { available.join(", ") }
                )));
            }
        }
    }
    Ok(())
}

/// POST /api/pipelines/validate
///
/// 静态校验 YAML（支持 `definition_yaml` 字符串或 `definition` 对象）：
/// 解析 + `PipelineDef::validate()` + `for_each` 展开 dry-run + 动静分离镜像预检分析。
/// 若请求体携带 `project_id`，同时校验所引用的凭证是否属于本项目或全局（仅返回脱敏凭证摘要）。
pub async fn validate(
    State(state): State<AppState>,
    Json(req): Json<serde_json::Value>,
) -> AppResult<Json<PipelineValidateResponse>> {
    let parsed = if let Some(yaml) = req
        .get("definition_yaml")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        PipelineDef::from_yaml(yaml).map_err(|e| {
            sunmao_shared::AppError::Validation(format!("YAML parse error: {}", e))
        })?
    } else if let Some(def_val) = req.get("definition").filter(|v| v.is_object()) {
        PipelineDef::from_json(def_val).map_err(|e| {
            sunmao_shared::AppError::Validation(format!("invalid pipeline definition: {}", e))
        })?
    } else {
        return Err(sunmao_shared::AppError::Validation(
            "definition_yaml is required".into(),
        ));
    };

    parsed.validate().map_err(|e| {
        sunmao_shared::AppError::Validation(format!("validation error: {}", e))
    })?;

    let project_id_opt = req
        .get("project_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s.trim()).ok());
    if let Some(pid) = project_id_opt {
        validate_pipeline_credentials(&state.db, pid, &parsed).await?;
    }
    validate_pipeline_infra_assets(&state.db, project_id_opt, &parsed).await?;

    let empty_env = std::collections::HashMap::new();
    let expanded = sunmao_engine::dsl::expand::expand_for_each(parsed.steps.clone(), &empty_env)
        .map_err(|e| {
            sunmao_shared::AppError::Validation(format!("for_each expansion error: {}", e))
        })?;

    let (environment, image_analysis, warnings) =
        analyze_pipeline_for_validate(&state, &parsed, project_id_opt).await?;

    Ok(Json(PipelineValidateResponse {
        ok: true,
        expanded_step_count: expanded.len(),
        environment,
        image_analysis,
        warnings,
    }))
}

async fn validate_pipeline_infra_assets(
    db: &sqlx::PgPool,
    project_id: Option<Uuid>,
    pipeline_def: &PipelineDef,
) -> AppResult<()> {
    for (cluster_name, required_role, context_label, target_ns) in
        pipeline_def.referenced_cluster_targets()
    {
        if matches!(cluster_name.as_str(), "host" | "local_docker" | "kubernetes") {
            let exists: Option<Vec<String>> = sqlx::query_scalar(
                "SELECT roles FROM container_clusters WHERE name = $1 LIMIT 1",
            )
            .bind(&cluster_name)
            .fetch_optional(db)
            .await?;
            if exists.is_none() {
                continue;
            }
        }

        let row: Option<(bool, Vec<String>, Vec<String>, String, Option<Uuid>)> = sqlx::query_as(
            "SELECT enabled, roles, allowed_namespaces, scope, project_id \
             FROM container_clusters WHERE name = $1 LIMIT 1",
        )
        .bind(&cluster_name)
        .fetch_optional(db)
        .await?;

        let Some((enabled, roles, allowed_ns, scope, c_pid)) = row else {
            return Err(sunmao_shared::AppError::Validation(format!(
                "{context_label} 引用的容器集群 '{cluster_name}' 不存在"
            )));
        };
        if !enabled {
            return Err(sunmao_shared::AppError::Validation(format!(
                "{context_label} 引用的容器集群 '{cluster_name}' 当前已停用"
            )));
        }
        if scope == "project" && (project_id.is_none() || c_pid != project_id) {
            return Err(sunmao_shared::AppError::Forbidden(format!(
                "{context_label} 引用的容器集群 '{cluster_name}' 属于其他项目私有资源"
            )));
        }
        if !roles.iter().any(|r| r == required_role) {
            return Err(sunmao_shared::AppError::Validation(format!(
                "{context_label} 选择的容器集群 '{cluster_name}' 未启用角色 '{required_role}'"
            )));
        }
        if required_role == "deploy_target" {
            if let Some(ns) = target_ns.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if !ns.contains("${") && !allowed_ns.is_empty() && !allowed_ns.iter().any(|a| a == ns) {
                    return Err(sunmao_shared::AppError::Validation(format!(
                        "{context_label} 部署命名空间 '{ns}' 不在集群 '{cluster_name}' 允许白名单 {:?} 内",
                        allowed_ns
                    )));
                }
            }
        }
    }

    for reg_name in pipeline_def.referenced_registry_names() {
        let row: Option<(String, Option<Uuid>)> = sqlx::query_as(
            "SELECT scope, project_id FROM artifact_registries WHERE name = $1 LIMIT 1",
        )
        .bind(&reg_name)
        .fetch_optional(db)
        .await?;
        let Some((scope, r_pid)) = row else {
            return Err(sunmao_shared::AppError::Validation(format!(
                "流水线引用的制品仓库 '{reg_name}' 不存在"
            )));
        };
        if scope == "project" && (project_id.is_none() || r_pid != project_id) {
            return Err(sunmao_shared::AppError::Forbidden(format!(
                "制品仓库 '{reg_name}' 属于其他项目私有资源"
            )));
        }
    }

    let (groups, hosts) = pipeline_def.referenced_ssh_assets();
    for gname in groups {
        let row: Option<(String, Option<Uuid>)> = sqlx::query_as(
            "SELECT scope, project_id FROM ssh_host_groups WHERE name = $1 LIMIT 1",
        )
        .bind(&gname)
        .fetch_optional(db)
        .await?;
        let Some((scope, g_pid)) = row else {
            return Err(sunmao_shared::AppError::Validation(format!(
                "流水线引用的主机组 '{gname}' 不存在"
            )));
        };
        if scope == "project" && (project_id.is_none() || g_pid != project_id) {
            return Err(sunmao_shared::AppError::Forbidden(format!(
                "主机组 '{gname}' 属于其他项目私有资源"
            )));
        }
    }
    for hname in hosts {
        let row: Option<(String, Option<Uuid>)> = sqlx::query_as(
            "SELECT scope, project_id FROM ssh_hosts WHERE name = $1 LIMIT 1",
        )
        .bind(&hname)
        .fetch_optional(db)
        .await?;
        let Some((scope, h_pid)) = row else {
            return Err(sunmao_shared::AppError::Validation(format!(
                "流水线引用的主机 '{hname}' 不存在"
            )));
        };
        if scope == "project" && (project_id.is_none() || h_pid != project_id) {
            return Err(sunmao_shared::AppError::Forbidden(format!(
                "主机 '{hname}' 属于其他项目私有资源"
            )));
        }
    }

    Ok(())
}

async fn analyze_pipeline_for_validate(
    state: &AppState,
    parsed: &PipelineDef,
    project_id_opt: Option<Uuid>,
) -> AppResult<(
    Option<PipelineValidateEnvSummary>,
    Vec<PipelineImageAnalysisItemResponse>,
    Vec<String>,
)> {
    let mut warnings: Vec<String> = Vec::new();
    let mut push_warn = |msg: String| {
        if !msg.is_empty() && !warnings.iter().any(|w| w == &msg) {
            warnings.push(msg);
        }
    };

    let requested_env = parsed.effective_build_cluster();

    let cluster_cols = "id, name, kind, description, docker_host, auth_mode, credential_id, ssh_host_id, \
        default_registry_id, roles, env_tag, labels, allowed_namespaces, scope, project_id, \
        workspace_mode, workspace_config, image_profile, k8s_namespace, enabled, is_default, \
        last_tested_at, last_test_ok, last_test_message, runtime_adapter, detected_runtime, \
        last_test_details, created_at, updated_at";

    let cluster_row: Option<ContainerCluster> = if let Some(name) = requested_env {
        sqlx::query_as(&format!(
            "SELECT {cluster_cols} FROM container_clusters WHERE name = $1 LIMIT 1"
        ))
        .bind(name)
        .fetch_optional(&state.db)
        .await?
    } else {
        sqlx::query_as(&format!(
            "SELECT {cluster_cols} FROM container_clusters \
             WHERE is_default = true AND enabled = true AND 'build_runner' = ANY(roles) \
             ORDER BY (kind = 'in_cluster_kubernetes') DESC, updated_at DESC LIMIT 1"
        ))
        .fetch_optional(&state.db)
        .await?
    };

    let mut is_host_env = false;
    let mut profile_plan = ImageProfilePlan::default();
    let mut binding_plans: Vec<RegistryBindingPlan> = Vec::new();
    let mut cached_status_map: HashMap<String, String> = HashMap::new();
    let mut env_summary: Option<PipelineValidateEnvSummary> = None;

    if let Some(cluster_rec) = cluster_row {
        if !cluster_rec.enabled {
            push_warn(format!("目标构建集群「{}」当前已停用", cluster_rec.name));
        }
        if cluster_rec.last_test_ok == Some(false) {
            push_warn(format!(
                "目标构建集群「{}」最近连通性探测失败：{}",
                cluster_rec.name,
                cluster_rec
                    .last_test_message
                    .as_deref()
                    .unwrap_or("请前往容器集群页面重新探测")
            ));
        } else if cluster_rec.last_test_ok.is_none() {
            push_warn(format!(
                "目标构建集群「{}」尚未完成连通性与镜像预检",
                cluster_rec.name
            ));
        }

        let (_, parsed_profile) = parse_and_validate_image_profile(Some(&cluster_rec.image_profile))?;
        profile_plan = parsed_profile;

        let reg_map = fetch_env_registries_map(&state.db, &[cluster_rec.id]).await?;
        let reg_inputs: Vec<ClusterRegistryBindingInput> = reg_map
            .get(&cluster_rec.id)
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
            .unwrap_or_default();
        let (plans, _) = load_env_registry_plans_and_creds(
            &state.db,
            cluster_rec.default_registry_id,
            &reg_inputs,
        )
        .await?;
        binding_plans = plans;

        let (platform, _adapter, status_map) =
            cached_image_status_map(cluster_rec.last_test_details.as_ref());
        cached_status_map = status_map;

        env_summary = Some(PipelineValidateEnvSummary {
            id: Some(cluster_rec.id),
            name: cluster_rec.name,
            kind: cluster_rec.kind,
            is_default: cluster_rec.is_default,
            enabled: cluster_rec.enabled,
            last_test_ok: cluster_rec.last_test_ok,
            target_platform: platform,
            image_auth_policy: profile_plan.image_auth_policy.as_str().to_string(),
            pull_policy: profile_plan.pull_policy.as_str().to_string(),
        });
    } else if let Some(req_name) = requested_env {
        match req_name {
            "host" => {
                is_host_env = true;
                env_summary = Some(PipelineValidateEnvSummary {
                    id: None,
                    name: "host".to_string(),
                    kind: "host".to_string(),
                    is_default: false,
                    enabled: true,
                    last_test_ok: Some(true),
                    target_platform: None,
                    image_auth_policy: profile_plan.image_auth_policy.as_str().to_string(),
                    pull_policy: profile_plan.pull_policy.as_str().to_string(),
                });
            }
            "local_docker" => {
                env_summary = Some(PipelineValidateEnvSummary {
                    id: None,
                    name: "local_docker".to_string(),
                    kind: "docker_host".to_string(),
                    is_default: false,
                    enabled: true,
                    last_test_ok: None,
                    target_platform: Some(normalize_target_platform(std::env::consts::ARCH)),
                    image_auth_policy: profile_plan.image_auth_policy.as_str().to_string(),
                    pull_policy: profile_plan.pull_policy.as_str().to_string(),
                });
            }
            "kubernetes" => {
                env_summary = Some(PipelineValidateEnvSummary {
                    id: None,
                    name: "kubernetes".to_string(),
                    kind: "in_cluster_kubernetes".to_string(),
                    is_default: false,
                    enabled: true,
                    last_test_ok: None,
                    target_platform: None,
                    image_auth_policy: profile_plan.image_auth_policy.as_str().to_string(),
                    pull_policy: profile_plan.pull_policy.as_str().to_string(),
                });
            }
            other => {
                push_warn(format!("流水线指定的构建集群「{other}」未在平台登记"));
            }
        }
    }

    let toolchain_row: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT value FROM platform_settings WHERE setting_key = 'toolchain_baseline'",
    )
    .fetch_optional(&state.db)
    .await?;
    let baseline: sunmao_shared::config::ToolchainBaseline = toolchain_row
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let effective_exec = state
        .config_manager
        .current()
        .executor
        .apply_toolchain_baseline(&baseline);
    let defaults = PipelineImageDefaults::from(&effective_exec);
    let effective_strict_image_runtime = parsed.strict_image_runtime
        || effective_exec.strict_image_runtime;
    let specs = parsed.referenced_image_specs(&defaults);
    let (explicit_hosts, missing_creds) =
        load_explicit_cred_hosts(&state.db, project_id_opt, &specs).await?;
    for missing in &missing_creds {
        push_warn(format!(
            "步骤显式引用的镜像仓库凭证「{missing}」不存在或对当前项目不可见"
        ));
    }

    let inputs = specs_to_pipeline_inputs(specs, &explicit_hosts);
    let analyzed = analyze_pipeline_images(&inputs, &profile_plan, &binding_plans, is_host_env);

    let mut response_items = Vec::with_capacity(analyzed.len());
    for mut item in analyzed {
        if is_host_env
            && effective_strict_image_runtime
            && item.step_type == "shell"
            && item.status == "WARN"
        {
            item.status = "BLOCKED".to_string();
            item.detail = format!(
                "Host 直接执行环境已开启 strict_image_runtime，已拦截显式镜像 '{}'",
                item.original_image
            );
        }
        if let Some(ref exp_cred) = item.credential_name {
            if item.auth_source.as_deref() == Some("step_explicit")
                && missing_creds.contains(exp_cred)
            {
                item.status = "WARN".to_string();
                item.detail = format!(
                    "步骤显式凭证「{}」不存在或无权限访问，构建拉取可能失败",
                    exp_cred
                );
            }
        }
        if item.dependency_kind == ImageDependencyKind::StaticDependency
            && item.status != "BLOCKED"
            && item.status != "SKIPPED"
        {
            if let Some(cached) = cached_status_map
                .get(&item.resolved_image)
                .or_else(|| cached_status_map.get(&item.original_image))
            {
                item.status = cached.clone();
                if cached == "ACTION_REQUIRED" {
                    item.detail = format!(
                        "{}（最近环境预检标记为待处理，请在执行环境页查看修复命令）",
                        item.detail
                    );
                } else if cached == "READY" {
                    item.detail = "目标环境最近预检已确认本地缓存就绪".to_string();
                } else if cached == "PULLABLE" {
                    item.detail = "目标环境最近预检已确认仓库 Manifest 与鉴权可达（未缓存）".to_string();
                }
            }
        }

        if matches!(item.status.as_str(), "BLOCKED" | "ACTION_REQUIRED" | "WARN") {
            push_warn(format!(
                "步骤「{}」镜像 {} [{}]：{}",
                item.step_name, item.resolved_image, item.status, item.detail
            ));
        }

        response_items.push(PipelineImageAnalysisItemResponse {
            step_name: item.step_name,
            step_type: item.step_type,
            role: item.role,
            dependency_kind: item.dependency_kind.as_str().to_string(),
            original_image: item.original_image,
            resolved_image: item.resolved_image,
            registry_host: item.registry_host,
            credential_name: item.credential_name,
            auth_source: item.auth_source,
            pull_policy: item.pull_policy,
            status: item.status,
            detail: item.detail,
        });
    }

    Ok((env_summary, response_items, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pipeline_validate_response_preserves_legacy_ok_and_adds_image_analysis() {
        let resp = PipelineValidateResponse {
            ok: true,
            expanded_step_count: 3,
            environment: Some(PipelineValidateEnvSummary {
                id: None,
                name: "edge-podman".to_string(),
                kind: "remote_docker".to_string(),
                is_default: false,
                enabled: true,
                last_test_ok: Some(true),
                target_platform: Some("linux/amd64".to_string()),
                image_auth_policy: "auto_by_domain".to_string(),
                pull_policy: "if_not_present".to_string(),
            }),
            image_analysis: vec![PipelineImageAnalysisItemResponse {
                step_name: "build".to_string(),
                step_type: "kaniko_build".to_string(),
                role: "build_destination".to_string(),
                dependency_kind: "dynamic_artifact".to_string(),
                original_image: "harbor.corp/app:${TAG}".to_string(),
                resolved_image: "harbor.corp/app:${TAG}".to_string(),
                registry_host: Some("harbor.corp".to_string()),
                credential_name: Some("harbor-cred".to_string()),
                auth_source: Some("env_binding".to_string()),
                pull_policy: "if_not_present".to_string(),
                status: "OK".to_string(),
                detail: "动态构建产物".to_string(),
            }],
            warnings: vec![],
        };
        let json_val = serde_json::to_value(&resp).unwrap();
        assert_eq!(json_val["ok"], serde_json::json!(true));
        assert_eq!(json_val["expanded_step_count"], serde_json::json!(3));
        assert_eq!(
            json_val["image_analysis"][0]["dependency_kind"],
            serde_json::json!("dynamic_artifact")
        );
    }

    #[test]
    fn test_image_build_alias_and_shell_registry_cred_host_strict_analysis() {
        let yaml = r#"
name: stage1-validate-test
strict_image_runtime: true
env:
  BUILD_IMG: harbor.corp/base/golang:1.22
steps:
  - type: image_build
    name: build-api
    dockerfile: Dockerfile
    context: .
    destination: harbor.corp/team/api:v1
  - type: shell
    name: test-api
    image: ${BUILD_IMG}
    registry_credential: harbor-cred
    script: go test ./...
"#;
        let parsed = PipelineDef::from_yaml(yaml).unwrap();
        parsed.validate().unwrap();
        assert!(parsed.strict_image_runtime);

        let specs = parsed.referenced_image_specs(&PipelineImageDefaults::default());
        let mut hosts = std::collections::HashMap::new();
        hosts.insert("harbor-cred".to_string(), Some("harbor.corp".to_string()));
        let inputs = specs_to_pipeline_inputs(specs, &hosts);

        // Non-host checks pass with step_explicit credential on shell
        let non_host = analyze_pipeline_images(&inputs, &ImageProfilePlan::default(), &[], false);
        let shell_non_host = non_host.iter().find(|i| i.step_name == "test-api").unwrap();
        assert_eq!(shell_non_host.credential_name.as_deref(), Some("harbor-cred"));
        assert_eq!(shell_non_host.auth_source.as_deref(), Some("step_explicit"));
        assert_eq!(shell_non_host.status, "OK");

        // Host mode warns by default and upgrades to BLOCKED under strict_image_runtime
        let host_items = analyze_pipeline_images(&inputs, &ImageProfilePlan::default(), &[], true);
        let shell_host = host_items.iter().find(|i| i.step_name == "test-api").unwrap();
        assert_eq!(shell_host.status, "WARN");
    }

    #[test]
    fn test_pipeline_default_image_inherits_and_applies_aliases_and_mirrors() {
        let yaml = r#"
name: default-img-validate
default_image: ${BASE_IMG}
env:
  BASE_IMG: node:22-alpine
steps:
  - type: shell
    name: s-inherit
    script: node -v
  - type: shell
    name: s-override
    image: golang:1.22
    script: go version
"#;
        let parsed = PipelineDef::from_yaml(yaml).unwrap();
        parsed.validate().unwrap();
        let specs = parsed.referenced_image_specs(&PipelineImageDefaults::default());
        let inputs = specs_to_pipeline_inputs(specs, &std::collections::HashMap::new());

        let mut profile = ImageProfilePlan::default();
        profile.default_runtime_image = Some("busybox:1.36".to_string());
        profile
            .image_aliases
            .insert("node:22-alpine".to_string(), "docker.io/library/node:22-alpine".to_string());
        profile
            .registry_mirrors
            .insert("docker.io".to_string(), "harbor.corp/cache".to_string());

        let items = analyze_pipeline_images(&inputs, &profile, &[], false);
        let inherit = items.iter().find(|i| i.step_name == "s-inherit").unwrap();
        assert_eq!(inherit.dependency_kind, ImageDependencyKind::StaticDependency);
        assert_eq!(inherit.original_image, "node:22-alpine");
        assert_eq!(inherit.resolved_image, "harbor.corp/cache/library/node:22-alpine");

        let ov = items.iter().find(|i| i.step_name == "s-override").unwrap();
        assert_eq!(ov.original_image, "golang:1.22");
        assert_eq!(ov.resolved_image, "harbor.corp/cache/library/golang:1.22");
    }
}
