//! Gitee API 集成端点
//!
//! 提供分支列表获取和 commit 状态回写功能。

use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::app_state::AppState;
use sunmao_shared::error::AppResult;

/// 分支信息
#[derive(Debug, Serialize)]
pub struct BranchInfo {
    pub name: String,
}

/// 分支查询参数
#[derive(Debug, Deserialize)]
pub struct BranchQuery {
    pub repo_url: String,
}

/// GET /api/gitee/branches?repo_url=...
///
/// 获取 Gitee 仓库的分支列表（用于触发构建时选择分支）。
pub async fn list_branches(
    State(state): State<AppState>,
    Query(query): Query<BranchQuery>,
) -> AppResult<Json<Vec<BranchInfo>>> {
    let api_base = &state.config.gitee.api_base;

    // 从 repo_url 解析 owner/repo
    let (owner, repo) = parse_gitee_repo(&query.repo_url)
        .ok_or_else(|| sunmao_shared::AppError::Validation("Invalid Gitee repo URL".into()))?;

    // 调用 Gitee API 获取分支
    let url = format!("{}/repos/{}/{}/branches?per_page=100", api_base, owner, repo);
    let client = reqwest::Client::new();

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| sunmao_shared::AppError::External(format!("Gitee API error: {}", e)))?;

    if !resp.status().is_success() {
        return Err(sunmao_shared::AppError::External(format!(
            "Gitee API returned {}",
            resp.status()
        )));
    }

    let branches: Vec<serde_json::Value> = resp
        .json()
        .await
        .map_err(|e| sunmao_shared::AppError::External(format!("Failed to parse Gitee response: {}", e)))?;

    let items = branches
        .iter()
        .filter_map(|b| b.get("name").and_then(|n| n.as_str()).map(|name| BranchInfo { name: name.to_string() }))
        .collect();

    Ok(Json(items))
}

/// 回写 commit 构建状态到 Gitee
///
/// 在构建完成后调用，将 success/failure 状态回写到 commit。
pub async fn update_commit_status(
    state: &AppState,
    repo_url: &str,
    sha: &str,
    success: bool,
    build_url: &str,
) {
    let api_base = &state.config.gitee.api_base;

    let (owner, repo) = match parse_gitee_repo(repo_url) {
        Some(parsed) => parsed,
        None => return,
    };

    let url = format!("{}/repos/{}/{}/statuses/{}", api_base, owner, repo, sha);
    let client = reqwest::Client::new();

    let status = if success { "success" } else { "failure" };
    let payload = serde_json::json!({
        "state": status,
        "target_url": build_url,
        "description": format!("SunMao Build: {}", status),
        "context": "sunmao-ci",
    });

    // 注意：实际使用需要 access_token
    let _ = client.post(&url).json(&payload).send().await;
}

/// 从 Gitee URL 解析 owner 和 repo
fn parse_gitee_repo(url: &str) -> Option<(String, String)> {
    // 支持格式：https://gitee.com/owner/repo.git 或 https://gitee.com/owner/repo
    let url = url.trim_end_matches(".git");
    let path = url.strip_prefix("https://gitee.com/")
        .or_else(|| url.strip_prefix("http://gitee.com/"))?;

    let parts: Vec<&str> = path.splitn(3, '/').collect();
    if parts.len() >= 2 {
        Some((parts[0].to_string(), parts[1].to_string()))
    } else {
        None
    }
}
