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

/// Pipeline 声明式 Webhook 触发规则（省略时仅触发默认分支 Push）
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct TriggerConfig {
    /// Push 分支匹配（glob，如 ["main", "release/*"]）
    #[serde(default)]
    pub branches: Vec<String>,
    /// 排除分支
    #[serde(default)]
    pub branches_ignore: Vec<String>,
    /// Tag 匹配（如 ["v*"]）
    #[serde(default)]
    pub tags: Vec<String>,
    /// PR / Merge Request 触发规则
    #[serde(default)]
    pub pull_request: Option<PrTriggerConfig>,
    /// 变更文件路径过滤（glob，如 ["backend/**"]）
    #[serde(default)]
    pub paths: Vec<String>,
    /// 是否回写 Git Commit Status（默认 true）
    #[serde(default = "default_true_bool")]
    pub report_commit_status: bool,
}

/// Pull Request / Merge Request 触发子配置
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PrTriggerConfig {
    #[serde(default = "default_true_bool")]
    pub enabled: bool,
    #[serde(default)]
    pub target_branches: Vec<String>,
}

impl Default for PrTriggerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            target_branches: Vec::new(),
        }
    }
}

/// 流水线后置钩子定义
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct PostHooksDef {
    /// 无论主流程成功、失败、取消或超时，始终执行
    #[serde(default)]
    pub always: Vec<StepDef>,
    /// 主流程全部成功后执行
    #[serde(default)]
    pub on_success: Vec<StepDef>,
    /// 主流程失败、被取消或超时后执行
    #[serde(default)]
    pub on_failure: Vec<StepDef>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Pipeline 定义（YAML 顶层结构）
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PipelineDef {
    /// Pipeline 名称
    pub name: String,
    /// 描述
    #[serde(default)]
    pub description: Option<String>,
    /// Webhook 触发配置（可选）
    #[serde(default)]
    pub triggers: Option<TriggerConfig>,
    /// 构建参数声明
    #[serde(default)]
    pub params: Vec<ParamDef>,
    /// 全局环境变量
    #[serde(default)]
    pub env: Option<HashMap<String, String>>,
    /// 构建/执行集群名称（支持 `build_cluster` 与兼容别名 `environment`）。为空时使用已登记的默认构建集群。
    #[serde(default, alias = "environment")]
    pub build_cluster: Option<String>,
    /// 流水线默认容器镜像（供未显式设置 image 的 shell 步骤继承，支持 ${VAR} 变量替换）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_image: Option<String>,
    /// Host 档遇到显式 shell.image 时是否严格拦截（默认 false：打印告警并继续）
    #[serde(default, skip_serializing_if = "is_false")]
    pub strict_image_runtime: bool,
    /// 流水线主流程总超时秒数（可选，至少 1 秒）
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// 步骤列表（顺序执行）
    pub steps: Vec<StepDef>,
    /// 流水线后置钩子（on_success / on_failure / always）
    #[serde(default)]
    pub post: Option<PostHooksDef>,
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

/// Shell 步骤声明式凭证绑定
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ShellCredentialBinding {
    /// 凭证名称
    pub credential: String,
    /// 整组注入环境变量前缀（如 `OSS_` -> `OSS_ACCESS_KEY`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_prefix: Option<String>,
    /// 指定环境变量映射（如 `{ DATABASE_URL: "dsn" }`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, String>>,
    /// 文件型凭证的字段名（默认取 `content` / `private_key` / 首个文件字段）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// 文件挂载后将该路径写入指定环境变量名（如 `SIGN_CERT_PATH`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_env: Option<String>,
    /// 容器运行时可选指定挂载路径（如 `/var/run/secrets/cert.pem`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_path: Option<String>,
}

/// 流水线静态凭证引用条目（用于作用域、字段存在性与能力预检）
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CredentialReference {
    pub credential: String,
    pub field: Option<String>,
    pub required_capability: Option<String>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
    /// 镜像构建（支持 `image_build` 语义别名与向后兼容的 `kaniko_build`）
    #[serde(alias = "image_build")]
    KanikoBuild {
        name: String,
        dockerfile: String,
        context: String,
        destination: String,
        #[serde(default)]
        registry: Option<String>,
        #[serde(default)]
        credential: Option<String>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
    /// 部署到 K8s
    Deploy {
        name: String,
        namespace: String,
        deployment: String,
        image_overrides: Vec<ImageOverride>,
        #[serde(default)]
        target_cluster: Option<String>,
        #[serde(default)]
        kubeconfig_credential: Option<String>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
    /// 健康检查（支持跨命名空间 kubeconfig 查 Deployment，或省略 deployment 纯 HTTP 轮询）
    HealthCheck {
        name: String,
        #[serde(default)]
        namespace: Option<String>,
        #[serde(default)]
        deployment: Option<String>,
        #[serde(default)]
        target_cluster: Option<String>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
    /// 通知（支持自动识别飞书/钉钉/企微/Slack 卡片与通用 JSON）
    Notification {
        name: String,
        url: String,
        #[serde(default)]
        channel: NotificationChannel,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        secret: Option<String>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
    /// Shell 脚本（在容器或宿主内执行，可选挂载 kubeconfig、镜像仓库凭证及声明式凭证环境变量/文件）
    Shell {
        name: String,
        script: String,
        #[serde(default)]
        image: Option<String>,
        #[serde(default)]
        kubeconfig_credential: Option<String>,
        #[serde(default)]
        registry: Option<String>,
        #[serde(default)]
        registry_credential: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<HashMap<String, String>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        credentials: Vec<ShellCredentialBinding>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
    /// 人工审批节点（suspend-to-DB）
    ManualApproval {
        name: String,
        #[serde(default)]
        prompt: Option<String>,
        #[serde(default)]
        approvers: Option<Vec<String>>,
        #[serde(default)]
        timeout_secs: Option<u64>,
        #[serde(default)]
        notify_url: Option<String>,
        #[serde(default)]
        notify_channel: NotificationChannel,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
    /// 非 K8s 服务器 SSH 滚动部署（支持引用主机组/主机资产或兼容裸写 hosts + user + credential）
    SshDeploy {
        name: String,
        #[serde(default)]
        host_group: Option<String>,
        #[serde(default, deserialize_with = "string_or_vec")]
        host_names: Vec<String>,
        #[serde(default)]
        credential: Option<String>,
        #[serde(default)]
        user: Option<String>,
        #[serde(default, deserialize_with = "string_or_vec")]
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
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
    /// 把镜像作为容器启动（幂等替换同名旧容器，支持端口/环境变量/卷/重启策略/验活）。用于部署目标里的「容器」。
    ContainerDeploy {
        name: String,
        image: String,
        #[serde(default)]
        target_cluster: Option<String>,
        #[serde(default)]
        container_name: Option<String>,
        #[serde(default)]
        ports: Vec<String>,
        #[serde(default)]
        env: HashMap<String, String>,
        #[serde(default)]
        volumes: Vec<String>,
        #[serde(default)]
        network: Option<String>,
        #[serde(default)]
        restart_policy: Option<String>,
        #[serde(default)]
        pull_policy: Option<String>,
        #[serde(default)]
        registry: Option<String>,
        #[serde(default)]
        registry_credential: Option<String>,
        #[serde(default)]
        extra_args: Vec<String>,
        #[serde(default)]
        health_check_secs: Option<u64>,
        #[serde(default)]
        when: Option<String>,
        #[serde(default)]
        continue_on_error: bool,
        #[serde(default)]
        workspace: bool,
        #[serde(default)]
        parallel_group: Option<String>,
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
    /// 原生 Helm 部署步骤（临时拉起指定版本 Helm 容器，支持跨命名空间、代码仓/平台模板/HTTP Repo/OCI）
    HelmDeploy {
        name: String,
        #[serde(default)]
        action: HelmAction,
        release: String,
        namespace: String,
        /// 目标 K8s 容器集群名（留空时从 kubeconfig_credential / build_cluster / 当前集群解析）
        #[serde(default)]
        target_cluster: Option<String>,
        /// 引用基础设施「制品与镜像仓库」名称（支持 http Helm Repo 与 OCI Repo）
        #[serde(default)]
        helm_repo: Option<String>,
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
        /// 普通键值覆盖（--set，保留数值/布尔等原生类型）
        #[serde(default)]
        set: HashMap<String, String>,
        /// 字符串键值覆盖（--set-string，专用于纯数字镜像 tag 或短 SHA）
        #[serde(default)]
        set_string: HashMap<String, String>,
        /// 敏感键值覆盖（支持 ${VAR} 或 cred:<凭证名>.<字段名>，挂载为临时 Secret 并日志脱敏）
        #[serde(default)]
        set_secrets: HashMap<String, String>,
        /// 是否在本地 Chart 执行前运行 `helm dependency update`
        #[serde(default)]
        dependency_update: bool,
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
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        retry_delay_secs: Option<u64>,
    },
}

/// 通知渠道类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationChannel {
    /// 按 Webhook URL 自动识别（飞书/钉钉/企微/Slack/通用）
    #[default]
    Auto,
    Feishu,
    Dingtalk,
    Wecom,
    Slack,
    Generic,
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
    #[serde(default)]
    pub retries: u8,
    #[serde(default)]
    pub retry_delay_secs: Option<u64>,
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

    /// 修改步骤名称（供展开/后置钩子前缀命名使用）
    pub fn set_name(&mut self, new_name: String) {
        match self {
            Self::GitClone { name, .. } => *name = new_name,
            Self::KanikoBuild { name, .. } => *name = new_name,
            Self::Deploy { name, .. } => *name = new_name,
            Self::HealthCheck { name, .. } => *name = new_name,
            Self::Notification { name, .. } => *name = new_name,
            Self::HttpRequest { name, .. } => *name = new_name,
            Self::Wait { name, .. } => *name = new_name,
            Self::Shell { name, .. } => *name = new_name,
            Self::ManualApproval { name, .. } => *name = new_name,
            Self::SshDeploy { name, .. } => *name = new_name,
            Self::RenderTemplate { name, .. } => *name = new_name,
            Self::ForEach { name, .. } => *name = new_name,
            Self::Print { name, .. } => *name = new_name,
            Self::If { name, .. } => *name = new_name,
            Self::While { name, .. } => *name = new_name,
            Self::ContainerDeploy { name, .. } => *name = new_name,
            Self::HelmDeploy { name, .. } => *name = new_name,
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

    /// 失败重试次数（0 表示不重试，上限 5）
    pub fn retries(&self) -> u8 {
        match self {
            Self::GitClone { retries, .. } => *retries,
            Self::KanikoBuild { retries, .. } => *retries,
            Self::Deploy { retries, .. } => *retries,
            Self::HealthCheck { retries, .. } => *retries,
            Self::Notification { retries, .. } => *retries,
            Self::HttpRequest { retries, .. } => *retries,
            Self::Wait { retries, .. } => *retries,
            Self::Shell { retries, .. } => *retries,
            Self::ManualApproval { retries, .. } => *retries,
            Self::SshDeploy { retries, .. } => *retries,
            Self::RenderTemplate { retries, .. } => *retries,
            Self::ForEach { common, .. } => common.retries,
            Self::Print { retries, .. } => *retries,
            Self::If { common, .. } => common.retries,
            Self::While { common, .. } => common.retries,
            Self::ContainerDeploy { retries, .. } => *retries,
            Self::HelmDeploy { retries, .. } => *retries,
        }
    }

    /// 原始 retry_delay_secs 配置（用于静态校验）
    pub fn retry_delay_secs_raw(&self) -> Option<u64> {
        match self {
            Self::GitClone { retry_delay_secs, .. } => *retry_delay_secs,
            Self::KanikoBuild { retry_delay_secs, .. } => *retry_delay_secs,
            Self::Deploy { retry_delay_secs, .. } => *retry_delay_secs,
            Self::HealthCheck { retry_delay_secs, .. } => *retry_delay_secs,
            Self::Notification { retry_delay_secs, .. } => *retry_delay_secs,
            Self::HttpRequest { retry_delay_secs, .. } => *retry_delay_secs,
            Self::Wait { retry_delay_secs, .. } => *retry_delay_secs,
            Self::Shell { retry_delay_secs, .. } => *retry_delay_secs,
            Self::ManualApproval { retry_delay_secs, .. } => *retry_delay_secs,
            Self::SshDeploy { retry_delay_secs, .. } => *retry_delay_secs,
            Self::RenderTemplate { retry_delay_secs, .. } => *retry_delay_secs,
            Self::ForEach { common, .. } => common.retry_delay_secs,
            Self::Print { retry_delay_secs, .. } => *retry_delay_secs,
            Self::If { common, .. } => common.retry_delay_secs,
            Self::While { common, .. } => common.retry_delay_secs,
            Self::ContainerDeploy { retry_delay_secs, .. } => *retry_delay_secs,
            Self::HelmDeploy { retry_delay_secs, .. } => *retry_delay_secs,
        }
    }

    /// 实际生效的重试间隔秒数（默认 5 秒，限制在 1..=300 秒）
    pub fn retry_delay_secs(&self) -> u64 {
        self.retry_delay_secs_raw().unwrap_or(5).clamp(1, 300)
    }
}

impl PipelineDef {
    /// 获取顶层构建集群名称（已兼容 YAML 中 `build_cluster` 与别名 `environment`）
    pub fn effective_build_cluster(&self) -> Option<&str> {
        self.build_cluster
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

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
        if let Some(0) = self.timeout_secs {
            return Err("pipeline timeout_secs must be >= 1".into());
        }
        if let Some(raw_default_img) = self.default_image.as_deref() {
            let trimmed = raw_default_img.trim();
            if trimmed.is_empty() {
                return Err("pipeline default_image cannot be empty".into());
            }
            if trimmed.chars().any(|c| {
                c.is_whitespace()
                    || matches!(c, ';' | '|' | '&' | '`' | '<' | '>' | '\'' | '"')
            }) {
                return Err(format!(
                    "pipeline default_image '{}' contains invalid whitespace or shell metacharacters",
                    trimmed
                ));
            }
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
        Self::validate_steps_slice(&self.steps, "steps", true)?;
        if let Some(post) = &self.post {
            Self::validate_steps_slice(&post.on_success, "post.on_success", false)?;
            Self::validate_steps_slice(&post.on_failure, "post.on_failure", false)?;
            Self::validate_steps_slice(&post.always, "post.always", false)?;
        }
        Ok(())
    }

    fn validate_steps_slice(
        steps: &[StepDef],
        scope_label: &str,
        allow_manual_approval: bool,
    ) -> Result<(), String> {
        // 检查步骤名称唯一性（作用域内）
        let mut names = std::collections::HashSet::new();
        for step in steps {
            if !names.insert(step.name()) {
                return Err(format!("duplicate step name in {}: {}", scope_label, step.name()));
            }
            if step.retries() > 5 {
                return Err(format!("step '{}' retries must be <= 5", step.name()));
            }
            if let Some(delay) = step.retry_delay_secs_raw() {
                if delay == 0 || delay > 300 {
                    return Err(format!(
                        "step '{}' retry_delay_secs must be between 1 and 300",
                        step.name()
                    ));
                }
            }
            if !allow_manual_approval && matches!(step, StepDef::ManualApproval { .. }) {
                return Err(format!(
                    "{} cannot contain manual_approval step '{}'",
                    scope_label,
                    step.name()
                ));
            }
            // manual_approval 不可并行，且 timeout_secs 不得为 0
            if let StepDef::ManualApproval { parallel_group, timeout_secs, .. } = step {
                if parallel_group.is_some() {
                    return Err(format!(
                        "manual_approval step '{}' cannot have parallel_group",
                        step.name()
                    ));
                }
                if matches!(timeout_secs, Some(0)) {
                    return Err(format!(
                        "manual_approval step '{}' timeout_secs must be >= 1",
                        step.name()
                    ));
                }
            }
            // for_each 不能内嵌 manual_approval；递归检查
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
                Self::validate_steps_slice(inner, &format!("{}.for_each({})", scope_label, step.name()), false)?;
            }
            if let StepDef::If { then_steps, else_steps, .. } = step {
                Self::validate_steps_slice(then_steps, &format!("{}.if({}).then", scope_label, step.name()), allow_manual_approval)?;
                Self::validate_steps_slice(else_steps, &format!("{}.if({}).else", scope_label, step.name()), allow_manual_approval)?;
            }
            if let StepDef::While { steps: inner, .. } = step {
                Self::validate_steps_slice(inner, &format!("{}.while({})", scope_label, step.name()), false)?;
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
            // shell 声明式凭证挂载静态校验
            if let StepDef::Shell { env: step_env, credentials, .. } = step {
                if let Some(env_map) = step_env {
                    for k in env_map.keys() {
                        if k.trim().is_empty() || k.contains('=') || k.contains('\n') || k.contains('\r') {
                            return Err(format!(
                                "shell step '{}' has invalid env variable name '{}'",
                                step.name(),
                                k
                            ));
                        }
                    }
                }
                for binding in credentials {
                    if binding.credential.trim().is_empty() {
                        return Err(format!(
                            "shell step '{}' credential binding missing 'credential' name",
                            step.name()
                        ));
                    }
                    if let Some(mp) = binding.mount_path.as_deref() {
                        let trimmed = mp.trim();
                        if !trimmed.starts_with('/') || trimmed.contains("..") || trimmed.contains('\n') || trimmed.contains('\r') {
                            return Err(format!(
                                "shell step '{}' mount_path '{}' must be an absolute path without '..'",
                                step.name(),
                                mp
                            ));
                        }
                    }
                    if let Some(fe) = binding.file_env.as_deref() {
                        if fe.trim().is_empty() || fe.contains('=') || fe.contains('\n') || fe.contains('\r') {
                            return Err(format!(
                                "shell step '{}' has invalid file_env '{}'",
                                step.name(),
                                fe
                            ));
                        }
                    }
                }
            }
            // container_deploy 静态校验
            if let StepDef::ContainerDeploy {
                image,
                restart_policy,
                pull_policy,
                health_check_secs,
                extra_args,
                ..
            } = step
            {
                if image.trim().is_empty() {
                    return Err(format!(
                        "container_deploy step '{}' missing 'image'",
                        step.name()
                    ));
                }
                if let Some(rp) = restart_policy.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if !matches!(rp, "no" | "on-failure" | "always" | "unless-stopped") {
                        return Err(format!(
                            "container_deploy step '{}' invalid restart_policy '{}'",
                            step.name(),
                            rp
                        ));
                    }
                }
                if let Some(pp) = pull_policy.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if !matches!(pp, "always" | "if_not_present" | "never") {
                        return Err(format!(
                            "container_deploy step '{}' invalid pull_policy '{}'",
                            step.name(),
                            pp
                        ));
                    }
                }
                if let Some(secs) = health_check_secs {
                    if *secs > 120 {
                        return Err(format!(
                            "container_deploy step '{}' health_check_secs must be <= 120",
                            step.name()
                        ));
                    }
                }
                for arg in extra_args {
                    if arg.contains('\n') || arg.contains('\r') {
                        return Err(format!(
                            "container_deploy step '{}' extra_args must not contain newlines",
                            step.name()
                        ));
                    }
                }
            }
            // ssh_deploy 静态校验：支持主机组/主机资产模式或传统 hosts+user+credential 模式
            if let StepDef::SshDeploy {
                host_group,
                host_names,
                credential,
                user,
                hosts,
                ..
            } = step
            {
                let has_group = host_group.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
                let has_host_names = host_names.iter().any(|h| !h.trim().is_empty());
                let has_bare_hosts = hosts.iter().any(|h| !h.trim().is_empty());
                if !has_group && !has_host_names && !has_bare_hosts {
                    return Err(format!(
                        "ssh_deploy step '{}' requires host_group, host_names, or hosts",
                        step.name()
                    ));
                }
                if has_bare_hosts {
                    if credential.as_deref().map(str::trim).unwrap_or("").is_empty() {
                        return Err(format!(
                            "ssh_deploy step '{}' missing 'credential' for bare hosts",
                            step.name()
                        ));
                    }
                    if user.as_deref().map(str::trim).unwrap_or("").is_empty() {
                        return Err(format!(
                            "ssh_deploy step '{}' missing 'user' for bare hosts",
                            step.name()
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// 提取流水线静态引用的容器集群目标明细（含 build_cluster 与各步骤 target_cluster）
    pub fn referenced_cluster_targets(&self) -> Vec<(String, &'static str, String, Option<String>)> {
        let mut out = Vec::new();
        if let Some(bc) = self.effective_build_cluster() {
            if !bc.contains("${") {
                out.push((bc.to_string(), "build_runner", "pipeline".to_string(), None));
            }
        }
        Self::collect_step_cluster_targets(&self.steps, &mut out);
        if let Some(post) = &self.post {
            Self::collect_step_cluster_targets(&post.on_success, &mut out);
            Self::collect_step_cluster_targets(&post.on_failure, &mut out);
            Self::collect_step_cluster_targets(&post.always, &mut out);
        }
        out
    }

    /// 提取流水线静态引用的所有容器集群名称
    pub fn referenced_cluster_names(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        for (name, _, _, _) in self.referenced_cluster_targets() {
            set.insert(name);
        }
        set.into_iter().collect()
    }

    /// 提取流水线静态引用的所有制品仓库名称
    pub fn referenced_registry_names(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        Self::collect_step_asset_names(&self.steps, &mut set, &mut std::collections::BTreeSet::new(), &mut std::collections::BTreeSet::new());
        if let Some(post) = &self.post {
            Self::collect_step_asset_names(&post.on_success, &mut set, &mut std::collections::BTreeSet::new(), &mut std::collections::BTreeSet::new());
            Self::collect_step_asset_names(&post.on_failure, &mut set, &mut std::collections::BTreeSet::new(), &mut std::collections::BTreeSet::new());
            Self::collect_step_asset_names(&post.always, &mut set, &mut std::collections::BTreeSet::new(), &mut std::collections::BTreeSet::new());
        }
        set.into_iter().collect()
    }

    /// 提取流水线静态引用的 SSH 主机组名称与主机名称 `(host_groups, host_names)`
    pub fn referenced_ssh_assets(&self) -> (Vec<String>, Vec<String>) {
        let mut regs = std::collections::BTreeSet::new();
        let mut groups = std::collections::BTreeSet::new();
        let mut hosts = std::collections::BTreeSet::new();
        Self::collect_step_asset_names(&self.steps, &mut regs, &mut groups, &mut hosts);
        if let Some(post) = &self.post {
            Self::collect_step_asset_names(&post.on_success, &mut regs, &mut groups, &mut hosts);
            Self::collect_step_asset_names(&post.on_failure, &mut regs, &mut groups, &mut hosts);
            Self::collect_step_asset_names(&post.always, &mut regs, &mut groups, &mut hosts);
        }
        (groups.into_iter().collect(), hosts.into_iter().collect())
    }

    fn collect_step_cluster_targets(
        steps: &[StepDef],
        out: &mut Vec<(String, &'static str, String, Option<String>)>,
    ) {
        for step in steps {
            match step {
                StepDef::Deploy { name, target_cluster: Some(tc), namespace, .. } => {
                    let t = tc.trim();
                    if !t.is_empty() && !t.contains("${") {
                        let ns = namespace.trim();
                        out.push((
                            t.to_string(),
                            "deploy_k8s",
                            name.clone(),
                            (!ns.is_empty() && !ns.contains("${")).then(|| ns.to_string()),
                        ));
                    }
                }
                StepDef::HelmDeploy { name, target_cluster: Some(tc), namespace, .. } => {
                    let t = tc.trim();
                    if !t.is_empty() && !t.contains("${") {
                        let ns = namespace.trim();
                        out.push((
                            t.to_string(),
                            "deploy_k8s",
                            name.clone(),
                            (!ns.is_empty() && !ns.contains("${")).then(|| ns.to_string()),
                        ));
                    }
                }
                StepDef::HealthCheck { name, target_cluster: Some(tc), namespace, .. } => {
                    let t = tc.trim();
                    if !t.is_empty() && !t.contains("${") {
                        let ns = namespace
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty() && !s.contains("${"))
                            .map(str::to_string);
                        out.push((t.to_string(), "deploy_k8s", name.clone(), ns));
                    }
                }
                StepDef::ContainerDeploy { name, target_cluster: Some(tc), .. } => {
                    let t = tc.trim();
                    if !t.is_empty() && !t.contains("${") {
                        out.push((t.to_string(), "deploy_docker", name.clone(), None));
                    }
                }
                StepDef::ForEach { steps: inner, .. } | StepDef::While { steps: inner, .. } => {
                    Self::collect_step_cluster_targets(inner, out);
                }
                StepDef::If { then_steps, else_steps, .. } => {
                    Self::collect_step_cluster_targets(then_steps, out);
                    Self::collect_step_cluster_targets(else_steps, out);
                }
                _ => {}
            }
        }
    }

    fn collect_step_asset_names(
        steps: &[StepDef],
        registries: &mut std::collections::BTreeSet<String>,
        host_groups: &mut std::collections::BTreeSet<String>,
        host_names: &mut std::collections::BTreeSet<String>,
    ) {
        let push_non_var = |target: &mut std::collections::BTreeSet<String>, raw: &str| {
            let t = raw.trim();
            if !t.is_empty() && !t.contains("${") {
                target.insert(t.to_string());
            }
        };
        for step in steps {
            match step {
                StepDef::KanikoBuild { registry: Some(r), .. }
                | StepDef::Shell { registry: Some(r), .. }
                | StepDef::ContainerDeploy { registry: Some(r), .. }
                | StepDef::HelmDeploy { helm_repo: Some(r), .. } => push_non_var(registries, r),
                StepDef::SshDeploy { host_group, host_names: hn, .. } => {
                    if let Some(g) = host_group {
                        push_non_var(host_groups, g);
                    }
                    for h in hn {
                        push_non_var(host_names, h);
                    }
                }
                StepDef::ForEach { steps: inner, .. } | StepDef::While { steps: inner, .. } => {
                    Self::collect_step_asset_names(inner, registries, host_groups, host_names);
                }
                StepDef::If { then_steps, else_steps, .. } => {
                    Self::collect_step_asset_names(then_steps, registries, host_groups, host_names);
                    Self::collect_step_asset_names(else_steps, registries, host_groups, host_names);
                }
                _ => {}
            }
        }
    }

    /// 提取流水线静态引用的完整凭证明细（名称 + 可选字段 + 可选要求能力）
    pub fn referenced_credential_refs(&self) -> Vec<CredentialReference> {
        let mut refs = std::collections::BTreeSet::new();
        if let Some(env_map) = &self.env {
            for val in env_map.values() {
                Self::collect_cred_expr(val, None, &mut refs);
            }
        }
        Self::collect_step_credential_refs(&self.steps, &mut refs);
        if let Some(post) = &self.post {
            Self::collect_step_credential_refs(&post.on_success, &mut refs);
            Self::collect_step_credential_refs(&post.on_failure, &mut refs);
            Self::collect_step_credential_refs(&post.always, &mut refs);
        }
        refs.into_iter().collect()
    }

    /// 递归提取流水线静态引用的所有凭证名称（自动忽略包含 `${` 的动态模板与空串）
    pub fn referenced_credential_names(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        for item in self.referenced_credential_refs() {
            set.insert(item.credential);
        }
        set.into_iter().collect()
    }

    fn push_cred_ref(
        out: &mut std::collections::BTreeSet<CredentialReference>,
        raw_name: &str,
        field: Option<String>,
        required_capability: Option<&str>,
    ) {
        let trimmed = raw_name.trim();
        if !trimmed.is_empty() && !trimmed.contains("${") {
            out.insert(CredentialReference {
                credential: trimmed.to_string(),
                field: field.map(|f| f.trim().to_string()).filter(|f| !f.is_empty()),
                required_capability: required_capability.map(str::to_string),
            });
        }
    }

    fn collect_cred_expr(
        raw_value: &str,
        required_capability: Option<&str>,
        out: &mut std::collections::BTreeSet<CredentialReference>,
    ) {
        let trimmed = raw_value.trim();
        if let Some(rest) = trimmed.strip_prefix("cred:") {
            if let Some((cred_name, field)) = rest.split_once('.') {
                if !field.contains("${") {
                    Self::push_cred_ref(out, cred_name, Some(field.to_string()), required_capability);
                } else {
                    Self::push_cred_ref(out, cred_name, None, required_capability);
                }
            }
        }
    }

    fn collect_step_credential_refs(
        steps: &[StepDef],
        out: &mut std::collections::BTreeSet<CredentialReference>,
    ) {
        for step in steps {
            match step {
                StepDef::GitClone { credential: Some(c), .. } => {
                    Self::push_cred_ref(out, c, None, Some("git_clone"));
                }
                StepDef::KanikoBuild { credential: Some(c), .. } => {
                    Self::push_cred_ref(out, c, None, Some("registry_auth"));
                }
                StepDef::SshDeploy { credential: Some(c), .. } => {
                    Self::push_cred_ref(out, c, None, Some("ssh"));
                }
                StepDef::Shell {
                    kubeconfig_credential,
                    registry_credential,
                    env,
                    credentials,
                    ..
                } => {
                    if let Some(c) = kubeconfig_credential {
                        Self::push_cred_ref(out, c, None, Some("kubeconfig"));
                    }
                    if let Some(c) = registry_credential {
                        Self::push_cred_ref(out, c, None, Some("registry_auth"));
                    }
                    if let Some(env_map) = env {
                        for val in env_map.values() {
                            Self::collect_cred_expr(val, None, out);
                        }
                    }
                    for binding in credentials {
                        let is_file = binding.file_env.is_some() || binding.mount_path.is_some();
                        let cap = if is_file {
                            Some("pipeline_file")
                        } else {
                            None
                        };
                        if let Some(ref field) = binding.field {
                            Self::push_cred_ref(out, &binding.credential, Some(field.clone()), cap);
                        } else if let Some(ref map) = binding.env {
                            if map.is_empty() {
                                Self::push_cred_ref(out, &binding.credential, None, cap);
                            } else {
                                for field in map.values() {
                                    Self::push_cred_ref(
                                        out,
                                        &binding.credential,
                                        Some(field.clone()),
                                        cap,
                                    );
                                }
                            }
                        } else {
                            Self::push_cred_ref(out, &binding.credential, None, cap);
                        }
                    }
                }
                StepDef::Deploy { kubeconfig_credential: Some(c), .. } => {
                    Self::push_cred_ref(out, c, None, Some("kubeconfig"));
                }
                StepDef::HealthCheck { kubeconfig_credential: Some(c), .. } => {
                    Self::push_cred_ref(out, c, None, Some("kubeconfig"));
                }
                StepDef::ContainerDeploy { registry_credential: Some(c), .. } => {
                    Self::push_cred_ref(out, c, None, Some("registry_auth"));
                }
                StepDef::Notification { url, secret, .. } => {
                    Self::collect_cred_expr(url, None, out);
                    if let Some(sec) = secret {
                        Self::collect_cred_expr(sec, None, out);
                    }
                }
                StepDef::HttpRequest { url, headers, body, .. } => {
                    Self::collect_cred_expr(url, None, out);
                    if let Some(hdrs) = headers {
                        for v in hdrs.values() {
                            Self::collect_cred_expr(v, None, out);
                        }
                    }
                    if let Some(b) = body {
                        Self::collect_cred_expr(b, None, out);
                    }
                }
                StepDef::RenderTemplate { vars: Some(var_map), .. } => {
                    for v in var_map.values() {
                        Self::collect_cred_expr(v, None, out);
                    }
                }
                StepDef::HelmDeploy {
                    kubeconfig_credential,
                    registry_credential,
                    set_secrets,
                    ..
                } => {
                    if let Some(c) = kubeconfig_credential {
                        Self::push_cred_ref(out, c, None, Some("kubeconfig"));
                    }
                    if let Some(c) = registry_credential {
                        Self::push_cred_ref(out, c, None, Some("registry_auth"));
                    }
                    for val in set_secrets.values() {
                        Self::collect_cred_expr(val, None, out);
                    }
                }
                StepDef::ForEach { steps: inner, .. } | StepDef::While { steps: inner, .. } => {
                    Self::collect_step_credential_refs(inner, out);
                }
                StepDef::If { then_steps, else_steps, .. } => {
                    Self::collect_step_credential_refs(then_steps, out);
                    Self::collect_step_credential_refs(else_steps, out);
                }
                _ => {}
            }
        }
    }

    /// 递归提取流水线引用的全部容器镜像与 Helm OCI Chart（结合 `env` 与 `params.default` 做静态变量展开）
    pub fn referenced_image_specs(&self, defaults: &PipelineImageDefaults) -> Vec<PipelineImageSpec> {
        let vars = self.static_env_map();
        let pipeline_default_image = Self::expand_opt_trimmed(self.default_image.as_deref(), &vars);
        let mut destinations = std::collections::HashSet::new();
        Self::collect_build_destinations(&self.steps, &vars, &mut destinations);
        if let Some(post) = &self.post {
            Self::collect_build_destinations(&post.always, &vars, &mut destinations);
            Self::collect_build_destinations(&post.on_success, &vars, &mut destinations);
            Self::collect_build_destinations(&post.on_failure, &vars, &mut destinations);
        }

        let mut out = Vec::new();
        Self::collect_step_images(
            &self.steps,
            &vars,
            pipeline_default_image.as_deref(),
            &destinations,
            defaults,
            &mut out,
        );
        if let Some(post) = &self.post {
            Self::collect_step_images(
                &post.always,
                &vars,
                pipeline_default_image.as_deref(),
                &destinations,
                defaults,
                &mut out,
            );
            Self::collect_step_images(
                &post.on_success,
                &vars,
                pipeline_default_image.as_deref(),
                &destinations,
                defaults,
                &mut out,
            );
            Self::collect_step_images(
                &post.on_failure,
                &vars,
                pipeline_default_image.as_deref(),
                &destinations,
                defaults,
                &mut out,
            );
        }
        out
    }

    fn static_env_map(&self) -> HashMap<String, String> {
        let mut vars = HashMap::new();
        for param in &self.params {
            if let Some(def) = &param.default {
                vars.insert(param.name.clone(), def.clone());
            }
        }
        if let Some(env_map) = &self.env {
            for (k, v) in env_map {
                vars.insert(k.clone(), v.clone());
            }
        }
        vars
    }

    fn expand_static_vars(raw: &str, vars: &HashMap<String, String>) -> String {
        let mut current = raw.to_string();
        for _ in 0..8 {
            let mut next = String::with_capacity(current.len());
            let mut rest = current.as_str();
            let mut changed = false;
            while let Some(start) = rest.find("${") {
                next.push_str(&rest[..start]);
                let after_open = &rest[start + 2..];
                if let Some(end) = after_open.find('}') {
                    let key = &after_open[..end];
                    if let Some(val) = vars.get(key) {
                        next.push_str(val);
                        changed = true;
                    } else {
                        next.push_str("${");
                        next.push_str(key);
                        next.push('}');
                    }
                    rest = &after_open[end + 1..];
                } else {
                    next.push_str(&rest[start..]);
                    rest = "";
                    break;
                }
            }
            next.push_str(rest);
            current = next;
            if !changed {
                break;
            }
        }
        current
    }

    fn expand_opt_trimmed(raw: Option<&str>, vars: &HashMap<String, String>) -> Option<String> {
        raw.map(|s| Self::expand_static_vars(s, vars))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn collect_build_destinations(
        steps: &[StepDef],
        vars: &HashMap<String, String>,
        out: &mut std::collections::HashSet<String>,
    ) {
        for step in steps {
            match step {
                StepDef::KanikoBuild { destination, .. } => {
                    let expanded = Self::expand_static_vars(destination, vars).trim().to_string();
                    if !expanded.is_empty() {
                        out.insert(expanded);
                    }
                }
                StepDef::ForEach { steps: inner, .. } | StepDef::While { steps: inner, .. } => {
                    Self::collect_build_destinations(inner, vars, out);
                }
                StepDef::If { then_steps, else_steps, .. } => {
                    Self::collect_build_destinations(then_steps, vars, out);
                    Self::collect_build_destinations(else_steps, vars, out);
                }
                _ => {}
            }
        }
    }

    fn collect_step_images(
        steps: &[StepDef],
        vars: &HashMap<String, String>,
        pipeline_default_image: Option<&str>,
        destinations: &std::collections::HashSet<String>,
        defaults: &PipelineImageDefaults,
        out: &mut Vec<PipelineImageSpec>,
    ) {
        for step in steps {
            match step {
                StepDef::KanikoBuild {
                    name,
                    context,
                    destination,
                    credential,
                    ..
                } => {
                    let exp_dest = Self::expand_static_vars(destination, vars).trim().to_string();
                    let exp_ctx = Self::expand_static_vars(context, vars).trim().to_string();
                    let exp_cred = Self::expand_opt_trimmed(credential.as_deref(), vars);
                    if exp_ctx.starts_with("git://")
                        || ((exp_ctx.starts_with("https://") || exp_ctx.starts_with("http://"))
                            && exp_ctx.ends_with(".git"))
                    {
                        out.push(PipelineImageSpec {
                            step_name: name.clone(),
                            step_type: "kaniko_build".to_string(),
                            role: "tool_git".to_string(),
                            raw_image: defaults.git_image.clone(),
                            is_default_slot: true,
                            explicit_credential: None,
                            pull_policy: None,
                            is_build_artifact: false,
                        });
                    }
                    out.push(PipelineImageSpec {
                        step_name: name.clone(),
                        step_type: "kaniko_build".to_string(),
                        role: "tool_kaniko".to_string(),
                        raw_image: defaults.kaniko_image.clone(),
                        is_default_slot: true,
                        explicit_credential: None,
                        pull_policy: None,
                        is_build_artifact: false,
                    });
                    if !exp_dest.is_empty() {
                        out.push(PipelineImageSpec {
                            step_name: name.clone(),
                            step_type: "kaniko_build".to_string(),
                            role: "build_destination".to_string(),
                            raw_image: exp_dest,
                            is_default_slot: false,
                            explicit_credential: exp_cred,
                            pull_policy: None,
                            is_build_artifact: true,
                        });
                    }
                }
                StepDef::Shell {
                    name,
                    image,
                    registry_credential,
                    ..
                } => {
                    let exp_img = Self::expand_opt_trimmed(image.as_deref(), vars);
                    let (raw_image, is_default_slot) = match exp_img {
                        Some(img) => (img, false),
                        None => match pipeline_default_image {
                            Some(def_img) => (def_img.to_string(), false),
                            None => (defaults.default_shell_image.clone(), true),
                        },
                    };
                    out.push(PipelineImageSpec {
                        step_name: name.clone(),
                        step_type: "shell".to_string(),
                        role: "runtime".to_string(),
                        raw_image,
                        is_default_slot,
                        explicit_credential: Self::expand_opt_trimmed(registry_credential.as_deref(), vars),
                        pull_policy: None,
                        is_build_artifact: false,
                    });
                }
                StepDef::ContainerDeploy {
                    name,
                    image,
                    pull_policy,
                    registry_credential,
                    ..
                } => {
                    let exp_img = Self::expand_static_vars(image, vars).trim().to_string();
                    if !exp_img.is_empty() {
                        let is_build_artifact = destinations.contains(&exp_img);
                        out.push(PipelineImageSpec {
                            step_name: name.clone(),
                            step_type: "container_deploy".to_string(),
                            role: "deploy".to_string(),
                            raw_image: exp_img,
                            is_default_slot: false,
                            explicit_credential: Self::expand_opt_trimmed(registry_credential.as_deref(), vars),
                            pull_policy: Self::expand_opt_trimmed(pull_policy.as_deref(), vars),
                            is_build_artifact,
                        });
                    }
                }
                StepDef::Deploy {
                    name,
                    image_overrides,
                    ..
                } => {
                    for ov in image_overrides {
                        let exp_img = Self::expand_static_vars(&ov.image, vars).trim().to_string();
                        if !exp_img.is_empty() {
                            let is_build_artifact = destinations.contains(&exp_img);
                            out.push(PipelineImageSpec {
                                step_name: name.clone(),
                                step_type: "deploy".to_string(),
                                role: "deploy".to_string(),
                                raw_image: exp_img,
                                is_default_slot: false,
                                explicit_credential: None,
                                pull_policy: None,
                                is_build_artifact,
                            });
                        }
                    }
                }
                StepDef::HelmDeploy {
                    name,
                    chart,
                    version,
                    helm_version,
                    helm_image,
                    registry_credential,
                    ..
                } => {
                    let exp_helm_img = Self::expand_opt_trimmed(helm_image.as_deref(), vars);
                    let exp_helm_ver = Self::expand_opt_trimmed(helm_version.as_deref(), vars);
                    let is_default_slot = exp_helm_img.is_none() && exp_helm_ver.is_none();
                    let raw_helm = resolve_helm_image_with_map(
                        &defaults.helm_image,
                        &defaults.helm_images,
                        exp_helm_img.as_deref(),
                        exp_helm_ver.as_deref(),
                    );
                    out.push(PipelineImageSpec {
                        step_name: name.clone(),
                        step_type: "helm_deploy".to_string(),
                        role: "tool_helm".to_string(),
                        raw_image: raw_helm,
                        is_default_slot,
                        explicit_credential: None,
                        pull_policy: None,
                        is_build_artifact: false,
                    });

                    if let Some(exp_chart) = Self::expand_opt_trimmed(chart.as_deref(), vars) {
                        if let Some(stripped) = exp_chart.strip_prefix("oci://") {
                            let chart_ref = stripped.trim().trim_end_matches('/');
                            if !chart_ref.is_empty() {
                                let last_seg = chart_ref.rsplit('/').next().unwrap_or(chart_ref);
                                let has_ref = last_seg.contains(':') || last_seg.contains('@');
                                let exp_ver = Self::expand_opt_trimmed(version.as_deref(), vars);
                                let full_oci = match exp_ver {
                                    Some(ver) if !has_ref => format!("{chart_ref}:{ver}"),
                                    _ => chart_ref.to_string(),
                                };
                                let is_build_artifact = destinations.contains(&full_oci);
                                out.push(PipelineImageSpec {
                                    step_name: name.clone(),
                                    step_type: "helm_deploy".to_string(),
                                    role: "oci_chart".to_string(),
                                    raw_image: full_oci,
                                    is_default_slot: false,
                                    explicit_credential: Self::expand_opt_trimmed(registry_credential.as_deref(), vars),
                                    pull_policy: None,
                                    is_build_artifact,
                                });
                            }
                        }
                    }
                }
                StepDef::ForEach { steps: inner, .. } | StepDef::While { steps: inner, .. } => {
                    Self::collect_step_images(
                        inner,
                        vars,
                        pipeline_default_image,
                        destinations,
                        defaults,
                        out,
                    );
                }
                StepDef::If { then_steps, else_steps, .. } => {
                    Self::collect_step_images(
                        then_steps,
                        vars,
                        pipeline_default_image,
                        destinations,
                        defaults,
                        out,
                    );
                    Self::collect_step_images(
                        else_steps,
                        vars,
                        pipeline_default_image,
                        destinations,
                        defaults,
                        out,
                    );
                }
                _ => {}
            }
        }
    }
}

/// 流水线静态镜像提取的平台默认镜像槽位
#[derive(Debug, Clone)]
pub struct PipelineImageDefaults {
    pub git_image: String,
    pub kaniko_image: String,
    pub helm_image: String,
    pub helm_images: HashMap<String, String>,
    pub default_shell_image: String,
}

impl Default for PipelineImageDefaults {
    fn default() -> Self {
        Self {
            git_image: "alpine/git:latest".to_string(),
            kaniko_image: "gcr.io/kaniko-project/executor:v1.23.2".to_string(),
            helm_image: "alpine/helm:3.17.3".to_string(),
            helm_images: HashMap::new(),
            default_shell_image: "alpine:3.19".to_string(),
        }
    }
}

impl From<&crate::config::ExecutorConfig> for PipelineImageDefaults {
    fn from(cfg: &crate::config::ExecutorConfig) -> Self {
        let default_shell = if cfg.default_shell_image.trim().is_empty() {
            "alpine:3.19".to_string()
        } else {
            cfg.default_shell_image.trim().to_string()
        };
        Self {
            git_image: cfg.git_image.clone(),
            kaniko_image: cfg.kaniko_image.clone(),
            helm_image: cfg.helm_image.clone(),
            helm_images: cfg.helm_images.clone(),
            default_shell_image: default_shell,
        }
    }
}

/// 流水线静态扫描提取出的镜像依赖项
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineImageSpec {
    pub step_name: String,
    pub step_type: String,
    /// `tool_git` | `tool_kaniko` | `tool_helm` | `runtime` | `deploy` | `build_destination` | `oci_chart`
    pub role: String,
    pub raw_image: String,
    pub is_default_slot: bool,
    pub explicit_credential: Option<String>,
    pub pull_policy: Option<String>,
    pub is_build_artifact: bool,
}

/// 按优先级解析 Helm 容器执行镜像（供运行期与静态分析共用）
pub fn resolve_helm_image_with_map(
    default_helm_image: &str,
    helm_images: &HashMap<String, String>,
    helm_image: Option<&str>,
    helm_version: Option<&str>,
) -> String {
    if let Some(img) = helm_image.map(str::trim).filter(|s| !s.is_empty()) {
        return img.to_string();
    }
    if let Some(ver) = helm_version.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(mapped) = helm_images.get(ver) {
            if !mapped.trim().is_empty() {
                return mapped.trim().to_string();
            }
        }
        let normalized = ver.strip_prefix('v').unwrap_or(ver);
        if let Some(mapped) = helm_images.get(normalized) {
            if !mapped.trim().is_empty() {
                return mapped.trim().to_string();
            }
        }
        let mut prefix_matches: Vec<(&String, &String)> = helm_images
            .iter()
            .filter(|(k, v)| {
                !v.trim().is_empty()
                    && (k.strip_prefix('v').unwrap_or(k.as_str()).starts_with(&format!("{normalized}."))
                        || normalized.starts_with(&format!("{}.", k.strip_prefix('v').unwrap_or(k.as_str()))))
            })
            .collect();
        prefix_matches.sort_by(|a, b| b.0.cmp(a.0));
        if let Some((_, mapped)) = prefix_matches.first() {
            return mapped.trim().to_string();
        }
        let base = default_helm_image.trim();
        let repo = match base.rsplit_once(':') {
            Some((left, right)) if !right.contains('/') => left,
            _ => base,
        };
        return format!("{repo}:{normalized}");
    }
    default_helm_image.to_string()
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
    fn test_referenced_credential_names_collects_nested_and_skips_templates() {
        let yaml = r#"
name: cred-scan
steps:
  - type: git_clone
    name: clone
    url: https://github.com/org/app.git
    credential: git-priv
  - type: if
    name: gate
    condition: '${DEPLOY} == "true"'
    then_steps:
      - type: helm_deploy
        name: helm
        release: app
        namespace: prod
        chart: deploy/helm/app
        kubeconfig_credential: prod-kc
        registry_credential: oci-auth
        set_secrets:
          db.password: cred:db-secret.password
          api.key: ${DYNAMIC_API_KEY}
    else_steps:
      - type: container_deploy
        name: cdep
        image: ghcr.io/org/app:1
        registry_credential: ghcr-auth
      - type: shell
        name: dyn-shell
        script: echo ok
        kubeconfig_credential: ${DYNAMIC_KC}
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert!(pipeline.validate().is_ok());
        assert_eq!(
            pipeline.referenced_credential_names(),
            vec![
                "db-secret".to_string(),
                "ghcr-auth".to_string(),
                "git-priv".to_string(),
                "oci-auth".to_string(),
                "prod-kc".to_string(),
            ]
        );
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
      replicaCount: "3"
      service.enabled: "false"
    set_string:
      image.tag: "20261208"
    dependency_update: true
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
        match &p.steps[0] {
            StepDef::HelmDeploy { set_string, dependency_update, .. } => {
                assert_eq!(set_string.get("image.tag").map(String::as_str), Some("20261208"));
                assert!(*dependency_update);
            }
            other => panic!("expected HelmDeploy, got {other:?}"),
        }
        match &p.steps[1] {
            StepDef::HelmDeploy { set_string, dependency_update, .. } => {
                assert!(set_string.is_empty());
                assert!(!*dependency_update);
            }
            other => panic!("expected HelmDeploy, got {other:?}"),
        }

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

    #[test]
    fn test_retries_timeout_and_post_hooks_validation() {
        let yaml = r#"
name: full-om7
timeout_secs: 900
steps:
  - type: shell
    name: test
    script: "cargo test"
    retries: 2
    retry_delay_secs: 10
post:
  on_success:
    - type: print
      name: ok
      message: "build ok"
  on_failure:
    - type: notification
      name: notify-fail
      url: "https://example.com/hook"
      retries: 1
  always:
    - type: shell
      name: cleanup
      script: "echo cleanup"
      kubeconfig_credential: cleanup-kube
"#;
        let p = PipelineDef::from_yaml(yaml).unwrap();
        assert!(p.validate().is_ok());
        assert_eq!(p.timeout_secs, Some(900));
        assert_eq!(p.steps[0].retries(), 2);
        assert_eq!(p.steps[0].retry_delay_secs(), 10);
        assert_eq!(p.referenced_credential_names(), vec!["cleanup-kube".to_string()]);

        // timeout_secs: 0 rejected
        let zero_timeout = "name: t\ntimeout_secs: 0\nsteps:\n  - type: wait\n    name: w\n    duration_secs: 1\n";
        assert!(PipelineDef::from_yaml(zero_timeout).unwrap().validate().is_err());

        // retries > 5 rejected
        let bad_retries = "name: t\nsteps:\n  - type: wait\n    name: w\n    duration_secs: 1\n    retries: 6\n";
        assert!(PipelineDef::from_yaml(bad_retries).unwrap().validate().is_err());

        // retry_delay_secs > 300 rejected
        let bad_delay = "name: t\nsteps:\n  - type: wait\n    name: w\n    duration_secs: 1\n    retries: 1\n    retry_delay_secs: 301\n";
        assert!(PipelineDef::from_yaml(bad_delay).unwrap().validate().is_err());

        // manual_approval inside post rejected
        let bad_post = r#"
name: bad-post
steps:
  - type: print
    name: s1
    message: hi
post:
  always:
    - type: manual_approval
      name: bad-gate
"#;
        assert!(PipelineDef::from_yaml(bad_post).unwrap().validate().is_err());
    }

    #[test]
    fn test_notification_channels_and_manual_approval_timeout_validation() {
        let yaml = r#"
name: notify-and-approve
steps:
  - type: manual_approval
    name: prod-gate
    prompt: "Approve release?"
    timeout_secs: 1800
    notify_url: "https://open.feishu.cn/open-apis/bot/v2/hook/abc"
    notify_channel: auto
  - type: notification
    name: send-card
    url: "https://oapi.dingtalk.com/robot/send?access_token=xyz"
    channel: dingtalk
    title: "Deploy Done"
    message: "Version 1.0 live"
    secret: "SEC123"
"#;
        let p = PipelineDef::from_yaml(yaml).unwrap();
        assert!(p.validate().is_ok());

        let zero_approval_timeout = r#"
name: bad-approval
steps:
  - type: manual_approval
    name: gate
    timeout_secs: 0
"#;
        assert!(PipelineDef::from_yaml(zero_approval_timeout).unwrap().validate().is_err());
    }

    #[test]
    fn test_kaniko_build_credential_optional_for_env_inheritance() {
        let yaml = r#"
name: kaniko-inherit
steps:
  - type: kaniko_build
    name: build-app
    dockerfile: Dockerfile
    context: .
    destination: registry.example.com/team/app:latest
"#;
        let p = PipelineDef::from_yaml(yaml).unwrap();
        assert!(p.validate().is_ok());
        assert!(p.referenced_credential_names().is_empty());
    }

    #[test]
    fn test_referenced_image_specs_recurses_control_flow_expands_vars_and_marks_artifacts() {
        let yaml = r#"
name: full-matrix
params:
  - name: TAG
    type: string
    default: v2.1.0
  - name: BRANCH
    type: string
env:
  REG: harbor.corp/team-a
steps:
  - type: shell
    name: default-shell
    script: echo ok
  - type: if
    name: branch-build
    condition: "${DEPLOY_ENV} == \"prod\""
    then_steps:
      - type: kaniko_build
        name: build-api
        dockerfile: Dockerfile
        context: https://git.corp/org/app.git
        destination: ${REG}/api:${TAG}
        credential: harbor-cred
    else_steps:
      - type: shell
        name: alt-shell
        image: ${REG}/tools:1.0
        script: echo alt
  - type: while
    name: wait-loop
    condition: "false"
    steps:
      - type: container_deploy
        name: deploy-static
        image: nginx:alpine
        pull_policy: if_not_present
  - type: for_each
    name: deploy-services
    items: "a,b"
    steps:
      - type: deploy
        name: k8s-rollout
        namespace: prod
        deployment: app
        image_overrides:
          - container: api
            image: ${REG}/api:${TAG}
post:
  always:
    - type: helm_deploy
      name: cleanup-chart
      action: upgrade
      release: app
      namespace: prod
      chart: oci://harbor.corp/charts/app
      version: "1.2.3"
      helm_version: "3.16.4"
      registry_credential: oci-cred
  on_failure:
    - type: container_deploy
      name: notify-runner
      image: busybox:${DYNAMIC_TAG}
"#;
        let p = PipelineDef::from_yaml(yaml).unwrap();
        let specs = p.referenced_image_specs(&PipelineImageDefaults::default());

        assert!(specs.iter().any(|s| {
            s.step_name == "default-shell"
                && s.role == "runtime"
                && s.raw_image == "alpine:3.19"
                && s.is_default_slot
        }));
        assert!(specs.iter().any(|s| {
            s.step_name == "build-api"
                && s.role == "tool_git"
                && s.raw_image == "alpine/git:latest"
                && s.is_default_slot
        }));
        assert!(specs.iter().any(|s| {
            s.step_name == "build-api"
                && s.role == "build_destination"
                && s.raw_image == "harbor.corp/team-a/api:v2.1.0"
                && s.is_build_artifact
                && s.explicit_credential.as_deref() == Some("harbor-cred")
        }));
        assert!(specs.iter().any(|s| {
            s.step_name == "alt-shell"
                && s.raw_image == "harbor.corp/team-a/tools:1.0"
                && !s.is_default_slot
                && !s.is_build_artifact
        }));
        assert!(specs.iter().any(|s| {
            s.step_name == "deploy-static"
                && s.raw_image == "nginx:alpine"
                && !s.is_build_artifact
        }));
        assert!(specs.iter().any(|s| {
            s.step_name == "k8s-rollout"
                && s.raw_image == "harbor.corp/team-a/api:v2.1.0"
                && s.is_build_artifact
        }));
        assert!(specs.iter().any(|s| {
            s.step_name == "cleanup-chart"
                && s.role == "tool_helm"
                && s.raw_image == "alpine/helm:3.16.4"
                && !s.is_default_slot
        }));
        assert!(specs.iter().any(|s| {
            s.step_name == "cleanup-chart"
                && s.role == "oci_chart"
                && s.raw_image == "harbor.corp/charts/app:1.2.3"
                && s.explicit_credential.as_deref() == Some("oci-cred")
        }));
        assert!(specs.iter().any(|s| {
            s.step_name == "notify-runner"
                && s.raw_image == "busybox:${DYNAMIC_TAG}"
                && !s.is_build_artifact
        }));
    }

    #[test]
    fn test_image_build_alias_and_shell_registry_credential_and_strict_flag() {
        let yaml_alias = r#"
name: alias-test
steps:
  - type: image_build
    name: build-img
    dockerfile: Dockerfile
    context: .
    destination: harbor.corp/team/app:v1
  - type: shell
    name: custom-shell
    image: ${BUILD_IMG}
    registry_credential: private-reg
    script: echo ok
env:
  BUILD_IMG: harbor.corp/base/golang:1.22
"#;
        let yaml_legacy = yaml_alias.replace("type: image_build", "type: kaniko_build");
        let p_alias = PipelineDef::from_yaml(yaml_alias).unwrap();
        let p_legacy = PipelineDef::from_yaml(&yaml_legacy).unwrap();
        p_alias.validate().unwrap();
        assert!(!p_alias.strict_image_runtime);
        assert_eq!(p_alias.steps[0].step_type(), "kaniko_build");

        let defaults = PipelineImageDefaults::default();
        assert_eq!(
            p_alias.referenced_image_specs(&defaults),
            p_legacy.referenced_image_specs(&defaults)
        );
        assert_eq!(
            p_alias.referenced_credential_names(),
            vec!["private-reg".to_string()]
        );

        let shell_spec = p_alias
            .referenced_image_specs(&defaults)
            .into_iter()
            .find(|s| s.step_name == "custom-shell")
            .expect("custom-shell spec");
        assert_eq!(shell_spec.raw_image, "harbor.corp/base/golang:1.22");
        assert!(!shell_spec.is_default_slot);
        assert_eq!(
            shell_spec.explicit_credential.as_deref(),
            Some("private-reg")
        );

        let dumped = p_alias.to_yaml().unwrap();
        assert!(!dumped.contains("strict_image_runtime"));

        let yaml_strict = format!("strict_image_runtime: true\n{}", yaml_alias);
        let p_strict = PipelineDef::from_yaml(&yaml_strict).unwrap();
        assert!(p_strict.strict_image_runtime);
    }

    #[test]
    fn test_pipeline_default_image_inheritance_validation_and_executor_defaults() {
        let yaml = r#"
name: default-image-test
default_image: ${BASE_REG}/node:22-alpine
env:
  BASE_REG: harbor.corp/base
steps:
  - type: shell
    name: s1-inherit
    script: node -v
  - type: shell
    name: s2-override
    image: golang:1.22
    script: go version
post:
  always:
    - type: shell
      name: s3-post-inherit
      script: echo done
"#;
        let p = PipelineDef::from_yaml(yaml).unwrap();
        p.validate().unwrap();
        assert_eq!(p.default_image.as_deref(), Some("${BASE_REG}/node:22-alpine"));

        let mut cfg = crate::config::ExecutorConfig::default();
        cfg.default_shell_image = "harbor.corp/base/alpine:3.20".to_string();
        let defaults = PipelineImageDefaults::from(&cfg);
        assert_eq!(defaults.default_shell_image, "harbor.corp/base/alpine:3.20");

        let specs = p.referenced_image_specs(&defaults);
        let s1 = specs.iter().find(|s| s.step_name == "s1-inherit").unwrap();
        assert_eq!(s1.raw_image, "harbor.corp/base/node:22-alpine");
        assert!(!s1.is_default_slot);

        let s2 = specs.iter().find(|s| s.step_name == "s2-override").unwrap();
        assert_eq!(s2.raw_image, "golang:1.22");
        assert!(!s2.is_default_slot);

        let s3 = specs.iter().find(|s| s.step_name == "s3-post-inherit").unwrap();
        assert_eq!(s3.raw_image, "harbor.corp/base/node:22-alpine");
        assert!(!s3.is_default_slot);

        // Blank or injected default_image must fail validate()
        let empty_default = "name: bad\ndefault_image: \"   \"\nsteps:\n  - type: wait\n    name: w\n    duration_secs: 1\n";
        assert!(PipelineDef::from_yaml(empty_default).unwrap().validate().is_err());

        let injected_default = "name: bad\ndefault_image: \"alpine:3.19;rm -rf /\"\nsteps:\n  - type: wait\n    name: w\n    duration_secs: 1\n";
        assert!(PipelineDef::from_yaml(injected_default).unwrap().validate().is_err());
    }

    #[test]
    fn test_shell_credentials_and_universal_cred_refs_collection_and_validation() {
        let yaml = r#"
name: custom-cred-pipeline
env:
  GLOBAL_API_KEY: cred:internal-api.value
steps:
  - type: shell
    name: run-job
    env:
      OSS_SK: cred:oss-prod.sk
    credentials:
      - credential: oss-prod
        env_prefix: OSS_
      - credential: mch-cert
        field: content
        file_env: CERT_PATH
        mount_path: /var/run/secrets/cert.pem
    script: echo ok
  - type: notification
    name: notify
    url: cred:feishu-bot.value
    secret: cred:feishu-sign.value
"#;
        let p = PipelineDef::from_yaml(yaml).unwrap();
        p.validate().unwrap();
        let refs = p.referenced_credential_refs();
        assert!(refs.contains(&CredentialReference {
            credential: "internal-api".into(),
            field: Some("value".into()),
            required_capability: None,
        }));
        assert!(refs.contains(&CredentialReference {
            credential: "oss-prod".into(),
            field: Some("sk".into()),
            required_capability: None,
        }));
        assert!(refs.contains(&CredentialReference {
            credential: "mch-cert".into(),
            field: Some("content".into()),
            required_capability: Some("pipeline_file".into()),
        }));
        assert!(refs.contains(&CredentialReference {
            credential: "feishu-bot".into(),
            field: Some("value".into()),
            required_capability: None,
        }));

        let bad_yaml = r#"
name: bad-mount
steps:
  - type: shell
    name: s
    credentials:
      - credential: cert
        mount_path: ../etc/passwd
    script: echo hi
"#;
        assert!(PipelineDef::from_yaml(bad_yaml).unwrap().validate().is_err());
    }
}
