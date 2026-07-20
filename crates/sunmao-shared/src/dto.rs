//! API 请求/响应 DTO
//!
//! 将内部模型与外部 API 解耦，控制序列化输出。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ─── 通用 ───────────────────────────────────────────────

/// 分页列表响应
#[derive(Debug, Serialize)]
pub struct ListResponse<T: Serialize> {
    pub items: Vec<T>,
    pub total: i64,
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
    pub created_at: DateTime<Utc>,
}

impl From<crate::models::Credential> for CredentialResponse {
    fn from(c: crate::models::Credential) -> Self {
        Self {
            id: c.id,
            name: c.name,
            cred_type: c.cred_type,
            created_at: c.created_at,
        }
    }
}
