//! 统一 Git 代码托管平台集成（GitHub / Gitee / GitLab / 通用自托管 Git）
//!
//! 基于统一 `git_token` 凭证（通过 `data.provider` 区分宿主平台）提供：
//! - `GET /api/git/branches` 分支列表获取
//! - `test_git_token_data` 供统一凭证连通性测试端点调用
//! - `lookup_account_url` 账号主页解析
//! - `report_git_commit_status` 构建 Commit Status 回写

use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_state::AppState;
use sunmao_shared::dto::TestCredentialResponse;
use sunmao_shared::error::{AppError, AppResult};

/// 分支信息
#[derive(Debug, Serialize)]
pub struct BranchInfo {
    pub name: String,
}

/// 分支查询参数 (`GET /api/git/branches`)
#[derive(Debug, Deserialize)]
pub struct BranchQuery {
    pub repo_url: String,
    #[serde(default)]
    pub credential_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHost {
    Github,
    Gitee,
    Gitlab,
    Generic,
}

pub fn parse_git_provider(raw: Option<&str>) -> Option<GitHost> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("github") => Some(GitHost::Github),
        Some("gitee") => Some(GitHost::Gitee),
        Some("gitlab") => Some(GitHost::Gitlab),
        Some("generic") => Some(GitHost::Generic),
        _ => None,
    }
}

/// 规范化 Git 实例基址（默认 `https://gitlab.com`，自动去掉末尾 `/` 与 `/api/v4`）。
pub fn normalize_gitlab_base_url(raw: Option<&str>) -> String {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return "https://gitlab.com".to_string();
    }
    let with_scheme = if trimmed.to_ascii_lowercase().starts_with("http://")
        || trimmed.to_ascii_lowercase().starts_with("https://")
    {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let mut base = with_scheme.trim_end_matches('/').to_string();
    if base.to_ascii_lowercase().ends_with("/api/v4") {
        let new_len = base.len() - "/api/v4".len();
        base.truncate(new_len);
    }
    let base = base.trim_end_matches('/').to_string();
    if base.is_empty() || base.eq_ignore_ascii_case("http:") || base.eq_ignore_ascii_case("https:")
    {
        "https://gitlab.com".to_string()
    } else {
        base
    }
}

fn gitlab_api_base(base_url: Option<&str>) -> String {
    format!("{}/api/v4", normalize_gitlab_base_url(base_url))
}

/// 从 `http(s)://[user@]host[:port]/...` 提取 `scheme://host[:port]`。
fn extract_origin_from_repo_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let scheme = if lower.starts_with("https://") {
        "https://"
    } else if lower.starts_with("http://") {
        "http://"
    } else {
        return None;
    };
    let rest = &trimmed[scheme.len()..];
    let authority = rest.split('/').next()?.trim();
    if authority.is_empty() {
        return None;
    }
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    if host_port.is_empty() {
        return None;
    }
    Some(format!("{scheme}{host_port}"))
}

/// 从 HTTP(S) / SSH URL 提取小写主机名（不含端口与用户信息）。
pub fn extract_hostname(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let authority = if let Some((_, after_scheme)) = trimmed.split_once("://") {
        after_scheme.split('/').next()?
    } else if let Some((left, _)) = trimmed.split_once(':') {
        left
    } else {
        trimmed.split('/').next()?
    };
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port.split(']').next()?.trim_start_matches('[')
    } else {
        host_port.split(':').next()?
    };
    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

/// 提取仓库完整路径（支持 GitLab 多级子组 `group/subgroup/repo`），至少包含一个 `/`。
pub fn extract_repo_path(url: &str) -> Option<String> {
    let mut cleaned = url.trim().trim_end_matches('/');
    cleaned = cleaned
        .strip_suffix(".git")
        .unwrap_or(cleaned)
        .trim_end_matches('/');
    let path = if let Some((_, after_scheme)) = cleaned.split_once("://") {
        after_scheme.split_once('/')?.1
    } else if let Some((_, after_colon)) = cleaned.split_once(':') {
        after_colon
    } else {
        return None;
    };
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    Some(parts.join("/"))
}

