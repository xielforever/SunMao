//! Gitee API 集成端点
//!
//! 提供分支列表获取和 commit 状态回写功能。

use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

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
    #[serde(default)]
    pub credential_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitHost {
    Github,
    Gitee,
}

fn host_of_cred_type(cred_type: &str) -> Option<GitHost> {
    match cred_type {
        "github_token" => Some(GitHost::Github),
        "gitee_token" => Some(GitHost::Gitee),
        _ => None,
    }
}

/// 判断令牌是否带有明确的 GitHub 令牌前缀（不会误判 Gitee 令牌）。
pub fn looks_like_github_token(token: &str) -> bool {
    let token = token.trim();
    token.starts_with("ghp_")
        || token.starts_with("github_pat_")
        || token.starts_with("gho_")
        || token.starts_with("ghu_")
        || token.starts_with("ghs_")
        || token.starts_with("ghr_")
}

/// 兼容早期在缺少 `github_token` 选项时用 `gitee_token` 保存的 GitHub 令牌。
pub fn effective_git_cred_type<'a>(cred_type: &'a str, token: &str) -> &'a str {
    if cred_type == "gitee_token" && looks_like_github_token(token) {
        "github_token"
    } else {
        cred_type
    }
}

fn host_of_repo(url: &str) -> Option<GitHost> {
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let lower = url.to_ascii_lowercase();
    if lower.contains("://github.com/")
        || lower.contains("@github.com/")
        || lower.starts_with("git@github.com:")
    {
        Some(GitHost::Github)
    } else if lower.contains("://gitee.com/")
        || lower.contains("@gitee.com/")
        || lower.starts_with("git@gitee.com:")
    {
        Some(GitHost::Gitee)
    } else {
        None
    }
}

fn parse_repo(url: &str) -> Option<(GitHost, String, String)> {
    let host = host_of_repo(url)?;
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = if let Some((_, after_scheme)) = url.split_once("://") {
        after_scheme.split_once('/')?.1
    } else if let Some((_, after_colon)) = url.split_once(':') {
        after_colon
    } else {
        return None;
    };
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let owner = parts.next()?.to_string();
    let repo = parts.next()?.to_string();
    Some((host, owner, repo))
}

/// GET /api/gitee/branches?repo_url=...
///
/// 获取 GitHub 或 Gitee 仓库的分支列表。
pub async fn list_branches(
    State(state): State<AppState>,
    Query(query): Query<BranchQuery>,
) -> AppResult<Json<Vec<BranchInfo>>> {
    let (host, owner, repo) = parse_repo(&query.repo_url).ok_or_else(|| {
        sunmao_shared::AppError::Validation("仓库地址需要是 GitHub 或 Gitee 地址".into())
    })?;
    let token = match query.credential_id {
        Some(id) => Some(resolve_saved_token(&state, id, Some(host)).await?),
        None => None,
    };
    let url = match host {
        GitHost::Github => {
            format!("https://api.github.com/repos/{owner}/{repo}/branches?per_page=100")
        }
        GitHost::Gitee => format!(
            "{}/repos/{owner}/{repo}/branches?per_page=100",
            state.current_config().gitee.api_base.trim_end_matches('/')
        ),
    };
    let client = git_http();
    let resp = authorized_get(&client, host, &url, token.as_deref())
        .await
        .map_err(|err| sunmao_shared::AppError::External(format!("分支列表请求失败: {err}")))?;

    if !resp.status().is_success() {
        return Err(sunmao_shared::AppError::External(format!(
            "分支列表返回 {}",
            resp.status()
        )));
    }

    let branches: Vec<serde_json::Value> = resp.json().await.map_err(|err| {
        sunmao_shared::AppError::External(format!("无法读取分支列表: {err}"))
    })?;
    let items = branches
        .iter()
        .filter_map(|b| {
            b.get("name")
                .and_then(|n| n.as_str())
                .map(|name| BranchInfo { name: name.to_string() })
        })
        .collect();
    Ok(Json(items))
}

/// 测试已保存的 GitHub/Gitee 令牌，或表单里尚未保存的令牌。
#[derive(Debug, Deserialize)]
pub struct GiteeTestRequest {
    #[serde(default)]
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub cred_type: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub repo_url: Option<String>,
}

/// 连接测试结果。不回传令牌。
#[derive(Debug, Serialize)]
pub struct GiteeTestResponse {
    pub ok: bool,
    pub login: Option<String>,
    pub name: Option<String>,
    pub account_url: Option<String>,
    pub message: String,
}

