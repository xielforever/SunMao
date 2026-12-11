//! Webhook 处理端点（Gitee / GitHub / GitLab）
//!
//! 支持 Push（多分支/路径过滤）、Tag 与 Pull/Merge Request 事件，
//! 按 Pipeline `triggers` 声明精确匹配并注入上下文变量。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit_full;
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::pipeline::{PipelineDef, TriggerConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitProvider {
    Gitee,
    Github,
    Gitlab,
}

impl GitProvider {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Gitee => "gitee",
            Self::Github => "github",
            Self::Gitlab => "gitlab",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitEventKind {
    Push,
    Tag,
    PullRequest,
}

impl GitEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Tag => "tag",
            Self::PullRequest => "pull_request",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NormalizedGitEvent {
    pub provider: GitProvider,
    pub repo_urls: Vec<String>,
    pub event_kind: GitEventKind,
    pub branch: String,
    pub target_branch: Option<String>,
    pub pr_number: Option<u64>,
    pub commit_sha: Option<String>,
    pub commit_msg: Option<String>,
    pub changed_files: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct WebhookRepo {
    #[serde(default)]
    url: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    clone_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WebhookCommit {
    #[serde(default)]
    id: String,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    added: Vec<String>,
    #[serde(default)]
    modified: Vec<String>,
    #[serde(default)]
    removed: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PushPayload {
    repository: WebhookRepo,
    #[serde(default)]
    r#ref: String,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    head_commit: Option<WebhookCommit>,
    #[serde(default)]
    commits: Vec<WebhookCommit>,
}

#[derive(Debug, Deserialize)]
struct PrBranchRef {
    #[serde(default)]
    r#ref: String,
    #[serde(default)]
    sha: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PrObject {
    #[serde(default)]
    number: u64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    head: Option<PrBranchRef>,
    #[serde(default)]
    base: Option<PrBranchRef>,
}

#[derive(Debug, Deserialize)]
struct PullRequestPayload {
    #[serde(default)]
    action: String,
    #[serde(default)]
    number: Option<u64>,
    #[serde(default)]
    pull_request: Option<PrObject>,
    #[serde(default)]
    source_branch: Option<String>,
    #[serde(default)]
    target_branch: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    iid: Option<u64>,
    repository: WebhookRepo,
}

fn collect_repo_candidates(repo: &WebhookRepo) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in [
        repo.html_url.as_deref(),
        repo.clone_url.as_deref(),
        Some(repo.url.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let no_git = trimmed.strip_suffix(".git").unwrap_or(trimmed);
        for candidate in [no_git.to_string(), format!("{no_git}.git")] {
            if seen.insert(candidate.clone()) {
                out.push(candidate);
            }
        }
    }
    out
}

fn collect_changed_files(commits: &[WebhookCommit]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for c in commits {
        for f in c.added.iter().chain(c.modified.iter()).chain(c.removed.iter()) {
            let trimmed = f.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                files.push(trimmed.to_string());
            }
        }
    }
    files
}

fn normalize_push_payload(provider: GitProvider, payload: PushPayload) -> Option<NormalizedGitEvent> {
    if payload.deleted
        || payload
            .after
            .as_deref()
            .is_some_and(|sha| !sha.is_empty() && sha.chars().all(|c| c == '0'))
    {
        return None;
    }

    let (event_kind, branch) = if let Some(tag) = payload.r#ref.strip_prefix("refs/tags/") {
        (GitEventKind::Tag, tag.to_string())
    } else if let Some(b) = payload.r#ref.strip_prefix("refs/heads/") {
        (GitEventKind::Push, b.to_string())
    } else {
        (GitEventKind::Push, payload.r#ref.clone())
    };
    if branch.trim().is_empty() {
        return None;
    }

    let commit_sha = payload
        .head_commit
        .as_ref()
        .map(|c| c.id.clone())
        .filter(|s| !s.is_empty())
        .or(payload.after.clone())
        .or_else(|| payload.commits.last().map(|c| c.id.clone()));
    let commit_msg = payload
        .head_commit
        .as_ref()
        .and_then(|c| c.message.clone())
        .or_else(|| payload.commits.last().and_then(|c| c.message.clone()));

    let mut changed_files = collect_changed_files(&payload.commits);
    if let Some(ref hc) = payload.head_commit {
        for f in hc.added.iter().chain(hc.modified.iter()).chain(hc.removed.iter()) {
            if !changed_files.contains(f) {
                changed_files.push(f.clone());
            }
        }
    }

    Some(NormalizedGitEvent {
        provider,
        repo_urls: collect_repo_candidates(&payload.repository),
        event_kind,
        branch,
        target_branch: None,
        pr_number: None,
        commit_sha,
        commit_msg,
        changed_files,
    })
}

fn normalize_pr_payload(provider: GitProvider, payload: PullRequestPayload) -> Option<NormalizedGitEvent> {
    let action = payload.action.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "open" | "opened" | "update" | "synchronize" | "reopen" | "reopened") {
        return None;
    }

    let pr_obj = payload.pull_request.as_ref();
    let head_branch = pr_obj
        .and_then(|p| p.head.as_ref())
        .map(|h| h.r#ref.clone())
        .or(payload.source_branch)
        .unwrap_or_default();
    let target_branch = pr_obj
        .and_then(|p| p.base.as_ref())
        .map(|b| b.r#ref.clone())
        .or(payload.target_branch)
        .filter(|s| !s.trim().is_empty());

    if head_branch.trim().is_empty() {
        return None;
    }

    let pr_number = pr_obj
        .map(|p| p.number)
        .filter(|&n| n > 0)
        .or(payload.number)
        .or(payload.iid);
    let commit_sha = pr_obj.and_then(|p| p.head.as_ref()).and_then(|h| h.sha.clone());
    let commit_msg = pr_obj.and_then(|p| p.title.clone()).or(payload.title);

    Some(NormalizedGitEvent {
        provider,
        repo_urls: collect_repo_candidates(&payload.repository),
        event_kind: GitEventKind::PullRequest,
        branch: head_branch,
        target_branch,
        pr_number,
        commit_sha,
        commit_msg,
        changed_files: Vec::new(),
    })
}

fn decrypt_stored_secret(state: &AppState, enc_opt: Option<&str>) -> Option<String> {
    let raw = enc_opt.map(str::trim).filter(|s| !s.is_empty())?;
    if let Some(cipher) = raw.strip_prefix("enc:") {
        let key = state
            .current_config()
            .auth
            .resolved_encryption_key()
            .or_else(sunmao_shared::crypto::load_encryption_key)?;
        sunmao_shared::crypto::decrypt(cipher, &key)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        Some(raw.to_string())
    }
}

/// 按项目 > 代码源 > Nacos 配置的三级优先级解析生效的 Webhook 密钥。
async fn resolve_webhook_secret_tiered(
    state: &AppState,
    repo_urls: &[String],
    provider_id: Option<Uuid>,
    fallback_nacos: &str,
) -> AppResult<String> {
    if !repo_urls.is_empty() {
        let proj_row: Option<(Option<String>, Option<Uuid>)> = if let Some(gp_id) = provider_id {
            sqlx::query_as(
                "SELECT webhook_secret_enc, git_provider_id FROM projects \
                 WHERE (git_provider_id = $1 AND repo_url = ANY($2)) OR repo_url = ANY($2) \
                 ORDER BY (git_provider_id = $1) DESC LIMIT 1",
            )
            .bind(gp_id)
            .bind(repo_urls)
            .fetch_optional(&state.db)
            .await?
        } else {
            sqlx::query_as(
                "SELECT webhook_secret_enc, git_provider_id FROM projects WHERE repo_url = ANY($1) LIMIT 1",
            )
            .bind(repo_urls)
            .fetch_optional(&state.db)
            .await?
        };
        if let Some((proj_sec_enc, matched_gp_id)) = proj_row {
            if let Some(sec) = decrypt_stored_secret(state, proj_sec_enc.as_deref()) {
                return Ok(sec);
            }
            if let Some(gp_id) = provider_id.or(matched_gp_id) {
                let gp_sec_enc: Option<String> = sqlx::query_scalar(
                    "SELECT webhook_secret_enc FROM git_providers WHERE id = $1",
                )
                .bind(gp_id)
                .fetch_optional(&state.db)
                .await?
                .flatten();
                if let Some(sec) = decrypt_stored_secret(state, gp_sec_enc.as_deref()) {
                    return Ok(sec);
                }
            }
        }
    }

    if let Some(gp_id) = provider_id {
        let gp_sec_enc: Option<String> =
            sqlx::query_scalar("SELECT webhook_secret_enc FROM git_providers WHERE id = $1")
                .bind(gp_id)
                .fetch_optional(&state.db)
                .await?
                .flatten();
        if let Some(sec) = decrypt_stored_secret(state, gp_sec_enc.as_deref()) {
            return Ok(sec);
        }
    }

    Ok(fallback_nacos.to_string())
}

fn verify_provider_headers(
    provider: GitProvider,
    secret: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> AppResult<()> {
    if secret.trim().is_empty() {
        return Ok(());
    }
    match provider {
        GitProvider::Github => {
            let sig = headers
                .get("X-Hub-Signature-256")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if !verify_github_signature(secret, body, sig) {
                return Err(AppError::Unauthorized("Invalid GitHub webhook signature".into()));
            }
        }
        GitProvider::Gitlab => {
            let token = headers
                .get("X-Gitlab-Token")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if !constant_time_eq(token.as_bytes(), secret.as_bytes()) {
                return Err(AppError::Unauthorized("Invalid GitLab webhook token".into()));
            }
        }
        GitProvider::Gitee => {
            let token = headers
                .get("X-Gitee-Token")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if !constant_time_eq(token.as_bytes(), secret.as_bytes()) {
                return Err(AppError::Unauthorized("Invalid webhook token".into()));
            }
        }
    }
    Ok(())
}

/// POST /api/webhooks/git/{provider_id}
///
/// 按平台登记的 `git_providers` 实例路由 Webhook（按 项目 > 代码源 > Nacos 三级密钥验签）。
pub async fn handle_git_provider_webhook(
    State(state): State<AppState>,
    Path(provider_id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<StatusCode> {
    let kind_opt: Option<String> = sqlx::query_scalar("SELECT provider FROM git_providers WHERE id = $1")
        .bind(provider_id)
        .fetch_optional(&state.db)
        .await?;
    let Some(kind) = kind_opt else {
        return Err(AppError::NotFound(format!("git_provider {provider_id} not found")));
    };

    let cfg = state.current_config();
    match kind.trim().to_ascii_lowercase().as_str() {
        "github" => {
            let fallback = if !cfg.github.webhook_secret.is_empty() {
                cfg.github.webhook_secret.as_str()
            } else {
                cfg.gitee.webhook_secret.as_str()
            };
            let event_header = headers
                .get("X-GitHub-Event")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("push");
            if event_header == "ping" {
                let secret = resolve_webhook_secret_tiered(&state, &[], Some(provider_id), fallback).await?;
                verify_provider_headers(GitProvider::Github, &secret, &headers, &body)?;
                return Ok(StatusCode::OK);
            }
            let event = match event_header {
                "pull_request" => {
                    let payload: PullRequestPayload = serde_json::from_slice(&body)
                        .map_err(|e| AppError::Validation(format!("invalid GitHub pull_request payload: {e}")))?;
                    normalize_pr_payload(GitProvider::Github, payload)
                }
                "push" => {
                    let payload: PushPayload = serde_json::from_slice(&body)
                        .map_err(|e| AppError::Validation(format!("invalid GitHub push payload: {e}")))?;
                    normalize_push_payload(GitProvider::Github, payload)
                }
                _ => return Ok(StatusCode::NO_CONTENT),
            };
            let urls = event.as_ref().map(|e| e.repo_urls.as_slice()).unwrap_or(&[]);
            let secret = resolve_webhook_secret_tiered(&state, urls, Some(provider_id), fallback).await?;
            verify_provider_headers(GitProvider::Github, &secret, &headers, &body)?;
            let Some(event) = event else {
                return Ok(StatusCode::NO_CONTENT);
            };
            dispatch_normalized_webhook(&state, &event).await
        }
        "gitlab" => {
            let fallback = if !cfg.gitlab.webhook_secret.is_empty() {
                cfg.gitlab.webhook_secret.as_str()
            } else {
                cfg.gitee.webhook_secret.as_str()
            };
            let event_header = headers
                .get("X-Gitlab-Event")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("Push Hook");
            let event = match event_header {
                "Merge Request Hook" => {
                    let payload: GitlabMergeRequestPayload = serde_json::from_slice(&body)
                        .map_err(|e| AppError::Validation(format!("invalid GitLab MR payload: {e}")))?;
                    normalize_gitlab_mr_payload(payload)
                }
                "Push Hook" | "Tag Push Hook" => {
                    let payload: GitlabPushPayload = serde_json::from_slice(&body)
                        .map_err(|e| AppError::Validation(format!("invalid GitLab push payload: {e}")))?;
                    normalize_gitlab_push_payload(payload)
                }
                _ => return Ok(StatusCode::NO_CONTENT),
            };
            let urls = event.as_ref().map(|e| e.repo_urls.as_slice()).unwrap_or(&[]);
            let secret = resolve_webhook_secret_tiered(&state, urls, Some(provider_id), fallback).await?;
            verify_provider_headers(GitProvider::Gitlab, &secret, &headers, &body)?;
            let Some(event) = event else {
                return Ok(StatusCode::NO_CONTENT);
            };
            dispatch_normalized_webhook(&state, &event).await
        }
        _ => {
            let fallback = cfg.gitee.webhook_secret.as_str();
            let event_header = headers
                .get("X-Gitee-Event")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("Push Hook");
            let event = match event_header {
                "Merge Request Hook" | "Pull Request Hook" => {
                    let payload: PullRequestPayload = serde_json::from_slice(&body)
                        .map_err(|e| AppError::Validation(format!("invalid Gitee PR payload: {e}")))?;
                    normalize_pr_payload(GitProvider::Gitee, payload)
                }
                "Push Hook" | "Tag Push Hook" | _ => {
                    let payload: PushPayload = serde_json::from_slice(&body)
                        .map_err(|e| AppError::Validation(format!("invalid Gitee push payload: {e}")))?;
                    normalize_push_payload(GitProvider::Gitee, payload)
                }
            };
            let urls = event.as_ref().map(|e| e.repo_urls.as_slice()).unwrap_or(&[]);
            let secret = resolve_webhook_secret_tiered(&state, urls, Some(provider_id), fallback).await?;
            verify_provider_headers(GitProvider::Gitee, &secret, &headers, &body)?;
            let Some(event) = event else {
                return Ok(StatusCode::NO_CONTENT);
            };
            dispatch_normalized_webhook(&state, &event).await
        }
    }
}

/// POST /api/webhooks/gitee
///
/// 接收 Gitee Push / Tag / Merge Request 事件，匹配项目并按 Pipeline `triggers` 规则触发构建。
pub async fn gitee_push(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<StatusCode> {
    let event_header = headers
        .get("X-Gitee-Event")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("Push Hook");

    let event = match event_header {
        "Merge Request Hook" | "Pull Request Hook" => {
            let payload: PullRequestPayload = serde_json::from_slice(&body)
                .map_err(|e| AppError::Validation(format!("invalid Gitee PR payload: {e}")))?;
            normalize_pr_payload(GitProvider::Gitee, payload)
        }
        "Push Hook" | "Tag Push Hook" | _ => {
            let payload: PushPayload = serde_json::from_slice(&body)
                .map_err(|e| AppError::Validation(format!("invalid Gitee push payload: {e}")))?;
            normalize_push_payload(GitProvider::Gitee, payload)
        }
    };

    let cfg = state.current_config();
    let urls = event.as_ref().map(|e| e.repo_urls.as_slice()).unwrap_or(&[]);
    let secret = resolve_webhook_secret_tiered(&state, urls, None, &cfg.gitee.webhook_secret).await?;
    verify_provider_headers(GitProvider::Gitee, &secret, &headers, &body)?;

    let Some(event) = event else {
        return Ok(StatusCode::NO_CONTENT);
    };

    dispatch_normalized_webhook(&state, &event).await
}

/// POST /api/webhooks/github
///
/// 接收 GitHub Push / Tag / Pull Request 事件（支持 HMAC-SHA256 `X-Hub-Signature-256` 验签）。
pub async fn github_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<StatusCode> {
    let cfg = state.current_config();
    let fallback = if !cfg.github.webhook_secret.is_empty() {
        cfg.github.webhook_secret.as_str()
    } else {
        cfg.gitee.webhook_secret.as_str()
    };

    let event_header = headers
        .get("X-GitHub-Event")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("push");

    if event_header == "ping" {
        verify_provider_headers(GitProvider::Github, fallback, &headers, &body)?;
        return Ok(StatusCode::OK);
    }

    let event = match event_header {
        "pull_request" => {
            let payload: PullRequestPayload = serde_json::from_slice(&body)
                .map_err(|e| AppError::Validation(format!("invalid GitHub pull_request payload: {e}")))?;
            normalize_pr_payload(GitProvider::Github, payload)
        }
        "push" => {
            let payload: PushPayload = serde_json::from_slice(&body)
                .map_err(|e| AppError::Validation(format!("invalid GitHub push payload: {e}")))?;
            normalize_push_payload(GitProvider::Github, payload)
        }
        _ => return Ok(StatusCode::NO_CONTENT),
    };

    let urls = event.as_ref().map(|e| e.repo_urls.as_slice()).unwrap_or(&[]);
    let secret = resolve_webhook_secret_tiered(&state, urls, None, fallback).await?;
    verify_provider_headers(GitProvider::Github, &secret, &headers, &body)?;

    let Some(event) = event else {
        return Ok(StatusCode::NO_CONTENT);
    };

    dispatch_normalized_webhook(&state, &event).await
}

#[derive(Debug, Default, Deserialize)]
struct GitlabProject {
    #[serde(default)]
    web_url: Option<String>,
    #[serde(default)]
    git_http_url: Option<String>,
    #[serde(default)]
    http_url: Option<String>,
    #[serde(default)]
    git_ssh_url: Option<String>,
    #[serde(default)]
    ssh_url: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitlabPushPayload {
    #[serde(default)]
    project: GitlabProject,
    #[serde(default)]
    r#ref: String,
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    commits: Vec<WebhookCommit>,
}

#[derive(Debug, Deserialize)]
struct GitlabLastCommit {
    #[serde(default)]
    id: String,
}

#[derive(Debug, Deserialize)]
struct GitlabMergeRequestAttrs {
    #[serde(default)]
    action: String,
    #[serde(default)]
    iid: Option<u64>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    source_branch: Option<String>,
    #[serde(default)]
    target_branch: Option<String>,
    #[serde(default)]
    last_commit: Option<GitlabLastCommit>,
}

#[derive(Debug, Deserialize)]
struct GitlabMergeRequestPayload {
    #[serde(default)]
    project: GitlabProject,
    object_attributes: GitlabMergeRequestAttrs,
}

fn collect_gitlab_repo_candidates(proj: &GitlabProject) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in [
        proj.web_url.as_deref(),
        proj.git_http_url.as_deref(),
        proj.http_url.as_deref(),
        proj.url.as_deref(),
        proj.git_ssh_url.as_deref(),
        proj.ssh_url.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let no_git = trimmed.strip_suffix(".git").unwrap_or(trimmed);
        for candidate in [no_git.to_string(), format!("{no_git}.git")] {
            if seen.insert(candidate.clone()) {
                out.push(candidate);
            }
        }
    }
    out
}

fn normalize_gitlab_push_payload(payload: GitlabPushPayload) -> Option<NormalizedGitEvent> {
    if payload
        .after
        .as_deref()
        .is_some_and(|sha| !sha.is_empty() && sha.chars().all(|c| c == '0'))
    {
        return None;
    }

    let (event_kind, branch) = if let Some(tag) = payload.r#ref.strip_prefix("refs/tags/") {
        (GitEventKind::Tag, tag.to_string())
    } else if let Some(b) = payload.r#ref.strip_prefix("refs/heads/") {
        (GitEventKind::Push, b.to_string())
    } else {
        (GitEventKind::Push, payload.r#ref.clone())
    };
    if branch.trim().is_empty() {
        return None;
    }

    let last = payload.commits.last();
    let commit_sha = last
        .map(|c| c.id.clone())
        .filter(|s| !s.is_empty())
        .or(payload.after);
    let commit_msg = last.and_then(|c| c.message.clone());
    let changed_files = collect_changed_files(&payload.commits);

    Some(NormalizedGitEvent {
        provider: GitProvider::Gitlab,
        repo_urls: collect_gitlab_repo_candidates(&payload.project),
        event_kind,
        branch,
        target_branch: None,
        pr_number: None,
        commit_sha,
        commit_msg,
        changed_files,
    })
}

fn normalize_gitlab_mr_payload(payload: GitlabMergeRequestPayload) -> Option<NormalizedGitEvent> {
    let attrs = payload.object_attributes;
    let action = attrs.action.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "open" | "opened" | "update" | "synchronize" | "reopen" | "reopened") {
        return None;
    }
    let head_branch = attrs.source_branch.unwrap_or_default();
    if head_branch.trim().is_empty() {
        return None;
    }
    let target_branch = attrs.target_branch.filter(|s| !s.trim().is_empty());
    let commit_sha = attrs
        .last_commit
        .map(|c| c.id)
        .filter(|s| !s.trim().is_empty());

    Some(NormalizedGitEvent {
        provider: GitProvider::Gitlab,
        repo_urls: collect_gitlab_repo_candidates(&payload.project),
        event_kind: GitEventKind::PullRequest,
        branch: head_branch,
        target_branch,
        pr_number: attrs.iid,
        commit_sha,
        commit_msg: attrs.title,
        changed_files: Vec::new(),
    })
}

/// POST /api/webhooks/gitlab
///
/// 接收 GitLab Push / Tag Push / Merge Request 事件（支持 `X-Gitlab-Token` 验签）。
pub async fn gitlab_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<StatusCode> {
    let cfg = state.current_config();
    let fallback = if !cfg.gitlab.webhook_secret.is_empty() {
        cfg.gitlab.webhook_secret.as_str()
    } else {
        cfg.gitee.webhook_secret.as_str()
    };

    let event_header = headers
        .get("X-Gitlab-Event")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("Push Hook");

    let event = match event_header {
        "Merge Request Hook" => {
            let payload: GitlabMergeRequestPayload = serde_json::from_slice(&body)
                .map_err(|e| AppError::Validation(format!("invalid GitLab MR payload: {e}")))?;
            normalize_gitlab_mr_payload(payload)
        }
        "Push Hook" | "Tag Push Hook" => {
            let payload: GitlabPushPayload = serde_json::from_slice(&body)
                .map_err(|e| AppError::Validation(format!("invalid GitLab push payload: {e}")))?;
            normalize_gitlab_push_payload(payload)
        }
        _ => return Ok(StatusCode::NO_CONTENT),
    };

    let urls = event.as_ref().map(|e| e.repo_urls.as_slice()).unwrap_or(&[]);
    let secret = resolve_webhook_secret_tiered(&state, urls, None, fallback).await?;
    verify_provider_headers(GitProvider::Gitlab, &secret, &headers, &body)?;

    let Some(event) = event else {
        return Ok(StatusCode::NO_CONTENT);
    };

    dispatch_normalized_webhook(&state, &event).await
}

async fn dispatch_normalized_webhook(
    state: &AppState,
    event: &NormalizedGitEvent,
) -> AppResult<StatusCode> {
    if event.repo_urls.is_empty() {
        return Ok(StatusCode::NO_CONTENT);
    }

    let project: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT id, default_branch FROM projects WHERE repo_url = ANY($1) LIMIT 1",
    )
    .bind(&event.repo_urls)
    .fetch_optional(&state.db)
    .await?;

    let Some((project_id, default_branch)) = project else {
        tracing::debug!(urls = ?event.repo_urls, "No project matched for webhook");
        return Ok(StatusCode::NO_CONTENT);
    };

    let pipelines: Vec<(Uuid, serde_json::Value)> = sqlx::query_as(
        "SELECT id, definition FROM pipelines WHERE project_id = $1",
    )
    .bind(project_id)
    .fetch_all(&state.db)
    .await?;

    if pipelines.is_empty() {
        return Ok(StatusCode::NO_CONTENT);
    }

    let mut triggered_count = 0usize;
    let triggered_by = format!("webhook:{}", event.provider.as_str());

    for (pipeline_id, definition) in pipelines {
        let parsed_def = PipelineDef::from_json(&definition).ok();
        let triggers_ref = parsed_def.as_ref().and_then(|d| d.triggers.as_ref());
        if !matches_pipeline_triggers(triggers_ref, &default_branch, event) {
            continue;
        }

        let mut params_map: HashMap<String, String> = parsed_def
            .as_ref()
            .map(crate::handlers::builds::default_build_params)
            .unwrap_or_default();
        params_map.insert("GIT_EVENT".to_string(), event.event_kind.as_str().to_string());
        if let Some(pr_num) = event.pr_number {
            params_map.insert("PR_NUMBER".to_string(), pr_num.to_string());
        }
        if let Some(ref target) = event.target_branch {
            params_map.insert("PR_TARGET_BRANCH".to_string(), target.clone());
        }
        let params_json = serde_json::to_value(&params_map).unwrap_or_else(|_| serde_json::json!({}));

        let build = sqlx::query_as::<_, (Uuid, i32)>(
            r#"INSERT INTO builds (pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, params)
               VALUES (
                   $1,
                   (SELECT COALESCE(MAX(number), 0) + 1 FROM builds WHERE pipeline_id = $1),
                   'pending',
                   $2,
                   $3,
                   $4,
                   $5,
                   $6
               )
               RETURNING id, number"#,
        )
        .bind(pipeline_id)
        .bind(&event.branch)
        .bind(&event.commit_sha)
        .bind(&event.commit_msg)
        .bind(&triggered_by)
        .bind(&params_json)
        .fetch_one(&state.db)
        .await?;

        if let Some(ref def) = parsed_def {
            crate::handlers::builds::insert_initial_build_steps(&state.db, build.0, def).await?;
        }

        log_audit_full(
            state,
            "trigger_build",
            "build",
            Some(&build.0.to_string()),
            &triggered_by,
            "",
            serde_json::json!({
                "provider": event.provider.as_str(),
                "event": event.event_kind.as_str(),
                "branch": event.branch,
                "pr_number": event.pr_number,
            }),
        )
        .await;

        triggered_count += 1;
        tracing::info!(
            pipeline_id = %pipeline_id,
            build_id = %build.0,
            build_number = build.1,
            provider = %event.provider.as_str(),
            event = %event.event_kind.as_str(),
            branch = %event.branch,
            "Webhook triggered build"
        );
    }

    if triggered_count == 0 {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Ok(StatusCode::CREATED)
    }
}

/// 分支/Tag Glob 匹配（`*` 可匹配含 `/` 在内的任意字符序列）
pub fn glob_match_branch(pattern: &str, text: &str) -> bool {
    let regex_str = glob_to_regex_str(pattern.trim(), true);
    regex::Regex::new(&regex_str).is_ok_and(|re| re.is_match(text))
}

/// 文件路径 Glob 匹配（`**` 跨目录，`*` 单层目录内匹配）
pub fn glob_match_path(pattern: &str, text: &str) -> bool {
    let regex_str = glob_to_regex_str(pattern.trim(), false);
    regex::Regex::new(&regex_str).is_ok_and(|re| re.is_match(text))
}

fn glob_to_regex_str(pattern: &str, star_matches_slash: bool) -> String {
    let mut out = String::from("^");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    // 跳过紧随的 `/` 让 `a/**/b` 也能匹配 `a/b`
                    if i + 2 < chars.len() && chars[i + 2] == '/' {
                        out.push_str("(?:.*/)?");
                        i += 3;
                    } else {
                        out.push_str(".*");
                        i += 2;
                    }
                } else if star_matches_slash {
                    out.push_str(".*");
                    i += 1;
                } else {
                    out.push_str("[^/]*");
                    i += 1;
                }
            }
            '?' => {
                out.push(if star_matches_slash { '.' } else { '.' });
                i += 1;
            }
            c => {
                out.push_str(&regex::escape(&c.to_string()));
                i += 1;
            }
        }
    }
    out.push('$');
    out
}

/// 判断标准化 Git 事件是否命中 Pipeline `triggers` 配置
///
/// 未配置 `triggers` 时保持向后兼容：仅触发默认分支上的 Push 事件。
pub fn matches_pipeline_triggers(
    triggers: Option<&TriggerConfig>,
    default_branch: &str,
    event: &NormalizedGitEvent,
) -> bool {
    let Some(cfg) = triggers else {
        return event.event_kind == GitEventKind::Push && event.branch == default_branch;
    };

    match event.event_kind {
        GitEventKind::Push => {
            if cfg
                .branches_ignore
                .iter()
                .any(|p| glob_match_branch(p, &event.branch))
            {
                return false;
            }
            let branch_matched = if !cfg.branches.is_empty() {
                cfg.branches.iter().any(|p| glob_match_branch(p, &event.branch))
            } else if cfg.tags.is_empty() && cfg.pull_request.is_none() {
                event.branch == default_branch
            } else {
                false
            };
            if !branch_matched {
                return false;
            }
            if !cfg.paths.is_empty() {
                return event
                    .changed_files
                    .iter()
                    .any(|file| cfg.paths.iter().any(|p| glob_match_path(p, file)));
            }
            true
        }
        GitEventKind::Tag => {
            !cfg.tags.is_empty()
                && cfg.tags.iter().any(|p| glob_match_branch(p, &event.branch))
        }
        GitEventKind::PullRequest => {
            let Some(ref pr_cfg) = cfg.pull_request else {
                return false;
            };
            if !pr_cfg.enabled {
                return false;
            }
            if pr_cfg.target_branches.is_empty() {
                return true;
            }
            event
                .target_branch
                .as_deref()
                .is_some_and(|tb| pr_cfg.target_branches.iter().any(|p| glob_match_branch(p, tb)))
        }
    }
}

/// 验证 GitHub `X-Hub-Signature-256`（`sha256=<hex>`）
pub fn verify_github_signature(secret: &str, body: &[u8], header_sig: &str) -> bool {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    let Some(hex_sig) = header_sig.trim().strip_prefix("sha256=") else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(body);
    let expected = hex::encode(mac.finalize().into_bytes());
    constant_time_eq(expected.as_bytes(), hex_sig.to_ascii_lowercase().as_bytes())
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

#[cfg(test)]
mod tests {
    use super::*;
    use sunmao_shared::pipeline::PrTriggerConfig;

    #[test]
    fn test_verify_github_signature_hmac_sha256() {
        let secret = "top-secret-webhook";
        let body = br#"{"ref":"refs/heads/main"}"#;

        use hmac::{Hmac, Mac};
        use sha2::Sha256;
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));

        assert!(verify_github_signature(secret, body, &sig));
        assert!(!verify_github_signature(secret, br#"{"ref":"refs/heads/evil"}"#, &sig));
        assert!(!verify_github_signature(secret, body, "bad-header"));
        assert!(!verify_github_signature(secret, body, ""));
    }

    #[test]
    fn test_trigger_matching_default_branches_tags_paths_and_pr() {
        let push_feat = NormalizedGitEvent {
            provider: GitProvider::Github,
            repo_urls: vec!["https://github.com/org/app".into()],
            event_kind: GitEventKind::Push,
            branch: "feature/login".into(),
            target_branch: None,
            pr_number: None,
            commit_sha: Some("abc123".into()),
            commit_msg: Some("feat".into()),
            changed_files: vec!["backend/src/main.rs".into()],
        };
        // 默认无 triggers：只放行默认分支 Push
        assert!(!matches_pipeline_triggers(None, "main", &push_feat));

        let push_main = NormalizedGitEvent {
            branch: "main".into(),
            ..push_feat.clone()
        };
        assert!(matches_pipeline_triggers(None, "main", &push_main));

        // 配置 branches + branches_ignore + paths
        let cfg = TriggerConfig {
            branches: vec!["main".into(), "feature/*".into()],
            branches_ignore: vec!["feature/wip-*".into()],
            tags: vec!["v*".into()],
            pull_request: Some(PrTriggerConfig {
                enabled: true,
                target_branches: vec!["main".into(), "release/*".into()],
            }),
            paths: vec!["backend/**".into()],
            report_commit_status: true,
        };
        assert!(matches_pipeline_triggers(Some(&cfg), "main", &push_feat));

        let push_frontend_only = NormalizedGitEvent {
            changed_files: vec!["frontend/src/App.tsx".into()],
            ..push_feat.clone()
        };
        assert!(!matches_pipeline_triggers(Some(&cfg), "main", &push_frontend_only));

        let push_ignored = NormalizedGitEvent {
            branch: "feature/wip-test".into(),
            ..push_feat.clone()
        };
        assert!(!matches_pipeline_triggers(Some(&cfg), "main", &push_ignored));

        // Tag 匹配
        let tag_ev = NormalizedGitEvent {
            event_kind: GitEventKind::Tag,
            branch: "v1.2.0".into(),
            ..push_feat.clone()
        };
        assert!(matches_pipeline_triggers(Some(&cfg), "main", &tag_ev));

        // PR 匹配目标分支
        let pr_ev = NormalizedGitEvent {
            event_kind: GitEventKind::PullRequest,
            branch: "feature/login".into(),
            target_branch: Some("release/1.0".into()),
            pr_number: Some(42),
            ..push_feat
        };
        assert!(matches_pipeline_triggers(Some(&cfg), "main", &pr_ev));
    }

    #[test]
    fn test_normalize_github_pr_payload() {
        let raw = r#"{
            "action": "opened",
            "number": 12,
            "pull_request": {
                "number": 12,
                "title": "Add CI",
                "head": { "ref": "feat/ci", "sha": "deadbeef" },
                "base": { "ref": "main" }
            },
            "repository": {
                "url": "https://api.github.com/repos/org/app",
                "html_url": "https://github.com/org/app",
                "clone_url": "https://github.com/org/app.git"
            }
        }"#;
        let payload: PullRequestPayload = serde_json::from_str(raw).unwrap();
        let ev = normalize_pr_payload(GitProvider::Github, payload).unwrap();
        assert_eq!(ev.event_kind, GitEventKind::PullRequest);
        assert_eq!(ev.branch, "feat/ci");
        assert_eq!(ev.target_branch.as_deref(), Some("main"));
        assert_eq!(ev.pr_number, Some(12));
        assert_eq!(ev.commit_sha.as_deref(), Some("deadbeef"));
        assert!(ev.repo_urls.contains(&"https://github.com/org/app.git".to_string()));
    }

    #[test]
    fn test_normalize_gitlab_push_and_mr_payloads() {
        let push_raw = r#"{
            "ref": "refs/heads/main",
            "after": "abcdef1234567890",
            "project": {
                "web_url": "https://gitlab.example.com/group/sub/app",
                "git_http_url": "https://gitlab.example.com/group/sub/app.git",
                "git_ssh_url": "git@gitlab.example.com:group/sub/app.git"
            },
            "commits": [
                {
                    "id": "abcdef1234567890",
                    "message": "feat: gitlab support",
                    "added": ["src/lib.rs"],
                    "modified": [],
                    "removed": []
                }
            ]
        }"#;
        let push_payload: GitlabPushPayload = serde_json::from_str(push_raw).unwrap();
        let ev = normalize_gitlab_push_payload(push_payload).unwrap();
        assert_eq!(ev.provider, GitProvider::Gitlab);
        assert_eq!(ev.event_kind, GitEventKind::Push);
        assert_eq!(ev.branch, "main");
        assert_eq!(ev.commit_sha.as_deref(), Some("abcdef1234567890"));
        assert!(ev.repo_urls.contains(&"https://gitlab.example.com/group/sub/app.git".to_string()));
        assert_eq!(ev.changed_files, vec!["src/lib.rs".to_string()]);

        let deleted_raw = r#"{
            "ref": "refs/heads/old",
            "after": "0000000000000000000000000000000000000000",
            "project": { "web_url": "https://gitlab.example.com/group/app" },
            "commits": []
        }"#;
        let deleted_payload: GitlabPushPayload = serde_json::from_str(deleted_raw).unwrap();
        assert!(normalize_gitlab_push_payload(deleted_payload).is_none());

        let mr_raw = r#"{
            "project": {
                "web_url": "https://gitlab.example.com/group/sub/app",
                "git_http_url": "https://gitlab.example.com/group/sub/app.git"
            },
            "object_attributes": {
                "action": "open",
                "iid": 18,
                "title": "Add GitLab MR",
                "source_branch": "feat/gl",
                "target_branch": "main",
                "last_commit": { "id": "11223344" }
            }
        }"#;
        let mr_payload: GitlabMergeRequestPayload = serde_json::from_str(mr_raw).unwrap();
        let mr_ev = normalize_gitlab_mr_payload(mr_payload).unwrap();
        assert_eq!(mr_ev.provider, GitProvider::Gitlab);
        assert_eq!(mr_ev.event_kind, GitEventKind::PullRequest);
        assert_eq!(mr_ev.branch, "feat/gl");
        assert_eq!(mr_ev.target_branch.as_deref(), Some("main"));
        assert_eq!(mr_ev.pr_number, Some(18));
        assert_eq!(mr_ev.commit_sha.as_deref(), Some("11223344"));
    }
}