pub fn url_encode_gitlab_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub fn host_of_repo(url: &str) -> Option<GitHost> {
    let host = extract_hostname(url)?;
    if host == "github.com" {
        Some(GitHost::Github)
    } else if host == "gitee.com" {
        Some(GitHost::Gitee)
    } else if host == "gitlab.com" {
        Some(GitHost::Gitlab)
    } else {
        None
    }
}

pub fn parse_repo(url: &str) -> Option<(GitHost, String, String)> {
    let host = host_of_repo(url)?;
    let path = extract_repo_path(url)?;
    let mut parts = path.splitn(2, '/');
    let owner = parts.next()?.to_string();
    let repo = parts.next()?.to_string();
    Some((host, owner, repo))
}

fn infer_provider_from_token_or_repo(data: &serde_json::Value, repo_url: Option<&str>) -> GitHost {
    if let Some(p) = parse_git_provider(data.get("provider").and_then(|v| v.as_str())) {
        return p;
    }
    if let Some(h) = repo_url.and_then(host_of_repo) {
        return h;
    }
    if repo_url.and_then(extract_hostname).is_some_and(|h| h.contains("gitlab")) {
        return GitHost::Gitlab;
    }
    GitHost::Generic
}

/// GET /api/git/branches?repo_url=...
///
/// 获取 GitHub、Gitee 或 GitLab 仓库的分支列表。
pub async fn list_branches(
    State(state): State<AppState>,
    Query(query): Query<BranchQuery>,
) -> AppResult<Json<Vec<BranchInfo>>> {
    let saved_cred = match query.credential_id {
        Some(id) => Some(load_git_credential(&state, id).await?),
        None => None,
    };

    let inferred_host = host_of_repo(&query.repo_url);
    let is_gitlab_by_cred = saved_cred
        .as_ref()
        .is_some_and(|(host, _, _)| *host == GitHost::Gitlab);
    let is_gitlab_by_url = inferred_host == Some(GitHost::Gitlab)
        || extract_hostname(&query.repo_url).is_some_and(|h| h.contains("gitlab"));

    let (host, url, token) = if is_gitlab_by_cred
        || (saved_cred.is_none() && is_gitlab_by_url)
    {
        if matches!(inferred_host, Some(GitHost::Github | GitHost::Gitee)) {
            return Err(AppError::Validation(
                "凭证配置的托管平台和仓库地址不匹配".into(),
            ));
        }
        let project_path = extract_repo_path(&query.repo_url)
            .ok_or_else(|| AppError::Validation("仓库地址需要包含完整的项目路径".into()))?;
        let origin = extract_origin_from_repo_url(&query.repo_url);
        let cred_base = saved_cred.as_ref().and_then(|(_, _, b)| b.as_deref());
        let api_base = gitlab_api_base(cred_base.or(origin.as_deref()));
        let encoded = url_encode_gitlab_path(&project_path);
        let url = format!("{api_base}/projects/{encoded}/repository/branches?per_page=100");
        let tok = saved_cred.map(|(_, t, _)| t);
        (GitHost::Gitlab, url, tok)
    } else if saved_cred
        .as_ref()
        .is_some_and(|(host, _, _)| *host == GitHost::Generic)
    {
        return Err(AppError::Validation(
            "通用 Git Token 未接入平台分支 API，请手动输入分支名".into(),
        ));
    } else {
        let (host, owner, repo) = parse_repo(&query.repo_url).ok_or_else(|| {
            AppError::Validation("仓库地址需要是 GitHub、Gitee 或 GitLab 地址".into())
        })?;
        let token = match saved_cred {
            Some((cred_host, tok, _)) => {
                if cred_host != host {
                    return Err(AppError::Validation(
                        "凭证配置的托管平台和仓库地址不匹配".into(),
                    ));
                }
                Some(tok)
            }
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
            GitHost::Gitlab | GitHost::Generic => unreachable!(),
        };
        (host, url, token)
    };

    let client = git_http();
    let resp = authorized_get(&client, host, &url, token.as_deref())
        .await
        .map_err(|err| AppError::External(format!("分支列表请求失败: {err}")))?;

    if !resp.status().is_success() {
        return Err(AppError::External(format!(
            "分支列表返回 {}",
            resp.status()
        )));
    }

    let branches: Vec<serde_json::Value> = resp
        .json()
        .await
        .map_err(|err| AppError::External(format!("无法读取分支列表: {err}")))?;
    let items = branches
        .iter()
        .filter_map(|b| {
            b.get("name")
                .and_then(|n| n.as_str())
                .map(|name| BranchInfo {
                    name: name.to_string(),
                })
        })
        .collect();
    Ok(Json(items))
}