/// POST /api/gitee/test
///
/// 用令牌请求 GitHub 或 Gitee 当前用户。给出仓库地址时再确认该仓库是否可访问。
pub async fn test_connection(
    State(state): State<AppState>,
    Json(req): Json<GiteeTestRequest>,
) -> AppResult<Json<GiteeTestResponse>> {
    let (credential_id, cred_type, token, migrated_type) = resolve_test_token(&state, &req).await?;
    if credential_id.is_none()
        && req.cred_type.as_deref().map(str::trim) == Some("gitee_token")
        && looks_like_github_token(&token)
    {
        return Ok(Json(failure(
            "检测到这是 GitHub 令牌，请将凭证类型切换为 GitHub Token".into(),
        )));
    }
    let host = host_of_cred_type(&cred_type).ok_or_else(|| {
        sunmao_shared::AppError::Validation("只能测试 GitHub 或 Gitee 令牌".into())
    })?;
    if let Some(repo_url) = req.repo_url.as_deref().map(str::trim).filter(|url| !url.is_empty()) {
        if host_of_repo(repo_url) != Some(host) {
            let expected = host_label(host);
            return Ok(Json(failure(format!("这个凭证是 {expected} 令牌，和仓库地址不是同一家"))));
        }
    }

    let client = git_http();
    let user_url = match host {
        GitHost::Github => "https://api.github.com/user".to_string(),
        GitHost::Gitee => format!(
            "{}/user",
            state.current_config().gitee.api_base.trim_end_matches('/')
        ),
    };
    let user_resp = authorized_get(&client, host, &user_url, Some(&token))
        .await
        .map_err(|err| sunmao_shared::AppError::External(format!("无法连接代码托管: {err}")))?;
    if !user_resp.status().is_success() {
        let status = user_resp.status();
        let detail = extract_error_detail(user_resp).await;
        let msg = match detail {
            Some(detail) => format!("{} 拒绝了这个令牌 ({status}: {detail})", host_label(host)),
            None => format!("{} 拒绝了这个令牌 ({status})", host_label(host)),
        };
        return Ok(Json(failure(msg)));
    }
    let user: serde_json::Value = user_resp.json().await.map_err(|err| {
        sunmao_shared::AppError::External(format!("无法读取账号信息: {err}"))
    })?;
    let login = user.get("login").and_then(|v| v.as_str()).map(str::to_string);
    let name = user.get("name").and_then(|v| v.as_str()).map(str::to_string);
    let account_url = user
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            login.as_ref().map(|login| match host {
                GitHost::Github => format!("https://github.com/{login}"),
                GitHost::Gitee => format!("https://gitee.com/{login}"),
            })
        });
    let who = login.clone().unwrap_or_else(|| "未知用户".into());

    if let Some(repo_url) = req.repo_url.as_deref().map(str::trim).filter(|url| !url.is_empty()) {
        let (_, owner, repo) = parse_repo(repo_url).ok_or_else(|| {
            sunmao_shared::AppError::Validation("仓库地址需要是 GitHub 或 Gitee 地址".into())
        })?;
        let repo_api = match host {
            GitHost::Github => format!("https://api.github.com/repos/{owner}/{repo}"),
            GitHost::Gitee => format!(
                "{}/repos/{owner}/{repo}",
                state.current_config().gitee.api_base.trim_end_matches('/')
            ),
        };
        let repo_resp = authorized_get(&client, host, &repo_api, Some(&token))
            .await
            .map_err(|err| sunmao_shared::AppError::External(format!("无法连接仓库: {err}")))?;
        if !repo_resp.status().is_success() {
            return Ok(Json(GiteeTestResponse {
                ok: false,
                login,
                name,
                account_url,
                message: format!(
                    "账号 {who} 已连通，但打不开仓库 {owner}/{repo} ({})",
                    repo_resp.status()
                ),
            }));
        }
    }

    if let Some(id) = credential_id {
        if migrated_type {
            let _ = match account_url.as_deref() {
                Some(url) => {
                    sqlx::query(
                        "UPDATE credentials
                         SET cred_type = 'github_token',
                             data = jsonb_set(
                                 jsonb_set(data, '{account_url}', to_jsonb($2::text), true),
                                 '{username}',
                                 CASE
                                     WHEN NULLIF(BTRIM(COALESCE(data->>'username', '')), '') IS NULL
                                     THEN to_jsonb('x-access-token'::text)
                                     ELSE data->'username'
                                 END,
                                 true
                             )
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(url)
                    .execute(&state.db)
                    .await
                }
                None => {
                    sqlx::query(
                        "UPDATE credentials
                         SET cred_type = 'github_token'
                         WHERE id = $1",
                    )
                    .bind(id)
                    .execute(&state.db)
                    .await
                }
            };
        } else if let Some(url) = account_url.as_deref() {
            let _ = sqlx::query(
                "UPDATE credentials SET data = jsonb_set(data, '{account_url}', to_jsonb($2::text), true) WHERE id = $1",
            )
            .bind(id)
            .bind(url)
            .execute(&state.db)
            .await;
        }
    }

    let message = match (account_url.as_deref(), migrated_type) {
        (Some(url), true) => format!("已连接，仓库地址：{url}（已自动修正类型为 GitHub Token）"),
        (Some(url), false) => format!("已连接，仓库地址：{url}"),
        (None, true) => format!("已连接，当前账号是 {who}（已自动修正类型为 GitHub Token）"),
        (None, false) => format!("已连接，当前账号是 {who}"),
    };
    Ok(Json(GiteeTestResponse {
        ok: true,
        login,
        name,
        account_url,
        message,
    }))
}

