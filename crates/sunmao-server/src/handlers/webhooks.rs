//! Webhook 处理端点
//!
//! 接收 Gitee Push Event，自动触发对应 Pipeline 构建。

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use sunmao_shared::error::AppResult;

/// Gitee Push Event 载荷（仅提取需要的字段）
#[derive(Debug, Deserialize)]
pub struct GiteePushEvent {
    /// 仓库信息
    pub repository: GiteeRepository,
    /// 推送分支 ref（如 refs/heads/master）
    #[serde(default)]
    pub r#ref: String,
    /// 最新 commit
    #[serde(default)]
    pub head_commit: Option<GiteeCommit>,
}

#[derive(Debug, Deserialize)]
pub struct GiteeRepository {
    /// 仓库 HTTPS URL
    pub url: String,
    #[serde(default)]
    pub html_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct GiteeCommit {
    pub id: String,
    #[serde(default)]
    pub message: Option<String>,
}

/// POST /api/webhooks/gitee
///
/// 接收 Gitee Push 事件，匹配项目并自动触发构建。
pub async fn gitee_push(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<GiteePushEvent>,
) -> AppResult<StatusCode> {
    // 1. 验证 Webhook Token（常量时间比较，防时序侧信道探测）
    let cfg = state.current_config();
    let webhook_secret = &cfg.gitee.webhook_secret;
    if !webhook_secret.is_empty() {
        let token = headers
            .get("X-Gitee-Token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");

        if !constant_time_eq(token.as_bytes(), webhook_secret.as_bytes()) {
            return Err(sunmao_shared::AppError::Unauthorized(
                "Invalid webhook token".into(),
            ));
        }
    }

    // 2. 解析分支名
    let branch = payload
        .r#ref
        .strip_prefix("refs/heads/")
        .unwrap_or(&payload.r#ref)
        .to_string();

    // 忽略非分支推送（如 tag）
    if branch.is_empty() || payload.r#ref.starts_with("refs/tags/") {
        return Ok(StatusCode::NO_CONTENT);
    }

    // 3. 通过 repo URL 查找匹配的项目，同时取得 default_branch 以过滤触发
    let repo_url = payload
        .repository
        .html_url
        .clone()
        .unwrap_or_else(|| payload.repository.url.clone());

    let project: Option<(uuid::Uuid, String)> = sqlx::query_as(
        "SELECT id, default_branch FROM projects WHERE repo_url = $1 OR repo_url = $2 LIMIT 1"
    )
    .bind(&repo_url)
    .bind(format!("{}.git", repo_url))
    .fetch_optional(&state.db)
    .await?;

    let (project_id, default_branch) = match project {
        Some((id, b)) => (id, b),
        None => {
            tracing::debug!(repo_url = %repo_url, "No project matched for webhook");
            return Ok(StatusCode::NO_CONTENT);
        }
    };

    // P0-4：分支过滤。推送分支与项目默认分支不一致则不触发，
    // 避免任意 push 启动全部流水线。
    if branch != default_branch {
        tracing::info!(
            branch = %branch,
            default_branch = %default_branch,
            "Skipping webhook: branch does not match project's default branch"
        );
        return Ok(StatusCode::NO_CONTENT);
    }

    // 4. 查找项目下的所有 Pipeline
    let pipelines: Vec<(uuid::Uuid,)> = sqlx::query_as(
        "SELECT id FROM pipelines WHERE project_id = $1"
    )
    .bind(project_id)
    .fetch_all(&state.db)
    .await?;

    if pipelines.is_empty() {
        return Ok(StatusCode::NO_CONTENT);
    }

    // 5. 为每个 Pipeline 触发构建
    let commit_sha = payload.head_commit.as_ref().map(|c| c.id.clone());
    let commit_msg = payload.head_commit.as_ref().and_then(|c| c.message.clone());

    for (pipeline_id,) in &pipelines {
        // 先读取流水线定义，回填 params 默认值并完整展开步骤
        let definition: (serde_json::Value,) = sqlx::query_as(
            "SELECT definition FROM pipelines WHERE id = $1"
        )
        .bind(pipeline_id)
        .fetch_one(&state.db)
        .await?;

        let parsed_def = sunmao_shared::pipeline::PipelineDef::from_json(&definition.0).ok();
        let params_json = parsed_def
            .as_ref()
            .map(|def| serde_json::to_value(crate::handlers::builds::default_build_params(def)).unwrap_or_else(|_| serde_json::json!({})))
            .unwrap_or_else(|| serde_json::json!({}));

        let build = sqlx::query_as::<_, (uuid::Uuid, i32)>(
            r#"INSERT INTO builds (pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, params)
               VALUES (
                   $1,
                   (SELECT COALESCE(MAX(number), 0) + 1 FROM builds WHERE pipeline_id = $1),
                   'pending',
                   $2,
                   $3,
                   $4,
                   'webhook',
                   $5
               )
               RETURNING id, number"#
        )
        .bind(pipeline_id)
        .bind(&branch)
        .bind(&commit_sha)
        .bind(&commit_msg)
        .bind(&params_json)
        .fetch_one(&state.db)
        .await?;

        // 创建构建步骤（复用 trigger/retry 同一扁平化逻辑，兼容 if/while/for_each）
        if let Some(ref def) = parsed_def {
            crate::handlers::builds::insert_initial_build_steps(&state.db, build.0, def).await?;
        } else if let Some(steps) = definition.0.get("steps").and_then(|s| s.as_array()) {
            for (i, step) in steps.iter().enumerate() {
                let step_name = step.get("name").and_then(|n| n.as_str()).unwrap_or("unnamed");
                let step_type = step.get("type").and_then(|t| t.as_str()).unwrap_or("unknown");
                sqlx::query(
                    "INSERT INTO build_steps (build_id, step_name, step_type, step_order) VALUES ($1, $2, $3, $4)"
                )
                .bind(build.0)
                .bind(step_name)
                .bind(step_type)
                .bind(i as i16)
                .execute(&state.db)
                .await?;
            }
        }

        // 审计日志
        log_audit(&state, "trigger_build", "build", Some(&build.0.to_string()), "webhook").await;

        tracing::info!(
            pipeline_id = %pipeline_id,
            build_id = %build.0,
            build_number = build.1,
            branch = %branch,
            "Webhook triggered build"
        );
    }

    Ok(StatusCode::CREATED)
}

/// 恒定时间字节比较
///
/// 逐字节异或累积，避免提前短路泄露匹配前缀长度。
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (i, &byte) in a.iter().enumerate() {
        diff |= (byte ^ b.get(i).copied().unwrap_or(0)) as usize;
    }
    diff == 0
}