/// 统一测试 `git_token` 凭证数据（供已保存凭证测试与草稿测试共用）
pub async fn test_git_token_data(
    state: &AppState,
    credential_id: Option<Uuid>,
    data: &serde_json::Value,
    repo_url: Option<&str>,
) -> AppResult<TestCredentialResponse> {
    let started = std::time::Instant::now();
    let token = data
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation("缺少访问令牌 token".into()))?;
    let username = data
        .get("username")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("oauth2");
    let explicit_base_url = data
        .get("base_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let repo_url_opt = repo_url.map(str::trim).filter(|s| !s.is_empty());
    let host = infer_provider_from_token_or_repo(data, repo_url_opt);

    if host == GitHost::Generic {
        let Some(target_repo) = repo_url_opt.or(explicit_base_url.as_deref()) else {
            return Ok(test_failure(
                "通用 Git Token 请在测试时提供仓库地址或实例 Base URL",
            ));
        };
        let probe_url = if repo_url_opt.is_some() {
            let trimmed = target_repo.trim_end_matches('/');
            format!("{trimmed}/info/refs?service=git-upload-pack")
        } else {
            normalize_gitlab_base_url(Some(target_repo))
        };
        let client = git_http();
        let resp = match client
            .get(&probe_url)
            .basic_auth(username, Some(token))
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return Ok(test_failure(format!("无法连接通用 Git 实例: {e}")));
            }
        };
        let code = resp.status().as_u16();
        let latency_ms = started.elapsed().as_millis() as u64;
        return Ok(TestCredentialResponse {
            ok: resp.status().is_success(),
            message: if resp.status().is_success() {
                format!("通用 Git 仓库连通与认证通过 (HTTP {code})")
            } else {
                format!("通用 Git 仓库认证失败 (HTTP {code})")
            },
            driver: "git_host".into(),
            details: Some(serde_json::json!({ "provider": "generic", "probe_url": probe_url })),
            login: None,
            name: None,
            account_url: explicit_base_url,
            registry: None,
            status_code: Some(code),
            latency_ms: Some(latency_ms),
        });
    }

    if let Some(repo_url) = repo_url_opt {
        let repo_host = host_of_repo(repo_url);
        if host == GitHost::Gitlab {
            if matches!(repo_host, Some(GitHost::Github | GitHost::Gitee)) {
                return Ok(test_failure(
                    "这个凭证配置为 GitLab 平台，和仓库地址不是同一家代码托管",
                ));
            }
            if let Some(ref base) = explicit_base_url {
                let norm_base = normalize_gitlab_base_url(Some(base));
                if let (Some(base_host), Some(url_host)) =
                    (extract_hostname(&norm_base), extract_hostname(repo_url))
                {
                    if base_host != url_host {
                        return Ok(test_failure(format!(
                            "凭证配置的 GitLab 实例 ({base_host}) 与仓库地址 ({url_host}) 不匹配"
                        )));
                    }
                }
            }
        } else if repo_host != Some(host) {
            let expected = host_label(host);
            return Ok(test_failure(format!(
                "这个凭证配置为 {expected} 平台，和仓库地址不是同一家代码托管"
            )));
        }
    }

    let repo_origin = repo_url_opt.and_then(extract_origin_from_repo_url);
    let gitlab_base = normalize_gitlab_base_url(
        explicit_base_url
            .as_deref()
            .or(repo_origin.as_deref()),
    );

    let client = git_http();
    let user_url = match host {
        GitHost::Github => "https://api.github.com/user".to_string(),
        GitHost::Gitee => format!(
            "{}/user",
            state.current_config().gitee.api_base.trim_end_matches('/')
        ),
        GitHost::Gitlab => format!("{gitlab_base}/api/v4/user"),
        GitHost::Generic => unreachable!(),
    };
    let user_resp = authorized_get(&client, host, &user_url, Some(token))
        .await
        .map_err(|err| AppError::External(format!("无法连接代码托管: {err}")))?;
    if !user_resp.status().is_success() {
        let status = user_resp.status();
        let status_code = status.as_u16();
        let detail = extract_error_detail(user_resp).await;
        let msg = match detail {
            Some(detail) => format!("{} 拒绝了这个令牌 ({status}: {detail})", host_label(host)),
            None => format!("{} 拒绝了这个令牌 ({status})", host_label(host)),
        };
        return Ok(TestCredentialResponse {
            ok: false,
            message: msg,
            driver: "git_host".into(),
            details: None,
            login: None,
            name: None,
            account_url: None,
            registry: None,
            status_code: Some(status_code),
            latency_ms: Some(started.elapsed().as_millis() as u64),
        });
    }

    let user: serde_json::Value = user_resp
        .json()
        .await
        .map_err(|err| AppError::External(format!("无法读取账号信息: {err}")))?;
    let login = match host {
        GitHost::Gitlab => user
            .get("username")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        _ => user
            .get("login")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    };
    let name = user.get("name").and_then(|v| v.as_str()).map(str::to_string);
    let account_url = match host {
        GitHost::Gitlab => user
            .get("web_url")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| login.as_ref().map(|u| format!("{gitlab_base}/{u}"))),
        _ => user
            .get("html_url")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| {
                login.as_ref().map(|login| match host {
                    GitHost::Github => format!("https://github.com/{login}"),
                    GitHost::Gitee => format!("https://gitee.com/{login}"),
                    GitHost::Gitlab => format!("{gitlab_base}/{login}"),
                    GitHost::Generic => unreachable!(),
                })
            }),
    };
    let who = login.clone().unwrap_or_else(|| "未知用户".into());

    if let Some(repo_url) = repo_url_opt {
        let (repo_label, repo_api) = if host == GitHost::Gitlab {
            let project_path = extract_repo_path(repo_url)
                .ok_or_else(|| AppError::Validation("仓库地址需要包含完整的 GitLab 项目路径".into()))?;
            let encoded = url_encode_gitlab_path(&project_path);
            (
                project_path,
                format!("{gitlab_base}/api/v4/projects/{encoded}"),
            )
        } else {
            let (_, owner, repo) = parse_repo(repo_url)
                .ok_or_else(|| AppError::Validation("仓库地址需要是 GitHub 或 Gitee 地址".into()))?;
            let api = match host {
                GitHost::Github => format!("https://api.github.com/repos/{owner}/{repo}"),
                GitHost::Gitee => format!(
                    "{}/repos/{owner}/{repo}",
                    state.current_config().gitee.api_base.trim_end_matches('/')
                ),
                GitHost::Gitlab | GitHost::Generic => unreachable!(),
            };
            (format!("{owner}/{repo}"), api)
        };
        let repo_resp = authorized_get(&client, host, &repo_api, Some(token))
            .await
            .map_err(|err| AppError::External(format!("无法连接仓库: {err}")))?;
        if !repo_resp.status().is_success() {
            let code = repo_resp.status().as_u16();
            return Ok(TestCredentialResponse {
                ok: false,
                message: format!(
                    "账号 {who} 已连通，但打不开仓库 {repo_label} ({})",
                    repo_resp.status()
                ),
                driver: "git_host".into(),
                details: Some(serde_json::json!({ "repo": repo_label })),
                login,
                name,
                account_url,
                registry: None,
                status_code: Some(code),
                latency_ms: Some(started.elapsed().as_millis() as u64),
            });
        }
    }

    if let (Some(id), Some(url)) = (credential_id, account_url.as_deref()) {
        let _ = sqlx::query(
            "UPDATE credentials SET data = jsonb_set(data, '{account_url}', to_jsonb($2::text), true), updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(url)
        .execute(&state.db)
        .await;
    }

    let message = match account_url.as_deref() {
        Some(url) => format!("已连接 ({})，账号主页：{url}", host_label(host)),
        None => format!("已连接 ({})，当前账号是 {who}", host_label(host)),
    };

    Ok(TestCredentialResponse {
        ok: true,
        message,
        driver: "git_host".into(),
        details: Some(serde_json::json!({ "provider": host_slug(host) })),
        login,
        name,
        account_url,
        registry: None,
        status_code: Some(200),
        latency_ms: Some(started.elapsed().as_millis() as u64),
    })
}