async fn extract_error_detail(resp: reqwest::Response) -> Option<String> {
    let body = resp.json::<serde_json::Value>().await.ok()?;
    body.get("message")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 120)
        .map(str::to_string)
}

fn failure(message: String) -> GiteeTestResponse {
    GiteeTestResponse {
        ok: false,
        login: None,
        name: None,
        account_url: None,
        message,
    }
}

fn host_label(host: GitHost) -> &'static str {
    match host {
        GitHost::Github => "GitHub",
        GitHost::Gitee => "Gitee",
    }
}

fn git_http() -> reqwest::Client {
    git_http_with_timeout(15)
}

fn git_http_with_timeout(secs: u64) -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("SunMao")
        .timeout(std::time::Duration::from_secs(secs))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

async fn authorized_get(
    client: &reqwest::Client,
    host: GitHost,
    url: &str,
    token: Option<&str>,
) -> Result<reqwest::Response, reqwest::Error> {
    let mut req = client.get(url);
    if let Some(token) = token.map(str::trim).filter(|token| !token.is_empty()) {
        match host {
            GitHost::Github => {
                req = req
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28");
            }
            GitHost::Gitee => {
                req = req.query(&[("access_token", token)]);
            }
        }
    }
    req.send().await
}

fn resolve_draft_cred_type(
    explicit_cred_type: Option<&str>,
    repo_url: Option<&str>,
    token: &str,
) -> String {
    if let Some(cred_type) = explicit_cred_type.map(str::trim).filter(|v| !v.is_empty()) {
        return cred_type.to_string();
    }
    if let Some(host) = repo_url.and_then(host_of_repo) {
        return match host {
            GitHost::Github => "github_token".to_string(),
            GitHost::Gitee => "gitee_token".to_string(),
        };
    }
    if looks_like_github_token(token) {
        return "github_token".to_string();
    }
    "gitee_token".to_string()
}

async fn resolve_test_token(
    state: &AppState,
    req: &GiteeTestRequest,
) -> AppResult<(Option<Uuid>, String, String, bool)> {
    if let Some(id) = req.credential_id {
        let (cred_type, token) = load_credential_token(state, id).await?;
        let effective = effective_git_cred_type(&cred_type, &token).to_string();
        let migrated = effective != cred_type;
        return Ok((Some(id), effective, token, migrated));
    }
    let token = req
        .token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .ok_or_else(|| sunmao_shared::AppError::Validation("请提供令牌或已保存的凭证".into()))?;
    let cred_type = resolve_draft_cred_type(
        req.cred_type.as_deref(),
        req.repo_url.as_deref(),
        &token,
    );
    Ok((None, cred_type, token, false))
}

async fn resolve_saved_token(
    state: &AppState,
    id: Uuid,
    expected: Option<GitHost>,
) -> AppResult<String> {
    let (cred_type, token) = load_credential_token(state, id).await?;
    let effective = effective_git_cred_type(&cred_type, &token);
    if let Some(expected) = expected {
        if host_of_cred_type(effective) != Some(expected) {
            return Err(sunmao_shared::AppError::Validation(
                "凭证类型和仓库地址不是同一家代码托管".into(),
            ));
        }
    }
    Ok(token)
}

