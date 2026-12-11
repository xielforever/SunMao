//! 平台工具链基线（Toolchain Baseline）管理 API
//!
//! 从 `platform_settings` 表读取/更新 `toolchain_baseline`，与当前 Nacos/TOML 执行器配置合并，
//! 实现无需重启服务的构建基础镜像与构建命名空间热更新。

use axum::extract::State;
use axum::{Extension, Json};
use std::collections::HashMap;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit_full;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::require_global;
use sunmao_shared::config::{ExecutorConfig, ToolchainBaseline};
use sunmao_shared::dto::{
    ToolchainFieldSource, ToolchainHelmVersionOption, ToolchainResponse, UpdateToolchainRequest,
};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::PlatformSetting;

const TOOLCHAIN_KEY: &str = "toolchain_baseline";

fn nacos_baseline_from_executor(exec: &ExecutorConfig) -> ToolchainBaseline {
    ToolchainBaseline {
        build_namespace: Some(exec.build_namespace.clone()),
        image_pull_secret: Some(exec.image_pull_secret.clone()),
        git_image: Some(exec.git_image.clone()),
        kaniko_image: Some(exec.kaniko_image.clone()),
        helm_image: Some(exec.helm_image.clone()),
        helm_images: exec.helm_images.clone(),
        default_shell_image: Some(exec.default_shell_image.clone()),
        strict_image_runtime: Some(exec.strict_image_runtime),
        global_registry_mirrors: HashMap::new(),
        global_image_aliases: HashMap::new(),
    }
}

fn clean_opt_str(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn pick_source(db_set: bool, effective: &str, built_in: &str) -> String {
    if db_set {
        "db".to_string()
    } else if effective == built_in {
        "default".to_string()
    } else {
        "nacos".to_string()
    }
}

async fn load_toolchain_row(db: &sqlx::PgPool) -> AppResult<Option<PlatformSetting>> {
    let row = sqlx::query_as::<_, PlatformSetting>(
        "SELECT setting_key, value, updated_by, updated_at FROM platform_settings WHERE setting_key = $1",
    )
    .bind(TOOLCHAIN_KEY)
    .fetch_optional(db)
    .await?;
    Ok(row)
}

fn build_toolchain_response(
    exec_cfg: &ExecutorConfig,
    row: Option<PlatformSetting>,
) -> ToolchainResponse {
    let defaults = ExecutorConfig::default();
    let baseline: ToolchainBaseline = row
        .as_ref()
        .and_then(|r| serde_json::from_value(r.value.clone()).ok())
        .unwrap_or_default();
    let merged_exec = exec_cfg.apply_toolchain_baseline(&baseline);

    let effective = ToolchainBaseline {
        build_namespace: Some(merged_exec.build_namespace.clone()),
        image_pull_secret: Some(merged_exec.image_pull_secret.clone()),
        git_image: Some(merged_exec.git_image.clone()),
        kaniko_image: Some(merged_exec.kaniko_image.clone()),
        helm_image: Some(merged_exec.helm_image.clone()),
        helm_images: merged_exec.helm_images.clone(),
        default_shell_image: Some(merged_exec.default_shell_image.clone()),
        strict_image_runtime: Some(merged_exec.strict_image_runtime),
        global_registry_mirrors: baseline.global_registry_mirrors.clone(),
        global_image_aliases: baseline.global_image_aliases.clone(),
    };

    let nacos_defaults = nacos_baseline_from_executor(exec_cfg);
    let sources = ToolchainFieldSource {
        build_namespace: pick_source(
            clean_opt_str(baseline.build_namespace.as_deref()).is_some(),
            &merged_exec.build_namespace,
            &defaults.build_namespace,
        ),
        image_pull_secret: if baseline.image_pull_secret.is_some() {
            "db".to_string()
        } else if merged_exec.image_pull_secret == defaults.image_pull_secret {
            "default".to_string()
        } else {
            "nacos".to_string()
        },
        git_image: pick_source(
            clean_opt_str(baseline.git_image.as_deref()).is_some(),
            &merged_exec.git_image,
            &defaults.git_image,
        ),
        kaniko_image: pick_source(
            clean_opt_str(baseline.kaniko_image.as_deref()).is_some(),
            &merged_exec.kaniko_image,
            &defaults.kaniko_image,
        ),
        helm_image: pick_source(
            clean_opt_str(baseline.helm_image.as_deref()).is_some(),
            &merged_exec.helm_image,
            &defaults.helm_image,
        ),
        default_shell_image: pick_source(
            clean_opt_str(baseline.default_shell_image.as_deref()).is_some(),
            &merged_exec.default_shell_image,
            &defaults.default_shell_image,
        ),
        strict_image_runtime: if baseline.strict_image_runtime.is_some() {
            "db".to_string()
        } else if merged_exec.strict_image_runtime == defaults.strict_image_runtime {
            "default".to_string()
        } else {
            "nacos".to_string()
        },
    };

    let helm_version_options = build_helm_version_options(exec_cfg, &baseline, &merged_exec);

    ToolchainResponse {
        effective,
        baseline,
        nacos_defaults,
        sources,
        helm_version_options,
        updated_by: row.as_ref().map(|r| r.updated_by.clone()).filter(|s| !s.is_empty()),
        updated_at: row.map(|r| r.updated_at),
    }
}

fn build_helm_version_options(
    exec_cfg: &ExecutorConfig,
    baseline: &ToolchainBaseline,
    merged: &ExecutorConfig,
) -> Vec<ToolchainHelmVersionOption> {
    let mut keys: Vec<String> = merged.helm_images.keys().cloned().collect();
    keys.sort();
    keys.into_iter()
        .filter_map(|ver| {
            let image = merged.helm_images.get(&ver)?.clone();
            let source = if baseline.helm_images.contains_key(&ver) {
                "db"
            } else if exec_cfg.helm_images.contains_key(&ver) {
                "nacos"
            } else {
                "default"
            };
            Some(ToolchainHelmVersionOption {
                version: ver,
                image,
                source: source.to_string(),
            })
        })
        .collect()
}

/// GET /api/infrastructure/toolchain
pub async fn get_toolchain(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<ToolchainResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "toolchain.read")?;
    let cfg = state.current_config();
    let row = load_toolchain_row(&state.db).await?;
    Ok(Json(build_toolchain_response(&cfg.executor, row)))
}