async fn extract_error_detail(resp: reqwest::Response) -> Option<String> {
    let body = resp.json::<serde_json::Value>().await.ok()?;
    body.get("message")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 120)
        .map(str::to_string)
}

fn test_failure(message: impl Into<String>) -> TestCredentialResponse {
    TestCredentialResponse {
        ok: false,
        message: message.into(),
        driver: "git_host".into(),
        details: None,
        login: None,
        name: None,
        account_url: None,
        registry: None,
        status_code: None,
        latency_ms: None,
    }
}

fn host_label(host: GitHost) -> &'static str {
    match host {
        GitHost::Github => "GitHub",
        GitHost::Gitee => "Gitee",
        GitHost::Gitlab => "GitLab",
        GitHost::Generic => "通用 Git",
    }
}

fn host_slug(host: GitHost) -> &'static str {
    match host {
        GitHost::Github => "github",
        GitHost::Gitee => "gitee",
        GitHost::Gitlab => "gitlab",
        GitHost::Generic => "generic",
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
            GitHost::Gitlab => {
                req = req.header("PRIVATE-TOKEN", token);
            }
            GitHost::Generic => {}
        }
    }
    req.send().await
}

async fn load_git_credential(
    state: &AppState,
    id: Uuid,
) -> AppResult<(GitHost, String, Option<String>)> {
    let row: Option<(String, serde_json::Value)> =
        sqlx::query_as("SELECT cred_type, data FROM credentials WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some((cred_type, mut data)) = row else {
        return Err(AppError::NotFound(format!("凭证 {id} 不存在")));
    };
    if cred_type != "git_token" {
        return Err(AppError::Validation(
            "只能使用 git_token 类型凭证获取 HTTPS 分支列表".into(),
        ));
    }
    if let Some(key) = state.current_config().auth.resolved_encryption_key() {
        sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
            .map_err(|err| AppError::Internal(format!("无法解密凭证: {err}")))?;
    }
    let provider = parse_git_provider(data.get("provider").and_then(|v| v.as_str()))
        .unwrap_or(GitHost::Gitlab);
    let token = data
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .ok_or_else(|| AppError::Validation("这个凭证里没有令牌".into()))?;
    let base_url = data
        .get("base_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    Ok((provider, token, base_url))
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

/// 统一回写构建状态到 Gitee / GitHub / GitLab Commit Status（失败仅记日志，不阻塞构建主流程）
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
    let Some(sha) = commit_sha_opt
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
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

    let Some(cred_id) = cred_id_opt else {
        tracing::debug!(build_id = %build_id, "Skipping commit status report: project has no credential");
        return;
    };

    let cred_row: Option<(String, serde_json::Value)> =
        sqlx::query_as("SELECT cred_type, data FROM credentials WHERE id = $1")
            .bind(cred_id)
            .fetch_optional(db)
            .await
            .unwrap_or(None);
    let Some((cred_type, mut data)) = cred_row else {
        return;
    };
    if cred_type != "git_token" {
        return;
    }
    if let Some(key) = cfg
        .auth
        .resolved_encryption_key()
        .or_else(sunmao_shared::crypto::load_encryption_key)
    {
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
    let cred_base_url = data
        .get("base_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let Some(cred_host) = parse_git_provider(data.get("provider").and_then(|v| v.as_str())) else {
        return;
    };
    if cred_host == GitHost::Generic {
        return;
    }
    let repo_host = host_of_repo(&repo_url);

    let client = git_http_with_timeout(10);
    let target_url = if cfg.server.public_url.trim().is_empty() {
        None
    } else {
        Some(format!(
            "{}/builds/{}",
            cfg.server.public_url.trim_end_matches('/'),
            build_id
        ))
    };
    let state_str = state.as_str();
    let desc = format!("SunMao Build: {state_str}");

    let res = if cred_host == GitHost::Gitlab || repo_host == Some(GitHost::Gitlab) {
        if cred_host != GitHost::Gitlab || matches!(repo_host, Some(GitHost::Github | GitHost::Gitee))
        {
            tracing::debug!(build_id = %build_id, "Skipping commit status report: credential host mismatch");
            return;
        }
        let Some(project_path) = extract_repo_path(&repo_url) else {
            return;
        };
        let origin = extract_origin_from_repo_url(&repo_url);
        let base = gitlab_api_base(cred_base_url.as_deref().or(origin.as_deref()));
        let encoded = url_encode_gitlab_path(&project_path);
        let url = format!("{base}/projects/{encoded}/statuses/{sha}");
        let gitlab_state = match state {
            CommitStatusState::Pending => "pending",
            CommitStatusState::Success => "success",
            CommitStatusState::Failure => "failed",
        };
        let mut body = serde_json::json!({
            "state": gitlab_state,
            "name": "sunmao-ci",
            "description": desc,
        });
        if let Some(ref tu) = target_url {
            body["target_url"] = serde_json::Value::String(tu.clone());
        }
        client
            .post(&url)
            .header("PRIVATE-TOKEN", &token)
            .json(&body)
            .send()
            .await
    } else {
        let Some((host, owner, repo)) = parse_repo(&repo_url) else {
            return;
        };
        if cred_host != host {
            tracing::debug!(build_id = %build_id, "Skipping commit status report: credential host mismatch");
            return;
        }
        match host {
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
            GitHost::Gitlab | GitHost::Generic => unreachable!(),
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

/// 根据 `provider` 用令牌查出账号主页（失败时返回 None，不阻断保存/列表）。
pub async fn lookup_account_url(
    api_base: &str,
    provider: &str,
    token: &str,
    custom_base_url: Option<&str>,
) -> Option<String> {
    let host = parse_git_provider(Some(provider))?;
    if host == GitHost::Generic {
        return custom_base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| normalize_gitlab_base_url(Some(s)));
    }
    let client = git_http_with_timeout(5);
    let gitlab_base = normalize_gitlab_base_url(custom_base_url);
    let url = match host {
        GitHost::Github => "https://api.github.com/user".to_string(),
        GitHost::Gitee => format!("{}/user", api_base.trim_end_matches('/')),
        GitHost::Gitlab => format!("{gitlab_base}/api/v4/user"),
        GitHost::Generic => unreachable!(),
    };
    let resp = authorized_get(&client, host, &url, Some(token)).await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let user: serde_json::Value = resp.json().await.ok()?;
    if host == GitHost::Gitlab {
        return user
            .get("web_url")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| {
                user.get("username")
                    .and_then(|v| v.as_str())
                    .map(|u| format!("{gitlab_base}/{u}"))
            });
    }
    user.get("html_url")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            user.get("login").and_then(|v| v.as_str()).map(|login| match host {
                GitHost::Github => format!("https://github.com/{login}"),
                GitHost::Gitee => format!("https://gitee.com/{login}"),
                GitHost::Gitlab => format!("{gitlab_base}/{login}"),
                GitHost::Generic => unreachable!(),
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
            parse_repo("https://gitee.com/org/demo.git"),
            Some((GitHost::Gitee, "org".into(), "demo".into()))
        );
        assert_eq!(parse_repo("https://github.com/xielforever"), None);
        assert_eq!(parse_repo("https://example.com/a/b"), None);
    }

    #[test]
    fn test_gitlab_helpers_and_providers() {
        assert_eq!(normalize_gitlab_base_url(None), "https://gitlab.com");
        assert_eq!(
            normalize_gitlab_base_url(Some("http://gitlab.internal:8080/api/v4/")),
            "http://gitlab.internal:8080"
        );
        assert_eq!(
            extract_repo_path("https://gitlab.example.com/group/subgroup/app.git"),
            Some("group/subgroup/app".into())
        );
        assert_eq!(
            url_encode_gitlab_path("group/subgroup/app"),
            "group%2Fsubgroup%2Fapp"
        );
        assert_eq!(parse_git_provider(Some("GitLab")), Some(GitHost::Gitlab));
        assert_eq!(parse_git_provider(Some("generic")), Some(GitHost::Generic));
        assert_eq!(parse_git_provider(Some("unknown")), None);
    }
}