async fn load_credential_token(state: &AppState, id: Uuid) -> AppResult<(String, String)> {
    let row: Option<(String, serde_json::Value)> =
        sqlx::query_as("SELECT cred_type, data FROM credentials WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((cred_type, mut data)) = row else {
        return Err(sunmao_shared::AppError::NotFound(format!("凭证 {id} 不存在")));
    };
    if host_of_cred_type(&cred_type).is_none() {
        return Err(sunmao_shared::AppError::Validation(
            "只能测试 GitHub 或 Gitee 令牌".into(),
        ));
    }
    if let Some(key) = state.current_config().auth.resolved_encryption_key() {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key).map_err(|err| {
            sunmao_shared::AppError::Internal(format!("无法解密凭证: {err}"))
        })?;
    }
    let token = data
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .ok_or_else(|| sunmao_shared::AppError::Validation("这个凭证里没有令牌".into()))?;
    Ok((cred_type, token))
}

/// Git Commit Status 状态枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitStatusState {
    Pending,
    Success,
    Failure,
}

impl CommitStatusState {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Success => "success",
            Self::Failure => "failure",
        }
    }
}

/// 统一回写构建状态到 Gitee / GitHub Commit Status（失败仅记日志，不阻塞构建主流程）
pub async fn report_git_commit_status(
    db: &sqlx::PgPool,
    cfg: &sunmao_shared::AppConfig,
    build_id: Uuid,
    state: CommitStatusState,
) {
    let row: Option<(String, Option<Uuid>, Option<String>, serde_json::Value)> = sqlx::query_as(
        "SELECT p.repo_url, p.credential_id, b.commit_sha, pl.definition \
         FROM builds b \
         JOIN pipelines pl ON pl.id = b.pipeline_id \
         JOIN projects p ON p.id = pl.project_id \
         WHERE b.id = $1",
    )
    .bind(build_id)
    .fetch_optional(db)
    .await
    .unwrap_or(None);

    let Some((repo_url, cred_id_opt, commit_sha_opt, definition)) = row else {
        return;
    };
    let Some(sha) = commit_sha_opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return;
    };
    let should_report = sunmao_shared::pipeline::PipelineDef::from_json(&definition)
        .ok()
        .and_then(|d| d.triggers)
        .map(|t| t.report_commit_status)
        .unwrap_or(true);
    if !should_report {
        return;
    }

    let Some((host, owner, repo)) = parse_repo(&repo_url) else {
        return;
    };
    let Some(cred_id) = cred_id_opt else {
        tracing::debug!(build_id = %build_id, "Skipping commit status report: project has no credential");
        return;
    };

    let cred_row: Option<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT cred_type, data FROM credentials WHERE id = $1",
    )
    .bind(cred_id)
    .fetch_optional(db)
    .await
    .unwrap_or(None);
    let Some((cred_type, mut data)) = cred_row else {
        return;
    };
    if let Some(key) = cfg.auth.resolved_encryption_key().or_else(sunmao_shared::crypto::load_encryption_key) {
        if let Err(e) = sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key) {
            tracing::warn!(build_id = %build_id, error = %e, "Failed to decrypt credential for commit status");
            return;
        }
    }
    let Some(token) = data
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return;
    };

    let effective_type = effective_git_cred_type(&cred_type, &token);
    if host_of_cred_type(effective_type) != Some(host) {
        tracing::debug!(build_id = %build_id, "Skipping commit status report: credential host mismatch");
        return;
    }

    let client = git_http_with_timeout(10);
    let target_url = if cfg.server.public_url.trim().is_empty() {
        None
    } else {
        Some(format!("{}/builds/{}", cfg.server.public_url.trim_end_matches('/'), build_id))
    };
    let state_str = state.as_str();
    let desc = format!("SunMao Build: {state_str}");

    let res = match host {
        GitHost::Gitee => {
            let url = format!(
                "{}/repos/{}/{}/statuses/{}",
                cfg.gitee.api_base.trim_end_matches('/'),
                owner,
                repo,
                sha
            );
            let mut body = serde_json::json!({
                "access_token": token,
                "state": state_str,
                "description": desc,
                "context": "sunmao-ci",
            });
            if let Some(ref tu) = target_url {
                body["target_url"] = serde_json::Value::String(tu.clone());
            }
            client.post(&url).json(&body).send().await
        }
        GitHost::Github => {
            let url = format!("https://api.github.com/repos/{owner}/{repo}/statuses/{sha}");
            let mut body = serde_json::json!({
                "state": state_str,
                "description": desc,
                "context": "sunmao-ci",
            });
            if let Some(ref tu) = target_url {
                body["target_url"] = serde_json::Value::String(tu.clone());
            }
            client
                .post(&url)
                .header("User-Agent", "SunMao-CI")
                .header("Accept", "application/vnd.github+json")
                .bearer_auth(&token)
                .json(&body)
                .send()
                .await
        }
    };

    match res {
        Ok(resp) if resp.status().is_success() => {
            tracing::debug!(build_id = %build_id, sha = %sha, state = state_str, "Reported git commit status");
        }
        Ok(resp) => {
            tracing::warn!(build_id = %build_id, status = %resp.status(), "Git host rejected commit status update");
        }
        Err(e) => {
            tracing::warn!(build_id = %build_id, error = %e, "Failed to report git commit status");
        }
    }
}

