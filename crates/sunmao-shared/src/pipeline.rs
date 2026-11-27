//! Pipeline YAML 类型定义
//!
//! 定义 Pipeline 的 YAML 结构，支持解析和序列化。

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;

/// 保留内置变量名（用户参数不得占用）
pub const RESERVED_VARS: &[&str] = &[
    "TIMESTAMP",
    "BUILD_NUMBER",
    "BRANCH",
    "COMMIT_SHA",
    "COMMIT_SHA_SHORT",
    "COMMIT_MSG",
    "HOST",
    "PREV_BUILD_NUMBER",
];

/// Pipeline 定义（YAML 顶层结构）
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PipelineDef {
    /// Pipeline 名称
    pub name: String,
    /// 描述
    #[serde(default)]
    pub description: Option<String>,
    /// 构建参数声明
    #[serde(default)]
    pub params: Vec<ParamDef>,
    /// 全局环境变量
    #[serde(default)]
    pub env: Option<HashMap<String, String>>,
    /// 执行环境名称。为空时使用已登记的默认环境。
    #[serde(default)]
    pub environment: Option<String>,
    /// 步骤列表（顺序执行）
    pub steps: Vec<StepDef>,
}

/// 构建参数类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    String,
    Bool,
    Choice,
}

impl Default for ParamType {
    fn default() -> Self {
        ParamType::String
    }
}

/// 构建参数声明
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ParamDef {
    /// 参数名（作为环境变量注入）
    pub name: String,
    /// 参数类型
    #[serde(rename = "type", default)]
    pub param_type: ParamType,
    /// 默认值
    #[serde(default)]
    pub default: Option<String>,
    /// 是否必填
    #[serde(default)]
    pub required: bool,
    /// choice 类型的可选值
    #[serde(default)]
    pub options: Option<Vec<String>>,
    /// 描述
    #[serde(default)]
    pub description: Option<String>,
}

