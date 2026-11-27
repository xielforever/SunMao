//! API 请求/响应 DTO
//!
//! 将内部模型与外部 API 解耦，控制序列化输出。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

// ─── 通用 ───────────────────────────────────────────────

/// 分页参数
#[derive(Debug, Deserialize)]
pub struct PaginationParams {
    /// 页码（从 1 开始）
    #[serde(default = "default_page")]
    pub page: i64,
    /// 每页数量（默认 20，最大 100）
    #[serde(default = "default_page_size")]
    pub page_size: i64,
}

fn default_page() -> i64 {
    1
}

fn default_page_size() -> i64 {
    20
}

impl PaginationParams {
    /// 获取 SQL OFFSET
    pub fn offset(&self) -> i64 {
        (self.page.max(1) - 1) * self.limit()
    }

    /// 获取 SQL LIMIT（限制最大 100）
    pub fn limit(&self) -> i64 {
        self.page_size.clamp(1, 100)
    }
}

/// 分页列表响应
#[derive(Debug, Serialize)]
pub struct ListResponse<T: Serialize> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
}

// ─── Projects ───────────────────────────────────────────

/// 创建项目请求
#[derive(Debug, Deserialize)]
pub struct CreateProjectRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub repo_url: String,
    #[serde(default = "default_branch")]
    pub default_branch: String,
    pub credential_id: Option<Uuid>,
}

fn default_branch() -> String {
    "master".to_string()
}

/// 更新项目请求
#[derive(Debug, Deserialize)]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub repo_url: Option<String>,
    pub default_branch: Option<String>,
    pub credential_id: Option<Uuid>,
}

/// 项目响应
#[derive(Debug, Serialize)]
pub struct ProjectResponse {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub repo_url: String,
    pub default_branch: String,
    pub credential_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<crate::models::Project> for ProjectResponse {
    fn from(p: crate::models::Project) -> Self {
        Self {
            id: p.id,
            name: p.name,
            description: p.description,
            repo_url: p.repo_url,
            default_branch: p.default_branch,
            credential_id: p.credential_id,
            created_at: p.created_at,
            updated_at: p.updated_at,
        }
    }
}

// ─── Pipelines ──────────────────────────────────────────

/// 创建 Pipeline 请求
#[derive(Debug, Deserialize)]
pub struct CreatePipelineRequest {
    pub name: String,
    /// YAML 格式的 Pipeline 定义
    pub definition_yaml: String,
}

/// 更新 Pipeline 请求
#[derive(Debug, Deserialize)]
pub struct UpdatePipelineRequest {
    pub name: Option<String>,
    pub definition_yaml: Option<String>,
}

/// Pipeline 响应
#[derive(Debug, Serialize)]
pub struct PipelineResponse {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub definition: serde_json::Value,
    pub version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<crate::models::Pipeline> for PipelineResponse {
    fn from(p: crate::models::Pipeline) -> Self {
        Self {
            id: p.id,
            project_id: p.project_id,
            name: p.name,
            definition: p.definition,
            version: p.version,
            created_at: p.created_at,
            updated_at: p.updated_at,
        }
    }
}

// ─── Builds ─────────────────────────────────────────────

/// 触发构建请求
#[derive(Debug, Deserialize)]
pub struct TriggerBuildRequest {
    #[serde(default = "default_branch")]
    pub branch: String,
    /// 构建参数（name -> value）
    #[serde(default)]
    pub params: HashMap<String, String>,
}

/// 审批（approve/reject）请求
#[derive(Debug, Default, Deserialize)]
pub struct ApprovalRequest {
    /// 审批备注（可选）
    #[serde(default)]
    pub comment: Option<String>,
}

/// 构建响应
#[derive(Debug, Serialize)]
pub struct BuildResponse {
    pub id: Uuid,
    pub pipeline_id: Uuid,
    pub number: i32,
    pub status: String,
    pub branch: String,
    pub commit_sha: Option<String>,
    pub commit_msg: Option<String>,
    pub triggered_by: String,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub params: serde_json::Value,
    pub steps: Vec<BuildStepResponse>,
}

/// 构建步骤响应
#[derive(Debug, Serialize)]
pub struct BuildStepResponse {
    pub id: Uuid,
    pub step_name: String,
    pub step_type: String,
    pub step_order: i16,
    pub status: String,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

impl From<crate::models::BuildStep> for BuildStepResponse {
    fn from(s: crate::models::BuildStep) -> Self {
        Self {
            id: s.id,
            step_name: s.step_name,
            step_type: s.step_type,
            step_order: s.step_order,
            status: s.status,
            started_at: s.started_at,
            finished_at: s.finished_at,
        }
    }
}

impl BuildResponse {
    /// 从 Build 和 BuildStep 列表构造响应
    pub fn from_build_and_steps(build: crate::models::Build, steps: Vec<crate::models::BuildStep>) -> Self {
        Self {
            id: build.id,
            pipeline_id: build.pipeline_id,
            number: build.number,
            status: build.status,
            branch: build.branch,
            commit_sha: build.commit_sha,
            commit_msg: build.commit_msg,
            triggered_by: build.triggered_by,
            started_at: build.started_at,
            finished_at: build.finished_at,
            created_at: build.created_at,
            params: build.params,
            steps: steps.into_iter().map(BuildStepResponse::from).collect(),
        }
    }
}

// ─── Query Parameters ────────────────────────────────────

/// 构建列表查询参数（含分页与过滤）
#[derive(Debug, Deserialize)]
pub struct BuildQuery {
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default = "default_page_size")]
    pub page_size: i64,
    /// 按状态过滤（pending/running/success/failed/cancelled/waiting）
    pub status: Option<String>,
    /// 按分支过滤
    pub branch: Option<String>,
}

impl BuildQuery {
    pub fn offset(&self) -> i64 {
        (self.page.max(1) - 1) * self.limit()
    }
    pub fn limit(&self) -> i64 {
        self.page_size.clamp(1, 100)
    }
}

/// 项目列表查询参数（含分页与搜索）
#[derive(Debug, Deserialize)]
pub struct ProjectQuery {
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default = "default_page_size")]
    pub page_size: i64,
    /// 按名称/描述模糊搜索
    pub search: Option<String>,
}

