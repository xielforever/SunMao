//! 数据库行映射模型
//!
//! 与 PostgreSQL 表结构一一对应，使用 sqlx::FromRow 派生。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

/// 项目
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub repo_url: String,
    pub default_branch: String,
    pub credential_id: Option<Uuid>,
    pub git_provider_id: Option<Uuid>,
    pub repo_full_name: Option<String>,
    #[serde(skip_serializing)]
    pub webhook_secret_enc: Option<String>,
    #[serde(default = "default_true")]
    pub inherit_global_permissions: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn default_true() -> bool {
    true
}

/// 平台本地用户
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct User {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub is_admin: bool,
    pub global_permissions: Vec<String>,
    pub is_active: bool,
    pub token_version: i32,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 项目级权限矩阵条目
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct ProjectPermission {
    pub project_id: Uuid,
    pub user_id: Uuid,
    pub permissions: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

/// 流水线
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct Pipeline {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub definition: serde_json::Value,
    pub version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 构建
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct Build {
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
    /// 触发时传入的构建参数
    #[serde(default)]
    pub params: serde_json::Value,
    /// 挂起恢复状态（env 快照），suspend-to-DB 用
    #[serde(default)]
    pub resume_state: Option<serde_json::Value>,
    /// 暂停位置（步骤索引）
    #[serde(default)]
    pub paused_step_order: Option<i16>,
}

/// 构建步骤
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct BuildStep {
    pub id: Uuid,
    pub build_id: Uuid,
    pub step_name: String,
    pub step_type: String,
    pub step_order: i16,
    pub status: String,
    pub log_output: String,
    pub metadata: serde_json::Value,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// 凭证
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct Credential {
    pub id: Uuid,
    pub name: String,
    pub cred_type: String,
    #[serde(default)]
    pub description: String,
    pub data: serde_json::Value,
    #[serde(default)]
    pub secret_keys: Vec<String>,
    #[serde(default)]
    pub metadata: serde_json::Value,
    #[serde(default = "default_credential_scope")]
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    #[serde(default = "Utc::now")]
    pub updated_at: DateTime<Utc>,
}

fn default_credential_scope() -> String {
    "global".to_string()
}

/// 流水线定时调度
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct PipelineSchedule {
    pub id: Uuid,
    pub pipeline_id: Uuid,
    pub name: String,
    pub cron_expr: String,
    pub timezone: String,
    pub branch: String,
    pub params: serde_json::Value,
    pub enabled: bool,
    pub next_run_at: Option<DateTime<Utc>>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_build_id: Option<Uuid>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 个人访问令牌（PAT）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct ApiToken {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub token_prefix: String,
    pub token_hash: String,
    pub scopes: Vec<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// 构建状态枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildStatus {
    Pending,
    Running,
    Waiting,
    Success,
    Failed,
    Cancelled,
}

impl BuildStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Success | Self::Failed | Self::Cancelled)
    }
}

impl std::fmt::Display for BuildStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 平台级键值设置（P0: toolchain_baseline）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct PlatformSetting {
    pub setting_key: String,
    pub value: serde_json::Value,
    pub updated_by: String,
    pub updated_at: DateTime<Utc>,
}

/// 制品与镜像仓库资产（P1: OCI / HTTP Helm Repo）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct ArtifactRegistry {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub endpoint: String,
    pub default_namespace: String,
    pub credential_id: Option<Uuid>,
    pub tls_verify: bool,
    pub ca_cert: Option<String>,
    pub is_mirror_proxy: bool,
    pub mirror_for: Vec<String>,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub description: String,
    pub last_tested_at: Option<DateTime<Utc>>,
    pub last_test_ok: Option<bool>,
    pub last_test_message: Option<String>,
    pub last_test_details: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 代码托管源实例（P1: GitLab / GitHub / Gitee / Generic）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct GitProvider {
    pub id: Uuid,
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub api_base_url: String,
    pub credential_id: Option<Uuid>,
    #[serde(skip_serializing)]
    pub webhook_secret_enc: Option<String>,
    pub tls_verify: bool,
    pub ca_cert: Option<String>,
    pub description: String,
    pub last_tested_at: Option<DateTime<Utc>>,
    pub last_test_ok: Option<bool>,
    pub last_test_message: Option<String>,
    pub last_test_details: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// SSH 主机资产（P2: ssh_deploy 与 docker_host SSH 复用）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct SshHost {
    pub id: Uuid,
    pub name: String,
    pub address: String,
    pub port: i32,
    pub username: String,
    pub credential_id: Uuid,
    pub env_tag: String,
    pub labels: serde_json::Value,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub description: String,
    pub os_info: Option<String>,
    pub docker_detected: bool,
    pub detected_runtime: Option<String>,
    pub last_tested_at: Option<DateTime<Utc>>,
    pub last_test_ok: Option<bool>,
    pub last_test_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// SSH 主机组（P2）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct SshHostGroup {
    pub id: Uuid,
    pub name: String,
    pub env_tag: String,
    pub description: String,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// SSH 主机组有序成员（P2）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct SshHostGroupMember {
    pub group_id: Uuid,
    pub host_id: Uuid,
    pub sort_order: i32,
}

/// 平台托管 Helm Chart 版本历史（P2）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct HelmChartVersion {
    pub id: Uuid,
    pub chart_id: Uuid,
    pub version: String,
    pub files: serde_json::Value,
    pub changelog: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

/// 容器集群与算力节点（P2: 由 execution_environments 原地演进升级）
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct ContainerCluster {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub description: String,
    pub docker_host: Option<String>,
    pub auth_mode: String,
    pub credential_id: Option<Uuid>,
    pub ssh_host_id: Option<Uuid>,
    pub default_registry_id: Option<Uuid>,
    pub roles: Vec<String>,
    pub env_tag: String,
    pub labels: serde_json::Value,
    pub allowed_namespaces: Vec<String>,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub workspace_mode: String,
    pub workspace_config: serde_json::Value,
    #[serde(default)]
    pub image_profile: serde_json::Value,
    pub k8s_namespace: Option<String>,
    pub enabled: bool,
    pub is_default: bool,
    pub last_tested_at: Option<DateTime<Utc>>,
    pub last_test_ok: Option<bool>,
    pub last_test_message: Option<String>,
    pub runtime_adapter: String,
    pub detected_runtime: Option<String>,
    pub last_test_details: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl std::str::FromStr for BuildStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(Self::Pending),
            "running" => Ok(Self::Running),
            "waiting" => Ok(Self::Waiting),
            "success" => Ok(Self::Success),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(format!("unknown build status: {}", s)),
        }
    }
}