/// 步骤定义（通过 type 字段区分）
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StepDef {
    /// Git 克隆
    GitClone {
        name: String,
        url: String,
        #[serde(default)]
        branch: Option<String>,
        #[serde(default)]
        credential: Option<String>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// Kaniko 镜像构建
    KanikoBuild {
        name: String,
        dockerfile: String,
        context: String,
        destination: String,
        credential: String,
        #[serde(default)]
        resources: Option<ResourceDef>,
        #[serde(default)]
        timeout_secs: Option<u64>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 部署到 K8s
    Deploy {
        name: String,
        namespace: String,
        deployment: String,
        image_overrides: Vec<ImageOverride>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 健康检查（支持跨命名空间 kubeconfig 查 Deployment，或省略 deployment 纯 HTTP 轮询）
    HealthCheck {
        name: String,
        #[serde(default)]
        namespace: Option<String>,
        #[serde(default)]
        deployment: Option<String>,
        #[serde(default)]
        kubeconfig_credential: Option<String>,
        #[serde(default)]
        http_url: Option<String>,
        #[serde(default)]
        timeout_secs: Option<u64>,
        #[serde(default)]
        poll_interval_secs: Option<u64>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 通知（简单 webhook POST）
    Notification {
        name: String,
        url: String,
        #[serde(default)]
        payload: Option<String>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// HTTP 请求（可指定方法/头/期望状态码）
    HttpRequest {
        name: String,
        url: String,
        #[serde(default)]
        method: Option<String>,
        #[serde(default)]
        headers: Option<HashMap<String, String>>,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        expect_status: Option<u16>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 等待固定时长
    Wait {
        name: String,
        duration_secs: u64,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// Shell 脚本（在 K8s Pod 内执行，可选挂载 kubeconfig 凭证）
    Shell {
        name: String,
        script: String,
        #[serde(default)]
        image: Option<String>,
        #[serde(default)]
        kubeconfig_credential: Option<String>,
        #[serde(default)]
        resources: Option<ResourceDef>,
        #[serde(default)]
        timeout_secs: Option<u64>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 人工审批节点（suspend-to-DB）
    ManualApproval {
        name: String,
        #[serde(default)]
        prompt: Option<String>,
        #[serde(default)]
        approvers: Option<Vec<String>>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 非 K8s 服务器 SSH 滚动部署
    SshDeploy {
        name: String,
        credential: String,
        user: String,
        #[serde(deserialize_with = "string_or_vec")]
        hosts: Vec<String>,
        #[serde(default)]
        strategy: RollingStrategy,
        artifact: SshArtifact,
        #[serde(default)]
        hooks: SshHooks,
        #[serde(default)]
        health_check: Option<SshHealthCheck>,
        #[serde(default)]
        on_failure: OnFailure,
        #[serde(default)]
        rollback: Option<RollbackDef>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 渲染模板（取代裸 shell 的 sed -i 变量替换）
    RenderTemplate {
        name: String,
        template: String,
        output: String,
        #[serde(default)]
        vars: Option<HashMap<String, String>>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 循环展开（for_each）
    ///
    /// 在 Pipeline 装载后、执行前被 `dsl::expand` 展开为 N 份普通步骤。
    /// `items` 表达式求值为字符串列表；`var`（默认 `item`）作为当前迭代值注入。
    ForEach {
        name: String,
        items: String,
        #[serde(default)]
        var: Option<String>,
        #[serde(default)]
        steps: Vec<StepDef>,
        #[serde(default)]
        common: StepCommon,
    },
    /// 把消息写入构建日志。message 支持 ${VAR} 参数替换。
    Print {
        name: String,
        message: String,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 按条件只执行其中一个分支。
    If {
        name: String,
        condition: String,
        #[serde(default)]
        then_steps: Vec<StepDef>,
        #[serde(default)]
        else_steps: Vec<StepDef>,
        #[serde(default)]
        common: StepCommon,
    },
    /// 条件为真时重复执行，条件变假后停止。超过 100 次视为失败。
    While {
        name: String,
        condition: String,
        #[serde(default)]
        steps: Vec<StepDef>,
        #[serde(default)]
        common: StepCommon,
    },
    /// 把镜像作为容器启动。用于部署目标里的「容器」。
    ContainerDeploy {
        name: String,
        image: String,
        #[serde(default)]
        container_name: Option<String>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 原生 Helm 部署步骤（临时拉起指定版本 Helm 容器，支持跨命名空间、代码仓/平台模板/HTTP Repo/OCI）
    HelmDeploy {
        name: String,
        #[serde(default)]
        action: HelmAction,
        release: String,
        namespace: String,
        /// 代码仓 Chart 路径、HTTP Repo chart 名、oci://... 或 platform://<name>
        #[serde(default)]
        chart: Option<String>,
        /// SunMao 平台托管的 Helm Chart 模板名称
        #[serde(default)]
        chart_template: Option<String>,
        /// 远程 HTTP Helm 仓库地址
        #[serde(default)]
        repo_url: Option<String>,
        /// 远程或 OCI Chart 版本号
        #[serde(default)]
        version: Option<String>,
        /// Helm CLI 版本（按 executor.helm_images 映射或替换镜像 tag）
        #[serde(default)]
        helm_version: Option<String>,
        /// 直接指定 Helm 执行镜像
        #[serde(default)]
        helm_image: Option<String>,
        /// values 文件列表（按序 -f 传入）
        #[serde(default)]
        values_files: Vec<String>,
        /// 内联 YAML values 内容
        #[serde(default)]
        values_inline: Option<String>,
        /// 普通键值覆盖（--set-string）
        #[serde(default)]
        set: HashMap<String, String>,
        /// 敏感键值覆盖（支持 ${VAR} 或 cred:<凭证名>.<字段名>，挂载为临时 Secret 并日志脱敏）
        #[serde(default)]
        set_secrets: HashMap<String, String>,
        /// 目标集群 kubeconfig 凭证名（支持跨命名空间/外部集群；留空走当前集群 ServiceAccount）
        #[serde(default)]
        kubeconfig_credential: Option<String>,
        /// 私有 HTTP Repo / OCI Chart 仓库凭证名
        #[serde(default)]
        registry_credential: Option<String>,
        /// 当前集群临时 Helm Pod 使用的 ServiceAccount（留空默认 sunmao-server）
        #[serde(default)]
        service_account: Option<String>,
        /// 目标命名空间不存在时自动创建
        #[serde(default)]
        create_namespace: bool,
        /// upgrade 失败自动回滚（默认 true）
        #[serde(default = "default_true_bool")]
        atomic: bool,
        /// 等待资源就绪（默认 true）
        #[serde(default = "default_true_bool")]
        wait: bool,
        /// 仅试跑不修改集群（--dry-run）
        #[serde(default)]
        dry_run: bool,
        /// uninstall 时保留发布历史
        #[serde(default)]
        keep_history: bool,
        /// rollback 目标 revision（None 或 0 回滚到上一版本）
        #[serde(default)]
        revision: Option<u32>,
        /// 超时秒数（默认 300）
        #[serde(default)]
        timeout_secs: Option<u64>,
        /// 附加 Helm 参数
        #[serde(default)]
        extra_args: Vec<String>,
        #[serde(default)]
        resources: Option<ResourceDef>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
    },
}

/// Helm 步骤动作类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HelmAction {
    /// helm upgrade --install（默认）
    Upgrade,
    /// helm rollback
    Rollback,
    /// helm uninstall
    Uninstall,
    /// helm template（仅渲染校验）
    Template,
}

impl Default for HelmAction {
    fn default() -> Self {
        Self::Upgrade
    }
}

fn default_true_bool() -> bool {
    true
}

/// 公共字段，供未来虚拟步骤复用
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct StepCommon {
    #[serde(default)]
    pub when: Option<String>,
    #[serde(default)]
    pub continue_on_error: bool,
    #[serde(default)]
    pub workspace: bool,
    #[serde(default)]
    pub parallel_group: Option<String>,
}

/// 允许 hosts 字段既可写成标量字符串（逗号分隔），也可写成列表
fn string_or_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrVec {
        String(String),
        Vec(Vec<String>),
    }
    match StringOrVec::deserialize(deserializer)? {
        StringOrVec::String(s) => Ok(vec![s]),
        StringOrVec::Vec(v) => Ok(v),
    }
}

/// 资源限制与请求
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ResourceDef {
    #[serde(default = "default_cpu")]
    pub cpu: String,
    #[serde(default = "default_memory")]
    pub memory: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests_cpu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests_memory: Option<String>,
}

fn default_cpu() -> String {
    "1".to_string()
}

fn default_memory() -> String {
    "2Gi".to_string()
}

/// 镜像覆盖
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImageOverride {
    pub container: String,
    pub image: String,
}

/// SSH 滚动策略
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RollingStrategy {
    /// 批次大小，支持整数（如 "2"）或百分比（如 "25%"）
    #[serde(default = "default_batch_size")]
    pub batch_size: String,
    /// 批次间暂停秒数
    #[serde(default)]
    pub pause_between_batches_secs: u64,
    /// 允许失败的最大主机数
    #[serde(default)]
    pub max_failed_hosts: u32,
}

impl Default for RollingStrategy {
    fn default() -> Self {
        Self {
            batch_size: default_batch_size(),
            pause_between_batches_secs: 0,
            max_failed_hosts: 0,
        }
    }
}

fn default_batch_size() -> String {
    "1".to_string()
}

impl RollingStrategy {
    /// 根据主机总数计算批次大小（>=1）
    pub fn resolve_batch_size(&self, total: usize) -> usize {
        let bs = self.batch_size.trim();
        if let Some(pct) = bs.strip_suffix('%') {
            if let Ok(p) = pct.trim().parse::<f64>() {
                let n = ((total as f64) * p / 100.0).ceil() as usize;
                return n.max(1);
            }
        }
        bs.parse::<usize>().unwrap_or(1).max(1)
    }
}

/// SSH 部署产物
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SshArtifact {
    /// 本地产物路径（相对 workspace 或绝对路径）
    pub src: String,
    /// 远程目标路径
    pub dest: String,
}

/// SSH 部署钩子
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct SshHooks {
    /// 停止前钩子（可选，如从 LB 摘除）
    #[serde(default)]
    pub pre_stop: Option<String>,
    /// 部署命令（可选）
    #[serde(default)]
    pub deploy: Option<String>,
    /// 启动后钩子（可选，如注册到 LB）
    #[serde(default)]
    pub post_start: Option<String>,
}

/// SSH 远程健康检查
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SshHealthCheck {
    pub url: String,
    #[serde(default = "default_expect_status")]
    pub expect_status: u16,
    #[serde(default = "default_interval_secs")]
    pub interval_secs: u64,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
}

fn default_expect_status() -> u16 {
    200
}
fn default_interval_secs() -> u64 {
    5
}
fn default_timeout_secs() -> u64 {
    60
}

/// SSH 部署失败策略
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnFailure {
    Rollback,
    Stop,
    Continue,
}

impl Default for OnFailure {
    fn default() -> Self {
        OnFailure::Stop
    }
}

/// 回滚范围
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RollbackScope {
    /// 回滚所有已更新主机 + 当前失败主机
    All,
    /// 仅回滚当前批
    Batch,
}

impl Default for RollbackScope {
    fn default() -> Self {
        RollbackScope::Batch
    }
}

/// 回滚定义
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RollbackDef {
    #[serde(default)]
    pub scope: RollbackScope,
    pub script: String,
}

impl StepDef {
    /// 获取步骤名称
    pub fn name(&self) -> &str {
        match self {
            Self::GitClone { name, .. } => name,
            Self::KanikoBuild { name, .. } => name,
            Self::Deploy { name, .. } => name,
            Self::HealthCheck { name, .. } => name,
            Self::Notification { name, .. } => name,
            Self::HttpRequest { name, .. } => name,
            Self::Wait { name, .. } => name,
            Self::Shell { name, .. } => name,
            Self::ManualApproval { name, .. } => name,
            Self::SshDeploy { name, .. } => name,
            Self::RenderTemplate { name, .. } => name,
            Self::ForEach { name, .. } => name,
            Self::Print { name, .. } => name,
            Self::If { name, .. } => name,
            Self::While { name, .. } => name,
            Self::ContainerDeploy { name, .. } => name,
            Self::HelmDeploy { name, .. } => name,
        }
    }

    /// 获取步骤类型标识
    pub fn step_type(&self) -> &'static str {
        match self {
            Self::GitClone { .. } => "git_clone",
            Self::KanikoBuild { .. } => "kaniko_build",
            Self::Deploy { .. } => "deploy",
            Self::HealthCheck { .. } => "health_check",
            Self::Notification { .. } => "notification",
            Self::HttpRequest { .. } => "http_request",
            Self::Wait { .. } => "wait",
            Self::Shell { .. } => "shell",
            Self::ManualApproval { .. } => "manual_approval",
            Self::SshDeploy { .. } => "ssh_deploy",
            Self::RenderTemplate { .. } => "render_template",
            Self::ForEach { .. } => "for_each",
            Self::Print { .. } => "print",
            Self::If { .. } => "if",
            Self::While { .. } => "while",
            Self::ContainerDeploy { .. } => "container_deploy",
            Self::HelmDeploy { .. } => "helm_deploy",
        }
    }

    /// 获取并行组（同组步骤并行执行）
    pub fn parallel_group(&self) -> Option<&str> {
        match self {
            Self::GitClone { parallel_group, .. } => parallel_group.as_deref(),
            Self::KanikoBuild { parallel_group, .. } => parallel_group.as_deref(),
            Self::Deploy { parallel_group, .. } => parallel_group.as_deref(),
            Self::HealthCheck { parallel_group, .. } => parallel_group.as_deref(),
            Self::Notification { parallel_group, .. } => parallel_group.as_deref(),
            Self::HttpRequest { parallel_group, .. } => parallel_group.as_deref(),
            Self::Wait { parallel_group, .. } => parallel_group.as_deref(),
            Self::Shell { parallel_group, .. } => parallel_group.as_deref(),
            Self::ManualApproval { parallel_group, .. } => parallel_group.as_deref(),
            Self::SshDeploy { parallel_group, .. } => parallel_group.as_deref(),
            Self::RenderTemplate { parallel_group, .. } => parallel_group.as_deref(),
            Self::ForEach { common, .. } => common.parallel_group.as_deref(),
            Self::Print { parallel_group, .. } => parallel_group.as_deref(),
            Self::If { common, .. } => common.parallel_group.as_deref(),
            Self::While { common, .. } => common.parallel_group.as_deref(),
            Self::ContainerDeploy { parallel_group, .. } => parallel_group.as_deref(),
            Self::HelmDeploy { parallel_group, .. } => parallel_group.as_deref(),
        }
    }

    /// 获取条件执行表达式
    pub fn when(&self) -> Option<&str> {
        match self {
            Self::GitClone { when, .. } => when.as_deref(),
            Self::KanikoBuild { when, .. } => when.as_deref(),
            Self::Deploy { when, .. } => when.as_deref(),
            Self::HealthCheck { when, .. } => when.as_deref(),
            Self::Notification { when, .. } => when.as_deref(),
            Self::HttpRequest { when, .. } => when.as_deref(),
            Self::Wait { when, .. } => when.as_deref(),
            Self::Shell { when, .. } => when.as_deref(),
            Self::ManualApproval { when, .. } => when.as_deref(),
            Self::SshDeploy { when, .. } => when.as_deref(),
            Self::RenderTemplate { when, .. } => when.as_deref(),
            Self::ForEach { common, .. } => common.when.as_deref(),
            Self::Print { when, .. } => when.as_deref(),
            Self::If { common, .. } => common.when.as_deref(),
            Self::While { common, .. } => common.when.as_deref(),
            Self::ContainerDeploy { when, .. } => when.as_deref(),
            Self::HelmDeploy { when, .. } => when.as_deref(),
        }
    }

    /// 失败是否继续
    pub fn continue_on_error(&self) -> bool {
        match self {
            Self::GitClone { continue_on_error, .. } => *continue_on_error,
            Self::KanikoBuild { continue_on_error, .. } => *continue_on_error,
            Self::Deploy { continue_on_error, .. } => *continue_on_error,
            Self::HealthCheck { continue_on_error, .. } => *continue_on_error,
            Self::Notification { continue_on_error, .. } => *continue_on_error,
            Self::HttpRequest { continue_on_error, .. } => *continue_on_error,
            Self::Wait { continue_on_error, .. } => *continue_on_error,
            Self::Shell { continue_on_error, .. } => *continue_on_error,
            Self::ManualApproval { continue_on_error, .. } => *continue_on_error,
            Self::SshDeploy { continue_on_error, .. } => *continue_on_error,
            Self::RenderTemplate { continue_on_error, .. } => *continue_on_error,
            Self::ForEach { common, .. } => common.continue_on_error,
            Self::Print { continue_on_error, .. } => *continue_on_error,
            Self::If { common, .. } => common.continue_on_error,
            Self::While { common, .. } => common.continue_on_error,
            Self::ContainerDeploy { continue_on_error, .. } => *continue_on_error,
            Self::HelmDeploy { continue_on_error, .. } => *continue_on_error,
        }
    }

    /// 是否挂载 per-build 共享工作区
    pub fn workspace(&self) -> bool {
        match self {
            Self::GitClone { workspace, .. } => *workspace,
            Self::KanikoBuild { workspace, .. } => *workspace,
            Self::Deploy { workspace, .. } => *workspace,
            Self::HealthCheck { workspace, .. } => *workspace,
            Self::Notification { workspace, .. } => *workspace,
            Self::HttpRequest { workspace, .. } => *workspace,
            Self::Wait { workspace, .. } => *workspace,
            Self::Shell { workspace, .. } => *workspace,
            Self::ManualApproval { workspace, .. } => *workspace,
            Self::SshDeploy { workspace, .. } => *workspace,
            Self::RenderTemplate { workspace, .. } => *workspace,
            Self::ForEach { common, .. } => common.workspace,
            Self::Print { workspace, .. } => *workspace,
            Self::If { common, .. } => common.workspace,
            Self::While { common, .. } => common.workspace,
            Self::ContainerDeploy { workspace, .. } => *workspace,
            Self::HelmDeploy { workspace, .. } => *workspace,
        }
    }
}

impl PipelineDef {
    /// 从 YAML 字符串解析
    pub fn from_yaml(yaml: &str) -> Result<Self, serde_yaml::Error> {
        serde_yaml::from_str(yaml)
    }

    /// 序列化为 YAML 字符串
    pub fn to_yaml(&self) -> Result<String, serde_yaml::Error> {
        serde_yaml::to_string(self)
    }

    /// 从 JSON Value 解析（数据库存储格式）
    pub fn from_json(value: &serde_json::Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value.clone())
    }

    /// 序列化为 JSON Value
    pub fn to_json(&self) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::to_value(self)
    }

    /// 递归扁平化步骤列表为 `(step_name, step_type)`，供创建构建时持久化 `build_steps`。
    /// `if`（`then_steps` 后接 `else_steps`）与 `while` 的子步骤紧跟在父步骤后；
    /// `for_each` 不在此处预展开。
    pub fn flatten_steps_for_persistence(steps: &[StepDef]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for step in steps {
            out.push((step.name().to_string(), step.step_type().to_string()));
            match step {
                StepDef::If { then_steps, else_steps, .. } => {
                    out.extend(Self::flatten_steps_for_persistence(then_steps));
                    out.extend(Self::flatten_steps_for_persistence(else_steps));
                }
                StepDef::While { steps: inner, .. } => {
                    out.extend(Self::flatten_steps_for_persistence(inner));
                }
                _ => {}
            }
        }
        out
    }

    /// 校验 Pipeline 定义
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("pipeline name is required".into());
        }
        if self.steps.is_empty() {
            return Err("pipeline must have at least one step".into());
        }
        // 校验参数
        let mut param_names = std::collections::HashSet::new();
        for p in &self.params {
            if p.name.trim().is_empty() {
                return Err("param name is required".into());
            }
            if !param_names.insert(p.name.as_str()) {
                return Err(format!("duplicate param name: {}", p.name));
            }
            if RESERVED_VARS.contains(&p.name.as_str()) {
                return Err(format!("param name '{}' conflicts with a reserved built-in variable", p.name));
            }
            if p.param_type == ParamType::Choice {
                let options = p.options.as_ref().ok_or_else(|| {
                    format!("choice param '{}' must define options", p.name)
                })?;
                if options.is_empty() {
                    return Err(format!("choice param '{}' must have non-empty options", p.name));
                }
                if let Some(def) = &p.default {
                    if !options.contains(def) {
                        return Err(format!(
                            "choice param '{}' default '{}' is not in options",
                            p.name, def
                        ));
                    }
                }
            }
        }
        // 检查步骤名称唯一性
        let mut names = std::collections::HashSet::new();
        for step in &self.steps {
            if !names.insert(step.name()) {
                return Err(format!("duplicate step name: {}", step.name()));
            }
            // manual_approval 不可并行
            if let StepDef::ManualApproval { parallel_group: Some(_), .. } = step {
                return Err(format!(
                    "manual_approval step '{}' cannot have parallel_group",
                    step.name()
                ));
            }
            // for_each 不能内嵌 manual_approval；递归检查
            if let StepDef::ForEach { steps: inner, .. } = step {
                if inner.iter().any(|s| matches!(s, StepDef::ManualApproval { .. })) {
                    return Err(format!(
                        "for_each step '{}' cannot contain manual_approval",
                        step.name()
                    ));
                }
                // 嵌套 for_each 中同样禁止 manual_approval
                fn contains_manual_approval(steps: &[StepDef]) -> bool {
                    for s in steps {
                        if matches!(s, StepDef::ManualApproval { .. }) {
                            return true;
                        }
                        if let StepDef::ForEach { steps: inner, .. } = s {
                            if contains_manual_approval(inner) {
                                return true;
                            }
                        }
                    }
                    false
                }
                if contains_manual_approval(inner) {
                    return Err(format!(
                        "for_each step '{}' (or its nested loops) contains manual_approval",
                        step.name()
                    ));
                }
            }
            // render_template 必须有 template 与 output
            if let StepDef::RenderTemplate { template, output, .. } = step {
                if template.trim().is_empty() {
                    return Err(format!(
                        "render_template step '{}' missing 'template'",
                        step.name()
                    ));
                }
                if output.trim().is_empty() {
                    return Err(format!(
                        "render_template step '{}' missing 'output'",
                        step.name()
                    ));
                }
                if output.contains("..") {
                    return Err(format!(
                        "render_template step '{}' output path must not contain '..'",
                        step.name()
                    ));
                }
            }
            // for_each 必须有 items 与 steps
            if let StepDef::ForEach { items, steps: inner, .. } = step {
                if items.trim().is_empty() {
                    return Err(format!(
                        "for_each step '{}' missing 'items'",
                        step.name()
                    ));
                }
                if inner.is_empty() {
                    return Err(format!(
                        "for_each step '{}' must have at least one inner step",
                        step.name()
                    ));
                }
            }
            // health_check 静态校验：deployment+namespace 或 http_url 至少配置其一
            if let StepDef::HealthCheck {
                namespace,
                deployment,
                http_url,
                ..
            } = step
            {
                let has_deploy = deployment.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                let has_ns = namespace.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                let has_http = http_url.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                if has_deploy && !has_ns {
                    return Err(format!(
                        "health_check step '{}' specifies 'deployment' but missing 'namespace'",
                        step.name()
                    ));
                }
                if !has_deploy && !has_http {
                    return Err(format!(
                        "health_check step '{}' requires either 'deployment' (with 'namespace') or 'http_url'",
                        step.name()
                    ));
                }
            }
            // helm_deploy 静态校验
            if let StepDef::HelmDeploy {
                action,
                release,
                namespace,
                chart,
                chart_template,
                values_files,
                extra_args,
                ..
            } = step
            {
                if release.trim().is_empty() {
                    return Err(format!("helm_deploy step '{}' missing 'release'", step.name()));
                }
                if namespace.trim().is_empty() {
                    return Err(format!("helm_deploy step '{}' missing 'namespace'", step.name()));
                }
                let has_chart = chart.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                let has_tpl = chart_template.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                if has_chart && has_tpl {
                    return Err(format!(
                        "helm_deploy step '{}' cannot specify both 'chart' and 'chart_template'",
                        step.name()
                    ));
                }
                if matches!(action, HelmAction::Upgrade | HelmAction::Template) && !has_chart && !has_tpl {
                    return Err(format!(
                        "helm_deploy step '{}' requires either 'chart' or 'chart_template'",
                        step.name()
                    ));
                }
                for vf in values_files {
                    if vf.contains("..") {
                        return Err(format!(
                            "helm_deploy step '{}' values_files path must not contain '..'",
                            step.name()
                        ));
                    }
                }
                for arg in extra_args {
                    if arg.contains('\n') || arg.contains('\r') || arg.contains(';') || arg.contains('`') || arg.contains("$(") {
                        return Err(format!(
                            "helm_deploy step '{}' contains disallowed characters in extra_args",
                            step.name()
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_pipeline_yaml() {
        let yaml = r#"
name: test-pipeline
description: "A test pipeline"
env:
  REGISTRY: swr.cn-east-2.myhuaweicloud.com
steps:
  - type: kaniko_build
    name: build-backend
    dockerfile: docker/Dockerfile.server
    context: .
    destination: ${REGISTRY}/dx_x2era/server:latest
    credential: swr-auth
    timeout_secs: 600
  - type: deploy
    name: deploy-app
    namespace: sunmao-system
    deployment: sunmao
    image_overrides:
      - container: server
        image: ${REGISTRY}/dx_x2era/server:latest
  - type: health_check
    name: verify
    namespace: sunmao-system
    deployment: sunmao
    http_url: http://sunmao:8080/healthz
    timeout_secs: 120
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert_eq!(pipeline.name, "test-pipeline");
        assert_eq!(pipeline.steps.len(), 3);
        assert_eq!(pipeline.steps[0].step_type(), "kaniko_build");
        assert_eq!(pipeline.steps[1].step_type(), "deploy");
        assert_eq!(pipeline.steps[2].step_type(), "health_check");
        assert!(pipeline.validate().is_ok());
    }

    #[test]
    fn test_validate_empty_steps() {
        let yaml = r#"
name: empty
steps: []
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert!(pipeline.validate().is_err());
    }

    #[test]
    fn test_parse_params_and_new_steps() {
        let yaml = r#"
name: enhanced
params:
  - name: TARGET_ENV
    type: choice
    options: [staging, prod]
    default: staging
    required: true
  - name: SKIP_TESTS
    type: bool
    default: "false"
steps:
  - type: http_request
    name: notify-start
    url: https://hooks.example.com/x
    method: POST
    body: '{"env":"${TARGET_ENV}"}'
    expect_status: 200
  - type: wait
    name: cool-down
    duration_secs: 30
  - type: manual_approval
    name: approve
    prompt: "ok?"
    approvers: [alice]
    when: '${TARGET_ENV} == "prod"'
  - type: notification
    name: notify-done
    url: https://hooks.example.com/done
    payload: '{"status":"ok"}'
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert_eq!(pipeline.params.len(), 2);
        assert_eq!(pipeline.params[0].param_type, ParamType::Choice);
        assert_eq!(pipeline.steps.len(), 4);
        assert_eq!(pipeline.steps[0].step_type(), "http_request");
        assert_eq!(pipeline.steps[2].step_type(), "manual_approval");
        assert!(pipeline.validate().is_ok());
    }

    #[test]
    fn test_validate_choice_default_out_of_options() {
        let yaml = r#"
name: bad
params:
  - name: E
    type: choice
    options: [a, b]
    default: c
steps:
  - type: wait
    name: w
    duration_secs: 1
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert!(pipeline.validate().is_err());
    }

    #[test]
    fn test_validate_reserved_param_name() {
        let yaml = r#"
name: bad
params:
  - name: BUILD_NUMBER
    type: string
steps:
  - type: wait
    name: w
    duration_secs: 1
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert!(pipeline.validate().is_err());
    }

    #[test]
    fn test_ssh_deploy_hosts_scalar_and_list() {
        let yaml = r#"
name: ssh
steps:
  - type: ssh_deploy
    name: rolling
    credential: prod-ssh
    user: deploy
    hosts: "10.0.0.1,10.0.0.2"
    artifact: { src: app, dest: /opt/app/app }
    strategy: { batch_size: "50%" }
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert_eq!(pipeline.steps.len(), 1);
        if let StepDef::SshDeploy { hosts, strategy, .. } = &pipeline.steps[0] {
            assert_eq!(hosts, &vec!["10.0.0.1,10.0.0.2".to_string()]);
            assert_eq!(strategy.resolve_batch_size(4), 2);
        } else {
            panic!("expected ssh_deploy");
        }
        assert!(pipeline.validate().is_ok());
    }

    #[test]
    fn test_manual_approval_forbids_parallel_group() {
        let yaml = r#"
name: bad
steps:
  - type: manual_approval
    name: a
    parallel_group: g1
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert!(pipeline.validate().is_err());
    }

    #[test]
    fn test_branch_is_reserved_param_name() {
        let yaml = r#"
name: bad
params:
  - name: BRANCH
    type: string
steps:
  - type: print
    name: p
    message: hi
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert!(pipeline.validate().is_err());
    }

    #[test]
    fn test_flatten_steps_for_persistence_order() {
        let yaml = r#"
name: flatten
steps:
  - type: print
    name: s1
    message: start
  - type: while
    name: loop1
    condition: '${loop_index} != "2"'
    steps:
      - type: print
        name: loop1-body
        message: tick
  - type: if
    name: gate
    condition: '${FLAG} == "yes"'
    then_steps:
      - type: shell
        name: gate-build
        script: echo build
      - type: deploy
        name: gate-deploy
        namespace: sunmao
        deployment: app
        image_overrides:
          - container: app
            image: img:1
    else_steps:
      - type: print
        name: gate-skip
        message: skipped
  - type: for_each
    name: fe
    items: "a,b"
    steps:
      - type: print
        name: fe-inner
        message: "${item}"
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        let flat = PipelineDef::flatten_steps_for_persistence(&pipeline.steps);
        let names: Vec<(&str, &str)> = flat.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
        assert_eq!(
            names,
            vec![
                ("s1", "print"),
                ("loop1", "while"),
                ("loop1-body", "print"),
                ("gate", "if"),
                ("gate-build", "shell"),
                ("gate-deploy", "deploy"),
                ("gate-skip", "print"),
                ("fe", "for_each"),
            ]
        );
    }

    #[test]
    fn test_helm_deploy_parse_and_validate() {
        let yaml = r#"
name: helm-release
steps:
  - type: helm_deploy
    name: release-demo
    release: demo-app
    namespace: prod-ns
    chart_template: web-service
    helm_version: "3.14"
    create_namespace: true
    atomic: true
    wait: true
    set:
      image.tag: "${BRANCH}-${BUILD_NUMBER}"
    set_secrets:
      db.password: "cred:pg-secret.password"
    kubeconfig_credential: prod-cluster-kc
  - type: helm_deploy
    name: rollback-demo
    action: rollback
    release: demo-app
    namespace: prod-ns
    revision: 1
"#;
        let p = PipelineDef::from_yaml(yaml).unwrap();
        assert!(p.validate().is_ok());
        assert_eq!(p.steps[0].step_type(), "helm_deploy");

        let conflict = r#"
name: bad-helm
steps:
  - type: helm_deploy
    name: bad
    release: demo
    namespace: ns
    chart: ./chart
    chart_template: web-service
"#;
        assert!(PipelineDef::from_yaml(conflict).unwrap().validate().is_err());

        let missing = r#"
name: bad-helm-2
steps:
  - type: helm_deploy
    name: bad
    release: demo
    namespace: ns
"#;
        assert!(PipelineDef::from_yaml(missing).unwrap().validate().is_err());
    }

    #[test]
    fn test_health_check_and_shell_kubeconfig_and_resource_requests() {
        let yaml = r#"
name: cross-ns-verify
steps:
  - type: kaniko_build
    name: build
    dockerfile: Dockerfile
    context: .
    destination: reg/org/app:1
    credential: swr-auth
    resources:
      cpu: "4"
      memory: 8Gi
      requests_cpu: 500m
      requests_memory: 1Gi
  - type: shell
    name: check-migrations
    script: "kubectl get pods -n dbhub"
    kubeconfig_credential: dbhub-kubeconfig
  - type: health_check
    name: check-deploy
    namespace: dbhub
    deployment: dbhub-dbhub-frontend
    kubeconfig_credential: dbhub-kubeconfig
    http_url: http://dbhub-dbhub-frontend.dbhub.svc.cluster.local/healthz
  - type: health_check
    name: check-http-only
    http_url: http://dbhub-dbhub-backend.dbhub.svc.cluster.local:8080/api/ready
"#;
        let p = PipelineDef::from_yaml(yaml).unwrap();
        assert!(p.validate().is_ok());

        // health_check 同时缺 deployment 与 http_url 应报错
        let bad_hc = r#"
name: bad-hc
steps:
  - type: health_check
    name: empty-hc
"#;
        assert!(PipelineDef::from_yaml(bad_hc).unwrap().validate().is_err());

        // health_check 有 deployment 无 namespace 应报错
        let bad_hc2 = r#"
name: bad-hc-2
steps:
  - type: health_check
    name: missing-ns
    deployment: my-app
"#;
        assert!(PipelineDef::from_yaml(bad_hc2).unwrap().validate().is_err());
    }
}