impl ProjectQuery {
    pub fn offset(&self) -> i64 {
        (self.page.max(1) - 1) * self.limit()
    }
    pub fn limit(&self) -> i64 {
        self.page_size.clamp(1, 100)
    }
}

/// 审计日志查询参数（含分页与过滤）
#[derive(Debug, Deserialize)]
pub struct AuditLogQuery {
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default = "default_page_size")]
    pub page_size: i64,
    pub username: Option<String>,
    pub action: Option<String>,
    pub resource: Option<String>,
}

impl AuditLogQuery {
    pub fn offset(&self) -> i64 {
        (self.page.max(1) - 1) * self.limit()
    }
    pub fn limit(&self) -> i64 {
        self.page_size.clamp(1, 100)
    }
}

// ─── Dashboard Stats ────────────────────────────────────

/// Dashboard 统计数据
#[derive(Debug, Serialize)]
pub struct StatsResponse {
    pub projects: i64,
    pub pipelines: i64,
    pub builds_today: i64,
    pub running: i64,
    pub waiting: i64,
    pub success_rate_30d: f64,
    pub recent_builds: Vec<RecentBuildItem>,
}

/// 最近构建项（跨管道聚合）
#[derive(Debug, Serialize)]
pub struct RecentBuildItem {
    pub id: Uuid,
    pub pipeline_id: Uuid,
    pub project_id: Uuid,
    pub number: i32,
    pub status: String,
    pub branch: String,
    pub triggered_by: String,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub pipeline_name: String,
    pub project_name: String,
}

/// 待审批列表项
#[derive(Debug, Serialize)]
pub struct PendingApprovalItem {
    pub id: Uuid,
    pub pipeline_id: Uuid,
    pub project_id: Uuid,
    pub number: i32,
    pub branch: String,
    pub triggered_by: String,
    pub created_at: DateTime<Utc>,
    pub pipeline_name: String,
    pub project_name: String,
    pub step_name: String,
    pub prompt: Option<String>,
    pub approvers: Option<Vec<String>>,
    pub waiting_since: Option<DateTime<Utc>>,
}

// ─── Credentials ────────────────────────────────────────

/// 创建凭证请求
#[derive(Debug, Deserialize)]
pub struct CreateCredentialRequest {
    pub name: String,
    pub cred_type: String,
    pub data: serde_json::Value,
}

/// 凭证响应（不暴露 data 字段）
#[derive(Debug, Serialize)]
pub struct CredentialResponse {
    pub id: Uuid,
    pub name: String,
    pub cred_type: String,
    /// 代码托管账号地址，例如 `https://github.com/xielforever`。不含令牌。
    pub account_url: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// 登记执行环境
#[derive(Debug, Deserialize)]
pub struct CreateExecutionEnvironmentRequest {
    pub name: String,
    pub kind: String,
    pub docker_host: Option<String>,
    #[serde(default)]
    pub is_default: bool,
}

/// 执行环境响应
#[derive(Debug, Serialize)]
pub struct ExecutionEnvironmentResponse {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub docker_host: Option<String>,
    pub is_default: bool,
    pub created_at: DateTime<Utc>,
}

impl From<crate::models::ExecutionEnvironment> for ExecutionEnvironmentResponse {
    fn from(row: crate::models::ExecutionEnvironment) -> Self {
        Self {
            id: row.id,
            name: row.name,
            kind: row.kind,
            docker_host: row.docker_host,
            is_default: row.is_default,
            created_at: row.created_at,
        }
    }
}

impl From<crate::models::Credential> for CredentialResponse {
    fn from(c: crate::models::Credential) -> Self {
        let account_url = ["account_url", "repo_url", "registry"]
            .iter()
            .find_map(|key| {
                c.data
                    .get(*key)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
                    .map(str::to_string)
            });
        Self {
            id: c.id,
            name: c.name,
            cred_type: c.cred_type,
            account_url,
            created_at: c.created_at,
        }
    }
}