/// 用令牌查出账号主页（例如 `https://github.com/xielforever`）。失败时返回 None，不阻断保存/列表。
pub async fn lookup_account_url(api_base: &str, cred_type: &str, token: &str) -> Option<String> {
    let effective = effective_git_cred_type(cred_type, token);
    let host = host_of_cred_type(effective)?;
    let client = git_http_with_timeout(5);
    let url = match host {
        GitHost::Github => "https://api.github.com/user".to_string(),
        GitHost::Gitee => format!("{}/user", api_base.trim_end_matches('/')),
    };
    let resp = authorized_get(&client, host, &url, Some(token)).await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let user: serde_json::Value = resp.json().await.ok()?;
    user.get("html_url")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            user.get("login").and_then(|v| v.as_str()).map(|login| match host {
                GitHost::Github => format!("https://github.com/{login}"),
                GitHost::Gitee => format!("https://gitee.com/{login}"),
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_host_and_parse_repo_github_and_gitee() {
        assert_eq!(
            parse_repo("https://github.com/xielforever/SunMao.git"),
            Some((GitHost::Github, "xielforever".into(), "SunMao".into()))
        );
        assert_eq!(
            parse_repo("https://GitHub.com/xielforever/SunMao/"),
            Some((GitHost::Github, "xielforever".into(), "SunMao".into()))
        );
        assert_eq!(
            parse_repo("git@github.com:xielforever/SunMao.git"),
            Some((GitHost::Github, "xielforever".into(), "SunMao".into()))
        );
        assert_eq!(
            parse_repo("ssh://git@github.com/xielforever/SunMao.git"),
            Some((GitHost::Github, "xielforever".into(), "SunMao".into()))
        );
        assert_eq!(
            parse_repo("https://gitee.com/org/demo.git"),
            Some((GitHost::Gitee, "org".into(), "demo".into()))
        );
        assert_eq!(parse_repo("https://github.com/xielforever"), None);
        assert_eq!(parse_repo("https://example.com/a/b"), None);
    }

    #[test]
    fn test_looks_like_github_token() {
        assert!(looks_like_github_token("ghp_123456"));
        assert!(looks_like_github_token("github_pat_11ABC"));
        assert!(looks_like_github_token("gho_token"));
        assert!(!looks_like_github_token("abcdef1234567890abcdef1234567890"));
    }

    #[test]
    fn test_resolve_draft_cred_type_respects_explicit_github() {
        assert_eq!(
            resolve_draft_cred_type(Some("github_token"), None, "plain-token"),
            "github_token"
        );
        assert_eq!(
            resolve_draft_cred_type(Some("gitee_token"), None, "plain-token"),
            "gitee_token"
        );
        assert_eq!(
            resolve_draft_cred_type(None, Some("https://github.com/xielforever/SunMao"), "plain"),
            "github_token"
        );
        assert_eq!(
            resolve_draft_cred_type(None, None, "ghp_secret123"),
            "github_token"
        );
        assert_eq!(
            resolve_draft_cred_type(None, None, "github_pat_secret123"),
            "github_token"
        );
        assert_eq!(
            resolve_draft_cred_type(None, None, "gitee_plain_token"),
            "gitee_token"
        );
    }

    #[test]
    fn test_effective_git_cred_type_upgrades_legacy_github_token() {
        assert_eq!(effective_git_cred_type("gitee_token", "ghp_abc"), "github_token");
        assert_eq!(effective_git_cred_type("gitee_token", "github_pat_abc"), "github_token");
        assert_eq!(effective_git_cred_type("gitee_token", "123456abcdef"), "gitee_token");
        assert_eq!(effective_git_cred_type("github_token", "any"), "github_token");
    }
}
