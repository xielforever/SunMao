//! API 请求/响应 DTO
//!
//! 将内部模型与外部 API 解耦，控制序列化输出。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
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
    #[serde(default)]
    pub git_provider_id: Option<Uuid>,
    #[serde(default)]
    pub repo_full_name: Option<String>,
    #[serde(default)]
    pub webhook_secret: Option<String>,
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
    #[serde(default)]
    pub clear_credential: bool,
    pub git_provider_id: Option<Uuid>,
    #[serde(default)]
    pub clear_git_provider: bool,
    pub repo_full_name: Option<String>,
    pub webhook_secret: Option<String>,
    #[serde(default)]
    pub clear_webhook_secret: bool,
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
    pub git_provider_id: Option<Uuid>,
    pub git_provider_name: Option<String>,
    pub repo_full_name: Option<String>,
    pub has_webhook_secret: bool,
    pub inherit_global_permissions: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<crate::models::Project> for ProjectResponse {
    fn from(p: crate::models::Project) -> Self {
        let has_webhook_secret = p
            .webhook_secret_enc
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        Self {
            id: p.id,
            name: p.name,
            description: p.description,
            repo_url: p.repo_url,
            default_branch: p.default_branch,
            credential_id: p.credential_id,
            git_provider_id: p.git_provider_id,
            git_provider_name: None,
            repo_full_name: p.repo_full_name,
            has_webhook_secret,
            inherit_global_permissions: p.inherit_global_permissions,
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

/// 管道列表中携带的最近一次构建摘要
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct LastBuildSummary {
    #[serde(skip)]
    pub pipeline_id: Uuid,
    pub id: Uuid,
    pub number: i32,
    pub status: String,
    pub branch: String,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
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
    /// 列表接口返回最近构建（Some(None) 序列化为 null）；详情/创建/更新为 None 不序列化
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_build: Option<Option<LastBuildSummary>>,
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
            last_build: None,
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
    pub metadata: serde_json::Value,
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
            metadata: s.metadata,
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
    pub timeout_secs: Option<u64>,
    pub approval_deadline: Option<DateTime<Utc>>,
}

// ─── Schedules ──────────────────────────────────────────

/// 创建定时调度请求
#[derive(Debug, Deserialize)]
pub struct CreateScheduleRequest {
    pub name: String,
    pub cron_expr: String,
    #[serde(default = "default_schedule_timezone")]
    pub timezone: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub params: HashMap<String, String>,
    #[serde(default = "default_env_enabled")]
    pub enabled: bool,
}

fn default_schedule_timezone() -> String {
    "UTC".to_string()
}

/// 更新定时调度请求
#[derive(Debug, Deserialize)]
pub struct UpdateScheduleRequest {
    pub name: Option<String>,
    pub cron_expr: Option<String>,
    pub timezone: Option<String>,
    pub branch: Option<String>,
    pub params: Option<HashMap<String, String>>,
    pub enabled: Option<bool>,
}

/// 定时调度响应
#[derive(Debug, Serialize)]
pub struct ScheduleResponse {
    pub id: Uuid,
    pub pipeline_id: Uuid,
    pub pipeline_name: Option<String>,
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

impl From<crate::models::PipelineSchedule> for ScheduleResponse {
    fn from(s: crate::models::PipelineSchedule) -> Self {
        Self {
            id: s.id,
            pipeline_id: s.pipeline_id,
            pipeline_name: None,
            name: s.name,
            cron_expr: s.cron_expr,
            timezone: s.timezone,
            branch: s.branch,
            params: s.params,
            enabled: s.enabled,
            next_run_at: s.next_run_at,
            last_run_at: s.last_run_at,
            last_build_id: s.last_build_id,
            created_by: s.created_by,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

// ─── Credential Types (元模型模板) ─────────────────────────

#[derive(Debug, Deserialize)]
pub struct CredentialTypeQuery {
    pub category: Option<String>,
    pub capability: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateCredentialTypeRequest {
    pub type_key: String,
    pub label: String,
    #[serde(default = "default_custom_category")]
    pub category: String,
    #[serde(default = "default_custom_tone")]
    pub tone: String,
    #[serde(default)]
    pub description: String,
    pub fields: Vec<crate::credential_types::CredentialFieldDef>,
    #[serde(default)]
    pub injection_defaults: Option<serde_json::Value>,
}

fn default_custom_category() -> String {
    "custom".to_string()
}

fn default_custom_tone() -> String {
    "slate".to_string()
}

#[derive(Debug, Deserialize)]
pub struct UpdateCredentialTypeRequest {
    pub label: Option<String>,
    pub tone: Option<String>,
    pub description: Option<String>,
    pub fields: Option<Vec<crate::credential_types::CredentialFieldDef>>,
    pub injection_defaults: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CredentialTypeResponse {
    pub type_key: String,
    pub label: String,
    pub category: String,
    pub tone: String,
    pub description: String,
    pub capabilities: Vec<String>,
    pub schema_version: i16,
    pub fields: Vec<crate::credential_types::CredentialFieldDef>,
    pub injection_defaults: serde_json::Value,
    pub test_driver: Option<String>,
    pub is_builtin: bool,
    pub credential_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl CredentialTypeResponse {
    pub fn from_model(t: crate::credential_types::CredentialType, credential_count: i64) -> Self {
        let fields = t.parsed_fields().unwrap_or_default();
        Self {
            type_key: t.type_key,
            label: t.label,
            category: t.category,
            tone: t.tone,
            description: t.description,
            capabilities: t.capabilities,
            schema_version: t.schema_version,
            fields,
            injection_defaults: t.injection_defaults,
            test_driver: t.test_driver,
            is_builtin: t.is_builtin,
            credential_count,
            created_at: t.created_at,
            updated_at: t.updated_at,
        }
    }
}

// ─── Credentials ────────────────────────────────────────

/// 创建凭证请求
#[derive(Debug, Deserialize)]
pub struct CreateCredentialRequest {
    pub name: String,
    pub cred_type: String,
    #[serde(default)]
    pub description: Option<String>,
    pub data: serde_json::Value,
    /// 可选显式敏感字段清单（主要用于 secret_kv 动态字段）
    #[serde(default)]
    pub secret_keys: Option<Vec<String>>,
    /// 作用域：`global`（默认）或 `project`
    #[serde(default)]
    pub scope: Option<String>,
    /// 当 scope = "project" 时必填
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

/// 更新 / 轮换凭证请求
#[derive(Debug, Deserialize)]
pub struct UpdateCredentialRequest {
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
    #[serde(default)]
    pub secret_keys: Option<Vec<String>>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub clear_expires_at: bool,
}

/// 调整凭证作用域请求（仅全局凭证管理员）
#[derive(Debug, Deserialize)]
pub struct UpdateCredentialScopeRequest {
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

/// 凭证列表查询参数
#[derive(Debug, Deserialize)]
pub struct CredentialQuery {
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default = "default_page_size")]
    pub page_size: i64,
    pub scope: Option<String>,
    pub project_id: Option<Uuid>,
    pub category: Option<String>,
    pub capability: Option<String>,
    pub cred_type: Option<String>,
    pub q: Option<String>,
}

impl CredentialQuery {
    pub fn offset(&self) -> i64 {
        (self.page.max(1) - 1) * self.limit()
    }

    pub fn limit(&self) -> i64 {
        self.page_size.clamp(1, 100)
    }
}

/// 凭证响应（默认安全关闭：只回传白名单内的非敏感字段与键名列表）
#[derive(Debug, Serialize)]
pub struct CredentialResponse {
    pub id: Uuid,
    pub name: String,
    pub cred_type: String,
    pub type_label: String,
    pub category: String,
    pub tone: String,
    pub capabilities: Vec<String>,
    pub description: String,
    /// 代码托管账号地址，例如 `https://github.com/xielforever`。不含令牌。
    pub account_url: Option<String>,
    /// SSH 密钥凭证对应的公钥文本（非敏感，仅 ssh_key 凭证生成时填充）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    pub field_keys: Vec<String>,
    pub secret_keys: Vec<String>,
    pub plain_fields: serde_json::Map<String, serde_json::Value>,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub expiring_soon: bool,
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 凭证引用条目
#[derive(Debug, Serialize)]
pub struct CredentialRefItem {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct CredentialPipelineRefItem {
    pub id: Uuid,
    pub name: String,
    pub project_id: Uuid,
    pub project_name: String,
}

/// 凭证影响面引用查询响应
#[derive(Debug, Serialize)]
pub struct CredentialReferencesResponse {
    pub credential_id: Uuid,
    pub credential_name: String,
    pub projects: Vec<CredentialRefItem>,
    pub container_clusters: Vec<CredentialRefItem>,
    pub artifact_registries: Vec<CredentialRefItem>,
    pub git_providers: Vec<CredentialRefItem>,
    pub ssh_hosts: Vec<CredentialRefItem>,
    pub pipelines: Vec<CredentialPipelineRefItem>,
}

/// 通用基础设施资产引用项
#[derive(Debug, Clone, Serialize)]
pub struct AssetReferenceItem {
    pub kind: String,
    pub id: Uuid,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 通用基础设施资产引用汇总响应
#[derive(Debug, Clone, Serialize)]
pub struct AssetReferencesResponse {
    pub resource_type: String,
    pub resource_id: Uuid,
    pub resource_name: String,
    pub references: Vec<AssetReferenceItem>,
}

/// 统一测试已保存凭证请求
#[derive(Debug, Default, Deserialize)]
pub struct TestCredentialRequest {
    #[serde(default)]
    pub repo_url: Option<String>,
}

/// 未保存表单草稿连通性测试请求
#[derive(Debug, Deserialize)]
pub struct TestDraftCredentialRequest {
    pub cred_type: String,
    pub data: serde_json::Value,
    #[serde(default)]
    pub repo_url: Option<String>,
}

/// 统一凭证连通性测试响应（涵盖 git_host 与 registry 驱动结果）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestCredentialResponse {
    pub ok: bool,
    pub message: String,
    pub driver: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
}

/// 一键生成 SSH 密钥凭证请求
#[derive(Debug, Deserialize)]
pub struct GenerateSshKeyRequest {
    pub name: String,
    /// 作用域：`global`（默认）或 `project`
    #[serde(default)]
    pub scope: Option<String>,
    /// 当 scope = "project" 时必填
    #[serde(default)]
    pub project_id: Option<Uuid>,
    /// 可选公钥备注（默认 `sunmao-<name>`）
    #[serde(default)]
    pub comment: Option<String>,
}

/// 一键生成 SSH 密钥凭证响应（仅返回公钥与写入命令，不回传私钥）
#[derive(Debug, Serialize)]
pub struct GenerateSshKeyResponse {
    pub credential: CredentialResponse,
    pub public_key: String,
    pub install_command: String,
}

/// 镜像仓库凭证连通性测试响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestRegistryResponse {
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
}

/// 容器集群关联制品仓库输入项
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ClusterRegistryBindingInput {
    pub registry_id: Uuid,
    #[serde(default)]
    pub repo_prefix: String,
    #[serde(default = "default_registry_priority")]
    pub priority: i32,
}

fn default_registry_priority() -> i32 {
    100
}

/// 容器集群关联制品仓库响应项（脱敏摘要）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterRegistryBindingResponse {
    pub registry_id: Uuid,
    pub registry_name: String,
    pub registry_kind: String,
    pub endpoint: String,
    pub has_credential: bool,
    pub credential_name: Option<String>,
    pub repo_prefix: String,
    pub priority: i32,
}

fn default_cluster_roles() -> Vec<String> {
    vec!["build_runner".to_string(), "deploy_target".to_string()]
}

fn default_env_tag() -> String {
    "dev".to_string()
}

fn default_scope() -> String {
    "global".to_string()
}

fn default_workspace_mode() -> String {
    "local_hostpath".to_string()
}

/// 登记容器集群 / 算力节点
#[derive(Debug, Deserialize)]
pub struct CreateContainerClusterRequest {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub description: String,
    pub docker_host: Option<String>,
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    #[serde(default = "default_runtime_adapter")]
    pub runtime_adapter: String,
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub ssh_host_id: Option<Uuid>,
    #[serde(default)]
    pub default_registry_id: Option<Uuid>,
    #[serde(default)]
    pub registries: Vec<ClusterRegistryBindingInput>,
    #[serde(default = "default_cluster_roles")]
    pub roles: Vec<String>,
    #[serde(default = "default_env_tag")]
    pub env_tag: String,
    #[serde(default)]
    pub labels: serde_json::Value,
    #[serde(default)]
    pub allowed_namespaces: Vec<String>,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default = "default_workspace_mode")]
    pub workspace_mode: String,
    #[serde(default)]
    pub workspace_config: Option<serde_json::Value>,
    #[serde(default)]
    pub image_profile: Option<serde_json::Value>,
    pub k8s_namespace: Option<String>,
    #[serde(default = "default_env_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub is_default: bool,
}

fn default_auth_mode() -> String {
    "none".to_string()
}

fn default_runtime_adapter() -> String {
    "auto".to_string()
}

fn default_env_enabled() -> bool {
    true
}

/// 更新容器集群 / 算力节点
#[derive(Debug, Deserialize)]
pub struct UpdateContainerClusterRequest {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub description: Option<String>,
    pub docker_host: Option<String>,
    pub auth_mode: Option<String>,
    pub runtime_adapter: Option<String>,
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub clear_credential: bool,
    pub ssh_host_id: Option<Uuid>,
    #[serde(default)]
    pub clear_ssh_host: bool,
    pub default_registry_id: Option<Uuid>,
    #[serde(default)]
    pub clear_default_registry: bool,
    pub registries: Option<Vec<ClusterRegistryBindingInput>>,
    pub roles: Option<Vec<String>>,
    pub env_tag: Option<String>,
    pub labels: Option<serde_json::Value>,
    pub allowed_namespaces: Option<Vec<String>>,
    pub scope: Option<String>,
    pub project_id: Option<Uuid>,
    pub workspace_mode: Option<String>,
    pub workspace_config: Option<serde_json::Value>,
    pub image_profile: Option<serde_json::Value>,
    pub k8s_namespace: Option<String>,
    pub enabled: Option<bool>,
    pub is_default: Option<bool>,
}

/// 容器集群镜像治理配置 (`image_profile` JSONB 结构)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageProfile {
    #[serde(default = "default_image_auth_policy")]
    pub image_auth_policy: String,
    #[serde(default = "default_image_pull_policy")]
    pub pull_policy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_clone_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kaniko_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helm_image: Option<String>,
    #[serde(default)]
    pub helm_images: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_build_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_runtime_image: Option<String>,
    #[serde(default)]
    pub image_aliases: HashMap<String, String>,
    #[serde(default)]
    pub registry_mirrors: HashMap<String, String>,
    #[serde(default)]
    pub required_images: Vec<String>,
}

fn default_image_auth_policy() -> String {
    "auto_by_domain".to_string()
}

fn default_image_pull_policy() -> String {
    "if_not_present".to_string()
}

impl Default for ImageProfile {
    fn default() -> Self {
        Self {
            image_auth_policy: default_image_auth_policy(),
            pull_policy: default_image_pull_policy(),
            git_clone_image: None,
            kaniko_image: None,
            helm_image: None,
            helm_images: HashMap::new(),
            default_build_image: None,
            default_runtime_image: None,
            image_aliases: HashMap::new(),
            registry_mirrors: HashMap::new(),
            required_images: Vec::new(),
        }
    }
}

/// 镜像预检单项结果（独立于宿主机 `checks`，支持 READY/PULLABLE/ACTION_REQUIRED/SKIPPED）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvImageCheck {
    pub image: String,
    pub resolved_image: String,
    /// `READY` | `PULLABLE` | `ACTION_REQUIRED` | `SKIPPED`
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_name: Option<String>,
    pub detail: String,
    #[serde(default)]
    pub fix_commands: Vec<EnvFixCommand>,
}

/// 预拉取缺失镜像请求
#[derive(Debug, Default, Deserialize)]
pub struct PrepullImagesRequest {
    #[serde(default)]
    pub images: Vec<String>,
}

/// 预拉取缺失镜像单项结果
#[derive(Debug, Clone, Serialize)]
pub struct PrepullImageItemResult {
    pub image: String,
    pub resolved_image: String,
    pub ok: bool,
    pub message: String,
}

/// 预拉取缺失镜像响应
#[derive(Debug, Serialize)]
pub struct PrepullImagesResponse {
    pub ok: bool,
    pub message: String,
    pub results: Vec<PrepullImageItemResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<EnvDiagnostics>,
}

/// 测试容器集群连通性请求（支持保存前草稿测试）
#[derive(Debug, Deserialize)]
pub struct TestContainerClusterRequest {
    pub kind: String,
    pub docker_host: Option<String>,
    #[serde(default = "default_auth_mode")]
    pub auth_mode: String,
    #[serde(default = "default_runtime_adapter")]
    pub runtime_adapter: String,
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub ssh_host_id: Option<Uuid>,
    #[serde(default)]
    pub default_registry_id: Option<Uuid>,
    #[serde(default)]
    pub registries: Vec<ClusterRegistryBindingInput>,
    #[serde(default)]
    pub allowed_namespaces: Vec<String>,
    #[serde(default = "default_workspace_mode")]
    pub workspace_mode: String,
    #[serde(default)]
    pub workspace_config: Option<serde_json::Value>,
    #[serde(default)]
    pub image_profile: Option<serde_json::Value>,
    pub k8s_namespace: Option<String>,
}

/// 执行环境单项检查结果
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvDiagnosticCheck {
    pub key: String,
    pub label: String,
    /// `ok` | `warn` | `fail` | `skip`
    pub status: String,
    pub detail: String,
}

/// 一键修复命令建议
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvFixCommand {
    pub title: String,
    pub command: String,
}

/// 结构化执行环境诊断明细
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvDiagnostics {
    pub remote_user: Option<String>,
    #[serde(default)]
    pub remote_groups: Vec<String>,
    #[serde(default)]
    pub target_platform: Option<String>,
    pub detected_runtime: Option<String>,
    pub recommended_adapter: Option<String>,
    pub effective_adapter: Option<String>,
    #[serde(default)]
    pub checks: Vec<EnvDiagnosticCheck>,
    #[serde(default)]
    pub image_checks: Vec<EnvImageCheck>,
    #[serde(default)]
    pub fix_commands: Vec<EnvFixCommand>,
}

/// 测试容器集群连通性响应
#[derive(Debug, Serialize)]
pub struct TestContainerClusterResponse {
    pub ok: bool,
    pub message: String,
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<EnvDiagnostics>,
}

/// SunMao 当前宿主执行能力探测结果
#[derive(Debug, Serialize)]
pub struct ClusterCapabilitiesResponse {
    pub kubernetes: bool,
    pub local_docker: bool,
    pub has_in_cluster_record: bool,
    pub effective_default: String,
    pub default_tier_description: String,
}

/// 容器集群响应
#[derive(Debug, Serialize)]
pub struct ContainerClusterResponse {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub description: String,
    pub docker_host: Option<String>,
    pub auth_mode: String,
    pub runtime_adapter: String,
    pub detected_runtime: Option<String>,
    pub credential_id: Option<Uuid>,
    pub credential_name: Option<String>,
    pub ssh_host_id: Option<Uuid>,
    pub ssh_host_name: Option<String>,
    pub default_registry_id: Option<Uuid>,
    pub default_registry_name: Option<String>,
    #[serde(default)]
    pub registries: Vec<ClusterRegistryBindingResponse>,
    #[serde(default)]
    pub roles: Vec<String>,
    pub env_tag: String,
    #[serde(default)]
    pub labels: serde_json::Value,
    #[serde(default)]
    pub allowed_namespaces: Vec<String>,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
    pub workspace_mode: String,
    #[serde(default)]
    pub workspace_config: serde_json::Value,
    #[serde(default)]
    pub image_profile: serde_json::Value,
    pub k8s_namespace: Option<String>,
    pub enabled: bool,
    pub is_default: bool,
    pub last_tested_at: Option<DateTime<Utc>>,
    pub last_test_ok: Option<bool>,
    pub last_test_message: Option<String>,
    pub last_test_details: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

// ─── P0 Toolchain Baseline ─────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ToolchainFieldSource {
    pub build_namespace: String,
    pub image_pull_secret: String,
    pub git_image: String,
    pub kaniko_image: String,
    pub helm_image: String,
    pub default_shell_image: String,
    pub strict_image_runtime: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolchainHelmVersionOption {
    pub version: String,
    pub image: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolchainResponse {
    pub effective: crate::config::ToolchainBaseline,
    pub baseline: crate::config::ToolchainBaseline,
    pub nacos_defaults: crate::config::ToolchainBaseline,
    pub sources: ToolchainFieldSource,
    pub helm_version_options: Vec<ToolchainHelmVersionOption>,
    pub updated_by: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateToolchainRequest {
    #[serde(default)]
    pub build_namespace: Option<String>,
    #[serde(default)]
    pub image_pull_secret: Option<String>,
    #[serde(default)]
    pub git_image: Option<String>,
    #[serde(default)]
    pub kaniko_image: Option<String>,
    #[serde(default)]
    pub helm_image: Option<String>,
    #[serde(default)]
    pub helm_images: HashMap<String, String>,
    #[serde(default)]
    pub default_shell_image: Option<String>,
    #[serde(default)]
    pub strict_image_runtime: Option<bool>,
    #[serde(default)]
    pub global_registry_mirrors: HashMap<String, String>,
    #[serde(default)]
    pub global_image_aliases: HashMap<String, String>,
}

// ─── P1 Artifact Registries ────────────────────────────

#[derive(Debug, Deserialize)]
pub struct ArtifactRegistryQuery {
    pub kind: Option<String>,
    pub scope: Option<String>,
    pub project_id: Option<Uuid>,
    pub q: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct InlineRegistryCredentialInput {
    pub name: Option<String>,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateArtifactRegistryRequest {
    pub name: String,
    pub kind: String,
    pub endpoint: String,
    #[serde(default)]
    pub default_namespace: String,
    #[serde(default)]
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub inline_credential: Option<InlineRegistryCredentialInput>,
    #[serde(default = "default_env_enabled")]
    pub tls_verify: bool,
    #[serde(default)]
    pub ca_cert: Option<String>,
    #[serde(default)]
    pub is_mirror_proxy: bool,
    #[serde(default)]
    pub mirror_for: Vec<String>,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateArtifactRegistryRequest {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub endpoint: Option<String>,
    pub default_namespace: Option<String>,
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub clear_credential: bool,
    #[serde(default)]
    pub inline_credential: Option<InlineRegistryCredentialInput>,
    pub tls_verify: Option<bool>,
    pub ca_cert: Option<String>,
    #[serde(default)]
    pub clear_ca_cert: bool,
    pub is_mirror_proxy: Option<bool>,
    pub mirror_for: Option<Vec<String>>,
    pub scope: Option<String>,
    pub project_id: Option<Uuid>,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TestArtifactRegistryRequest {
    pub kind: String,
    pub endpoint: String,
    #[serde(default)]
    pub default_namespace: String,
    #[serde(default)]
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub inline_credential: Option<InlineRegistryCredentialInput>,
    #[serde(default = "default_env_enabled")]
    pub tls_verify: bool,
    #[serde(default)]
    pub ca_cert: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArtifactRegistryResponse {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub endpoint: String,
    pub default_namespace: String,
    pub credential_id: Option<Uuid>,
    pub credential_name: Option<String>,
    pub tls_verify: bool,
    pub has_ca_cert: bool,
    pub ca_cert: Option<String>,
    pub is_mirror_proxy: bool,
    pub mirror_for: Vec<String>,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
    pub description: String,
    pub last_tested_at: Option<DateTime<Utc>>,
    pub last_test_ok: Option<bool>,
    pub last_test_message: Option<String>,
    pub last_test_details: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestArtifactRegistryResponse {
    pub ok: bool,
    pub message: String,
    pub kind: String,
    pub endpoint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart_count: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HelmRepoChartSummary {
    pub name: String,
    pub versions: Vec<String>,
    pub latest_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

// ─── P1 Git Providers ──────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct CreateGitProviderRequest {
    pub name: String,
    pub provider: String,
    pub base_url: String,
    #[serde(default)]
    pub api_base_url: String,
    #[serde(default)]
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub webhook_secret: Option<String>,
    #[serde(default = "default_env_enabled")]
    pub tls_verify: bool,
    #[serde(default)]
    pub ca_cert: Option<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateGitProviderRequest {
    pub name: Option<String>,
    pub provider: Option<String>,
    pub base_url: Option<String>,
    pub api_base_url: Option<String>,
    pub credential_id: Option<Uuid>,
    #[serde(default)]
    pub clear_credential: bool,
    pub webhook_secret: Option<String>,
    #[serde(default)]
    pub clear_webhook_secret: bool,
    pub tls_verify: Option<bool>,
    pub ca_cert: Option<String>,
    #[serde(default)]
    pub clear_ca_cert: bool,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TestGitProviderRequest {
    pub provider: String,
    pub base_url: String,
    #[serde(default)]
    pub api_base_url: String,
    #[serde(default)]
    pub credential_id: Option<Uuid>,
    #[serde(default = "default_env_enabled")]
    pub tls_verify: bool,
    #[serde(default)]
    pub ca_cert: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitProviderResponse {
    pub id: Uuid,
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub api_base_url: String,
    pub credential_id: Option<Uuid>,
    pub credential_name: Option<String>,
    pub has_webhook_secret: bool,
    pub webhook_url: String,
    pub tls_verify: bool,
    pub has_ca_cert: bool,
    pub ca_cert: Option<String>,
    pub description: String,
    pub last_tested_at: Option<DateTime<Utc>>,
    pub last_test_ok: Option<bool>,
    pub last_test_message: Option<String>,
    pub last_test_details: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestGitProviderResponse {
    pub ok: bool,
    pub message: String,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GitRepoSummary {
    pub full_name: String,
    pub clone_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_url: Option<String>,
    pub default_branch: String,
    pub private: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

// ─── P2 SSH Hosts & Host Groups ────────────────────────

#[derive(Debug, Deserialize)]
pub struct SshHostQuery {
    pub env_tag: Option<String>,
    pub scope: Option<String>,
    pub project_id: Option<Uuid>,
    pub q: Option<String>,
}

fn default_ssh_port() -> i32 {
    22
}

fn default_ssh_username() -> String {
    "root".to_string()
}

#[derive(Debug, Deserialize)]
pub struct CreateSshHostRequest {
    pub name: String,
    pub address: String,
    #[serde(default = "default_ssh_port")]
    pub port: i32,
    #[serde(default = "default_ssh_username")]
    pub username: String,
    pub credential_id: Uuid,
    #[serde(default = "default_env_tag")]
    pub env_tag: String,
    #[serde(default)]
    pub labels: serde_json::Value,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSshHostRequest {
    pub name: Option<String>,
    pub address: Option<String>,
    pub port: Option<i32>,
    pub username: Option<String>,
    pub credential_id: Option<Uuid>,
    pub env_tag: Option<String>,
    pub labels: Option<serde_json::Value>,
    pub scope: Option<String>,
    pub project_id: Option<Uuid>,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TestSshHostRequest {
    pub address: String,
    #[serde(default = "default_ssh_port")]
    pub port: i32,
    #[serde(default = "default_ssh_username")]
    pub username: String,
    pub credential_id: Uuid,
}

#[derive(Debug, Clone, Serialize)]
pub struct SshHostResponse {
    pub id: Uuid,
    pub name: String,
    pub address: String,
    pub port: i32,
    pub username: String,
    pub credential_id: Uuid,
    pub credential_name: Option<String>,
    pub env_tag: String,
    pub labels: serde_json::Value,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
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

#[derive(Debug, Clone, Serialize)]
pub struct TestSshHostResponse {
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_info: Option<String>,
    pub docker_detected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_runtime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct PromoteDockerClusterRequest {
    #[serde(default)]
    pub cluster_name: Option<String>,
    #[serde(default)]
    pub roles: Option<Vec<String>>,
    #[serde(default)]
    pub runtime_adapter: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SshHostGroupMemberInput {
    pub host_id: Uuid,
    #[serde(default = "default_registry_priority")]
    pub sort_order: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SshHostGroupMemberResponse {
    pub host_id: Uuid,
    pub host_name: String,
    pub address: String,
    pub port: i32,
    pub username: String,
    pub sort_order: i32,
    pub last_test_ok: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct CreateSshHostGroupRequest {
    pub name: String,
    #[serde(default = "default_env_tag")]
    pub env_tag: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub members: Vec<SshHostGroupMemberInput>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSshHostGroupRequest {
    pub name: Option<String>,
    pub env_tag: Option<String>,
    pub description: Option<String>,
    pub scope: Option<String>,
    pub project_id: Option<Uuid>,
    pub members: Option<Vec<SshHostGroupMemberInput>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SshHostGroupResponse {
    pub id: Uuid,
    pub name: String,
    pub env_tag: String,
    pub description: String,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
    pub members: Vec<SshHostGroupMemberResponse>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestSshHostGroupItem {
    pub host_id: Uuid,
    pub host_name: String,
    pub address: String,
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_info: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestSshHostGroupResponse {
    pub ok: bool,
    pub message: String,
    pub total: usize,
    pub passed: usize,
    pub results: Vec<TestSshHostGroupItem>,
}

// ─── P2 Helm Chart Versions ────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct HelmChartVersionResponse {
    pub id: Uuid,
    pub chart_id: Uuid,
    pub version: String,
    pub files: std::collections::BTreeMap<String, String>,
    pub changelog: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub is_active: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateHelmChartVersionRequest {
    pub version: String,
    pub files: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub changelog: String,
    #[serde(default = "default_env_enabled")]
    pub activate: bool,
}

#[derive(Debug, Deserialize)]
pub struct RollbackHelmChartRequest {
    pub version: String,
}

// ─── Users & Permissions (Jenkins Matrix) ──────────────

pub const GLOBAL_PERMISSIONS: &[&str] = &[
    "overall.read",
    "user.manage",
    "audit.read",
    "project.create",
    "project.read_all",
    "project.manage_all",
    "credential.read",
    "credential.manage",
    "toolchain.read",
    "toolchain.manage",
    "registry.read",
    "registry.manage",
    "git_provider.read",
    "git_provider.manage",
    "cluster.read",
    "cluster.manage",
    "host.read",
    "host.manage",
    "template.read",
    "template.manage",
];

pub const PROJECT_PERMISSIONS: &[&str] = &[
    "project.read",
    "project.configure",
    "project.delete",
    "pipeline.manage",
    "build.trigger",
    "build.cancel",
    "build.approve",
];

#[derive(Debug, Serialize)]
pub struct UserResponse {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: String,
    pub is_admin: bool,
    pub global_permissions: Vec<String>,
    pub is_active: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<crate::models::User> for UserResponse {
    fn from(u: crate::models::User) -> Self {
        Self {
            id: u.id,
            username: u.username,
            display_name: u.display_name,
            email: u.email,
            is_admin: u.is_admin,
            global_permissions: u.global_permissions,
            is_active: u.is_active,
            last_login_at: u.last_login_at,
            created_at: u.created_at,
            updated_at: u.updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct UserOptionResponse {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
}

#[derive(Debug, Serialize)]
pub struct CurrentUserResponse {
    pub id: Option<Uuid>,
    pub username: String,
    pub display_name: String,
    pub email: String,
    pub is_admin: bool,
    pub global_permissions: Vec<String>,
    pub auth_enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub is_admin: bool,
    #[serde(default)]
    pub global_permissions: Vec<String>,
    #[serde(default = "default_env_enabled")]
    pub is_active: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateUserRequest {
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub is_admin: Option<bool>,
    pub global_permissions: Option<Vec<String>>,
    pub is_active: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ResetPasswordRequest {
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub old_password: String,
    pub new_password: String,
}

#[derive(Debug, Serialize)]
pub struct ProjectPermissionEntry {
    pub user_id: Uuid,
    pub username: String,
    pub display_name: String,
    pub is_admin: bool,
    pub permissions: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ProjectPermissionsResponse {
    pub project_id: Uuid,
    pub inherit_global_permissions: bool,
    pub my_permissions: Vec<String>,
    pub entries: Vec<ProjectPermissionEntry>,
}

#[derive(Debug, Deserialize)]
pub struct ProjectPermissionInput {
    pub user_id: Uuid,
    pub permissions: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProjectPermissionsRequest {
    pub inherit_global_permissions: bool,
    pub entries: Vec<ProjectPermissionInput>,
}

impl CredentialResponse {
    /// 结合凭证实例与类型元模型构造脱敏响应（严格默认关闭：`plain_fields` 仅含白名单非敏感字段）
    pub fn from_credential_and_type(
        c: crate::models::Credential,
        ctype: Option<&crate::credential_types::CredentialType>,
        project_name: Option<String>,
    ) -> Self {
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
        let public_key = c
            .data
            .get("public_key")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let schema_fields = ctype
            .and_then(|t| t.parsed_fields().ok())
            .unwrap_or_default();
        let (field_keys, plain_fields) = crate::credential_types::compute_plain_fields(
            &c.data,
            &c.secret_keys,
            &schema_fields,
        );

        let now = Utc::now();
        let expiring_soon = c
            .expires_at
            .is_some_and(|exp| exp <= now + chrono::Duration::days(7));

        Self {
            id: c.id,
            name: c.name,
            cred_type: c.cred_type.clone(),
            type_label: ctype.map_or_else(|| c.cred_type.clone(), |t| t.label.clone()),
            category: ctype.map_or_else(|| "custom".to_string(), |t| t.category.clone()),
            tone: ctype.map_or_else(|| "slate".to_string(), |t| t.tone.clone()),
            capabilities: ctype.map_or_else(Vec::new, |t| t.capabilities.clone()),
            description: c.description,
            account_url,
            public_key,
            field_keys,
            secret_keys: c.secret_keys,
            plain_fields,
            scope: c.scope,
            project_id: c.project_id,
            project_name,
            expires_at: c.expires_at,
            expiring_soon,
            last_used_at: c.last_used_at,
            created_at: c.created_at,
            updated_at: c.updated_at,
        }
    }
}

impl From<crate::models::Credential> for CredentialResponse {
    fn from(c: crate::models::Credential) -> Self {
        Self::from_credential_and_type(c, None, None)
    }
}

// ─── Personal Access Tokens (PAT) ───────────────────────

#[derive(Debug, Deserialize)]
pub struct CreateApiTokenRequest {
    pub name: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    pub expires_in_days: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ApiTokenResponse {
    pub id: Uuid,
    pub name: String,
    pub token_prefix: String,
    pub scopes: Vec<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl From<crate::models::ApiToken> for ApiTokenResponse {
    fn from(t: crate::models::ApiToken) -> Self {
        Self {
            id: t.id,
            name: t.name,
            token_prefix: t.token_prefix,
            scopes: t.scopes,
            expires_at: t.expires_at,
            last_used_at: t.last_used_at,
            revoked_at: t.revoked_at,
            created_at: t.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CreateApiTokenResponse {
    pub token: String,
    pub item: ApiTokenResponse,
}

// ─── Pipeline 静态镜像预检与跨流水线汇总 (Phase 3 #68) ────────────

/// `POST /api/pipelines/validate` 返回的单条镜像动静分离分析结果（脱敏）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineImageAnalysisItemResponse {
    pub step_name: String,
    pub step_type: String,
    pub role: String,
    /// `"static_dependency"` | `"dynamic_artifact"`
    pub dependency_kind: String,
    pub original_image: String,
    pub resolved_image: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_source: Option<String>,
    pub pull_policy: String,
    /// `"OK"` | `"READY"` | `"PULLABLE"` | `"ACTION_REQUIRED"` | `"WARN"` | `"BLOCKED"` | `"SKIPPED"`
    pub status: String,
    pub detail: String,
}

/// 流水线目标执行环境脱敏摘要
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineValidateEnvSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    pub is_default: bool,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_test_ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_platform: Option<String>,
    pub image_auth_policy: String,
    pub pull_policy: String,
}

/// `POST /api/pipelines/validate` 完整响应（保持 `ok` 与 `expanded_step_count` 向后兼容）
#[derive(Debug, Clone, Serialize)]
pub struct PipelineValidateResponse {
    pub ok: bool,
    pub expanded_step_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<PipelineValidateEnvSummary>,
    #[serde(default)]
    pub image_analysis: Vec<PipelineImageAnalysisItemResponse>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// `GET /api/execution-environments/{id}/pipeline-images` 汇总项
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvPipelineImageRef {
    pub image: String,
    pub resolved_image: String,
    /// `"static_dependency"` | `"dynamic_artifact"`
    pub dependency_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_name: Option<String>,
    #[serde(default)]
    pub pipelines: Vec<String>,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_status: Option<String>,
}

/// `GET /api/execution-environments/{id}/pipeline-images` 响应
#[derive(Debug, Clone, Serialize)]
pub struct EnvPipelineImagesResponse {
    pub environment_id: Uuid,
    pub environment_name: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_platform: Option<String>,
    pub runtime_adapter: String,
    pub pipeline_count: usize,
    #[serde(default)]
    pub static_images: Vec<EnvPipelineImageRef>,
    #[serde(default)]
    pub dynamic_artifacts: Vec<EnvPipelineImageRef>,
    pub offline_export_script: String,
    pub offline_import_script: String,
}