/// PUT /api/infrastructure/toolchain
pub async fn update_toolchain(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateToolchainRequest>,
) -> AppResult<Json<ToolchainResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "toolchain.manage")?;

    let build_namespace = clean_opt_str(req.build_namespace.as_deref());
    if let Some(ref ns) = build_namespace {
        if !ns
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(AppError::Validation(
                "build_namespace must be a valid DNS label (lowercase alphanumeric and '-')".into(),
            ));
        }
    }

    let validate_opt_image = |field: &str, v: Option<&str>| -> AppResult<Option<String>> {
        let cleaned = clean_opt_str(v);
        if let Some(ref img) = cleaned {
            sunmao_engine::clients::docker::validate_image_ref(img, false)
                .map_err(|e| AppError::Validation(format!("{field}: {e}")))?;
        }
        Ok(cleaned)
    };

    let git_image = validate_opt_image("git_image", req.git_image.as_deref())?;
    let kaniko_image = validate_opt_image("kaniko_image", req.kaniko_image.as_deref())?;
    let helm_image = validate_opt_image("helm_image", req.helm_image.as_deref())?;
    let default_shell_image =
        validate_opt_image("default_shell_image", req.default_shell_image.as_deref())?;

    let mut helm_images = HashMap::new();
    for (ver, img) in req.helm_images {
        let vt = ver.trim();
        let it = img.trim();
        if vt.is_empty() || it.is_empty() {
            continue;
        }
        sunmao_engine::clients::docker::validate_image_ref(it, false)
            .map_err(|e| AppError::Validation(format!("helm_images['{vt}']: {e}")))?;
        helm_images.insert(vt.to_string(), it.to_string());
    }

    let mut global_registry_mirrors = HashMap::new();
    for (k, v) in req.global_registry_mirrors {
        let kt = k.trim();
        let vt = v.trim();
        if !kt.is_empty() && !vt.is_empty() {
            global_registry_mirrors.insert(kt.to_string(), vt.to_string());
        }
    }

    let mut global_image_aliases = HashMap::new();
    for (k, v) in req.global_image_aliases {
        let kt = k.trim();
        let vt = v.trim();
        if !kt.is_empty() && !vt.is_empty() {
            sunmao_engine::clients::docker::validate_image_ref(vt, false)
                .map_err(|e| AppError::Validation(format!("global_image_aliases['{kt}']: {e}")))?;
            global_image_aliases.insert(kt.to_string(), vt.to_string());
        }
    }

    let baseline = ToolchainBaseline {
        build_namespace,
        image_pull_secret: req.image_pull_secret.map(|s| s.trim().to_string()),
        git_image,
        kaniko_image,
        helm_image,
        helm_images,
        default_shell_image,
        strict_image_runtime: req.strict_image_runtime,
        global_registry_mirrors,
        global_image_aliases,
    };

    let value_json = serde_json::to_value(&baseline)
        .map_err(|e| AppError::Internal(format!("serialize toolchain baseline error: {e}")))?;
    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());

    let saved = sqlx::query_as::<_, PlatformSetting>(
        "INSERT INTO platform_settings (setting_key, value, updated_by, updated_at) \
         VALUES ($1, $2, $3, now()) \
         ON CONFLICT (setting_key) DO UPDATE SET value = EXCLUDED.value, updated_by = EXCLUDED.updated_by, updated_at = now() \
         RETURNING setting_key, value, updated_by, updated_at",
    )
    .bind(TOOLCHAIN_KEY)
    .bind(&value_json)
    .bind(&username)
    .fetch_one(&state.db)
    .await?;

    log_audit_full(
        &state,
        "update_toolchain_baseline",
        "platform_setting",
        Some(TOOLCHAIN_KEY),
        &username,
        "",
        value_json,
    )
    .await;

    let cfg = state.current_config();
    Ok(Json(build_toolchain_response(&cfg.executor, Some(saved))))
}

/// POST /api/infrastructure/toolchain/reset
pub async fn reset_toolchain(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
) -> AppResult<Json<ToolchainResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "toolchain.manage")?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());

    sqlx::query("DELETE FROM platform_settings WHERE setting_key = $1")
        .bind(TOOLCHAIN_KEY)
        .execute(&state.db)
        .await?;

    log_audit_full(
        &state,
        "reset_toolchain_baseline",
        "platform_setting",
        Some(TOOLCHAIN_KEY),
        &username,
        "",
        serde_json::json!({}),
    )
    .await;

    let cfg = state.current_config();
    Ok(Json(build_toolchain_response(&cfg.executor, None)))
}

/// GET /api/infrastructure/toolchain/helm-versions
pub async fn list_helm_versions(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<Vec<ToolchainHelmVersionOption>>> {
    require_global(auth.as_ref().map(|e| &e.0), "overall.read")?;
    let cfg = state.current_config();
    let row = load_toolchain_row(&state.db).await?;
    let resp = build_toolchain_response(&cfg.executor, row);
    Ok(Json(resp.helm_version_options))
}
