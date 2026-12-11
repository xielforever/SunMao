//! 应用配置模块
//!
//! 支持从 TOML 文件加载配置，并可通过环境变量覆盖。
//! 配置文件查找顺序：
//! 1. 环境变量 `SUNMAO_CONFIG` 指定的路径
//! 2. `config/default.toml`
//! 3. 内置默认值

use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use tracing::info;

/// 应用主配置
#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    /// HTTP 服务器配置
    #[serde(default)]
    pub server: ServerConfig,

    /// 数据库配置
    #[serde(default)]
    pub database: DatabaseConfig,

    /// 执行器配置
    #[serde(default)]
    pub executor: ExecutorConfig,

    /// Gitee 集成配置
    #[serde(default)]
    pub gitee: GiteeConfig,

    /// GitHub 集成配置
    #[serde(default)]
    pub github: GithubConfig,

    /// GitLab 集成配置
    #[serde(default)]
    pub gitlab: GitlabConfig,

    /// 认证配置
    #[serde(default)]
    pub auth: AuthConfig,

    /// Nacos 配置中心与服务注册配置
    #[serde(default)]
    pub nacos: NacosConfig,
}

/// HTTP 服务器配置
#[derive(Debug, Clone, Deserialize)]
pub struct ServerConfig {
    /// 监听地址
    #[serde(default = "default_host")]
    pub host: String,

    /// 监听端口
    #[serde(default = "default_port")]
    pub port: u16,

    /// CORS 允许的源
    #[serde(default = "default_cors_origins")]
    pub cors_origins: Vec<String>,

    /// 外部可访问的控制台基础 URL（用于 Commit Status target_url，如 https://ci.example.com）
    #[serde(default)]
    pub public_url: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
            cors_origins: default_cors_origins(),
            public_url: String::new(),
        }
    }
}

fn default_host() -> String {
    "0.0.0.0".to_string()
}

fn default_port() -> u16 {
    8080
}

fn default_cors_origins() -> Vec<String> {
    vec!["http://localhost:5173".to_string()]
}

/// 数据库配置
#[derive(Debug, Clone, Deserialize)]
pub struct DatabaseConfig {
    /// PostgreSQL 连接 URL
    #[serde(default = "default_database_url")]
    pub url: String,

    /// 最大连接数
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,

    /// 最小连接数
    #[serde(default = "default_min_connections")]
    pub min_connections: u32,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: default_database_url(),
            max_connections: default_max_connections(),
            min_connections: default_min_connections(),
        }
    }
}

fn default_database_url() -> String {
    "postgres://sunmao:sunmao@localhost:5432/sunmao".to_string()
}

fn default_max_connections() -> u32 {
    10
}

fn default_min_connections() -> u32 {
    2
}

/// 执行器配置
#[derive(Debug, Clone, Deserialize)]
pub struct ExecutorConfig {
    /// 构建工作目录
    #[serde(default = "default_work_dir")]
    pub work_dir: String,

    /// Kaniko 镜像地址
    #[serde(default = "default_kaniko_image")]
    pub kaniko_image: String,

    /// Git 镜像地址（用于 initContainer clone）
    #[serde(default = "default_git_image")]
    pub git_image: String,

    /// 构建命名空间
    #[serde(default = "default_build_namespace")]
    pub build_namespace: String,

    /// 最大并行构建数
    #[serde(default = "default_max_concurrent")]
    pub max_concurrent: usize,

    /// 事件总线容量
    #[serde(default = "default_event_bus_capacity")]
    pub event_bus_capacity: usize,

    /// 部署超时秒数
    #[serde(default = "default_deploy_timeout")]
    pub deploy_timeout_secs: u64,

    /// 步骤 Pod 拉取私有镜像时使用的 Secret。留空表示不挂载。
    #[serde(default)]
    pub image_pull_secret: String,

    /// 默认 Helm 执行镜像（未指定 helm_image / helm_version 时使用，支持 Nacos 热更新）
    #[serde(default = "default_helm_image")]
    pub helm_image: String,

    /// 多版本 Helm 镜像映射表（如 "3.14" -> ".../alpine-helm:3.14.4"，支持 Nacos 热更新）
    #[serde(default)]
    pub helm_images: HashMap<String, String>,

    /// 默认 Shell 执行镜像（当步骤、流水线和环境均未指定时回退，支持 Nacos 热更新）
    #[serde(default = "default_shell_image")]
    pub default_shell_image: String,

    /// Host 档遇到显式 shell.image 时是否严格拦截（默认 false：仅打印告警并继续）
    #[serde(default)]
    pub strict_image_runtime: bool,
}

/// 平台工具链基线覆盖（存储于 `platform_settings` 表 `toolchain_baseline`，由 UI 热更新管理）
#[derive(Debug, Clone, Default, serde::Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolchainBaseline {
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

impl ExecutorConfig {
    /// 结合数据库工具链基线合并生成当前生效的执行器配置（Map 字段按 Key 累加覆盖）。
    pub fn apply_toolchain_baseline(&self, baseline: &ToolchainBaseline) -> Self {
        let mut merged = self.clone();
        if let Some(ns) = baseline.build_namespace.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            merged.build_namespace = ns.to_string();
        }
        if let Some(ips) = baseline.image_pull_secret.as_deref() {
            merged.image_pull_secret = ips.trim().to_string();
        }
        if let Some(img) = baseline.git_image.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            merged.git_image = img.to_string();
        }
        if let Some(img) = baseline.kaniko_image.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            merged.kaniko_image = img.to_string();
        }
        if let Some(img) = baseline.helm_image.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            merged.helm_image = img.to_string();
        }
        for (k, v) in &baseline.helm_images {
            let kt = k.trim();
            let vt = v.trim();
            if !kt.is_empty() && !vt.is_empty() {
                merged.helm_images.insert(kt.to_string(), vt.to_string());
            }
        }
        if let Some(img) = baseline.default_shell_image.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            merged.default_shell_image = img.to_string();
        }
        if let Some(strict) = baseline.strict_image_runtime {
            merged.strict_image_runtime = strict;
        }
        merged
    }

    /// 按优先级解析 Helm 执行容器镜像：
    /// 1. 步骤显式指定的 `helm_image`
    /// 2. 步骤指定的 `helm_version`：先查 `helm_images` 精确匹配，再查前缀匹配（如 "3.14" -> "3.14.4"），
    ///    若未命中映射则沿用 `self.helm_image` 的镜像仓库前缀并替换 tag 为该版本号
    /// 3. 默认 `self.helm_image`
    pub fn resolve_helm_image(
        &self,
        helm_image: Option<&str>,
        helm_version: Option<&str>,
    ) -> String {
        crate::pipeline::resolve_helm_image_with_map(
            &self.helm_image,
            &self.helm_images,
            helm_image,
            helm_version,
        )
    }
}

impl Default for ExecutorConfig {
    fn default() -> Self {
        Self {
            work_dir: default_work_dir(),
            kaniko_image: default_kaniko_image(),
            git_image: default_git_image(),
            build_namespace: default_build_namespace(),
            max_concurrent: default_max_concurrent(),
            event_bus_capacity: default_event_bus_capacity(),
            deploy_timeout_secs: default_deploy_timeout(),
            image_pull_secret: String::new(),
            helm_image: default_helm_image(),
            helm_images: HashMap::new(),
            default_shell_image: default_shell_image(),
            strict_image_runtime: false,
        }
    }
}

fn default_shell_image() -> String {
    "alpine:3.19".to_string()
}

fn default_helm_image() -> String {
    "alpine/helm:3.17.3".to_string()
}

fn default_work_dir() -> String {
    "/tmp/sunmao-builds".to_string()
}

fn default_kaniko_image() -> String {
    "gcr.io/kaniko-project/executor:v1.23.2".to_string()
}

fn default_git_image() -> String {
    "alpine/git:latest".to_string()
}

fn default_build_namespace() -> String {
    "sunmao-builds".to_string()
}

fn default_max_concurrent() -> usize {
    3
}

fn default_event_bus_capacity() -> usize {
    2048
}

fn default_deploy_timeout() -> u64 {
    180
}

/// Gitee 集成配置
#[derive(Debug, Clone, Deserialize)]
pub struct GiteeConfig {
    /// Gitee API 基础地址
    #[serde(default = "default_gitee_api_base")]
    pub api_base: String,

    /// Webhook 验证密钥
    #[serde(default)]
    pub webhook_secret: String,
}

impl Default for GiteeConfig {
    fn default() -> Self {
        Self {
            api_base: default_gitee_api_base(),
            webhook_secret: String::new(),
        }
    }
}

fn default_gitee_api_base() -> String {
    "https://gitee.com/api/v5".to_string()
}

/// GitHub 集成配置
#[derive(Debug, Clone, Default, Deserialize)]
pub struct GithubConfig {
    /// Webhook HMAC-SHA256 验证密钥（留空时回退复用 gitee.webhook_secret）
    #[serde(default)]
    pub webhook_secret: String,
}

/// GitLab 集成配置
#[derive(Debug, Clone, Default, Deserialize)]
pub struct GitlabConfig {
    /// Webhook `X-Gitlab-Token` 验证密钥（留空时回退复用 gitee.webhook_secret）
    #[serde(default)]
    pub webhook_secret: String,
}

/// 认证配置
#[derive(Debug, Clone, Deserialize)]
pub struct AuthConfig {
    /// 是否启用认证（开发环境可关闭）
    #[serde(default)]
    pub enabled: bool,

    /// JWT 签名密钥（可在 Nacos 中配置，或由环境变量 SUNMAO_JWT_SECRET 覆盖）
    #[serde(default = "default_jwt_secret")]
    pub jwt_secret: String,

    /// Token 过期时间（秒）
    #[serde(default = "default_token_expiry")]
    pub token_expiry_secs: u64,

    /// 管理员用户名
    #[serde(default = "default_admin_username")]
    pub admin_username: String,

    /// 管理员密码
    #[serde(default = "default_admin_password")]
    pub admin_password: String,

    /// 凭证 AES-256-GCM 加密密钥（64 字符 hex；支持在 Nacos 中配置，或由 SUNMAO_ENCRYPTION_KEY 覆盖）
    #[serde(default)]
    pub encryption_key: String,
}

impl AuthConfig {
    /// 解析当前配置中的凭证加密密钥；若配置字段为空则回退读取环境变量 `SUNMAO_ENCRYPTION_KEY`。
    pub fn resolved_encryption_key(&self) -> Option<[u8; 32]> {
        if !self.encryption_key.trim().is_empty() {
            return crate::crypto::parse_encryption_key(&self.encryption_key);
        }
        std::env::var("SUNMAO_ENCRYPTION_KEY")
            .ok()
            .and_then(|v| crate::crypto::parse_encryption_key(&v))
    }
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            jwt_secret: default_jwt_secret(),
            token_expiry_secs: default_token_expiry(),
            admin_username: default_admin_username(),
            admin_password: default_admin_password(),
            encryption_key: String::new(),
        }
    }
}

fn default_jwt_secret() -> String {
    "sunmao-dev-secret-change-in-production".to_string()
}

fn default_token_expiry() -> u64 {
    86400
}

fn default_admin_username() -> String {
    "admin".to_string()
}

fn default_admin_password() -> String {
    "admin123".to_string()
}

/// Nacos 3 配置中心与服务注册配置
#[derive(Debug, Clone, Deserialize)]
pub struct NacosConfig {
    /// 是否启用 Nacos 对接
    #[serde(default)]
    pub enabled: bool,

    /// Nacos HTTP 地址（host:port，默认 8848；gRPC 自动使用 +1000 端口或由 grpc_port 覆盖）
    #[serde(default = "default_nacos_server_addr")]
    pub server_addr: String,

    /// 可选 gRPC 端口覆盖（留空时由 SDK 默认按 server_addr 端口 + 1000 计算，即 9848）
    #[serde(default)]
    pub grpc_port: Option<u16>,

    /// Nacos 命名空间 ID（"public" 对应空字符串 ""）
    #[serde(default)]
    pub namespace: String,

    /// Nacos 用户名（推荐通过 NACOS_USERNAME 注入）
    #[serde(default)]
    pub username: String,

    /// Nacos 密码（推荐通过 NACOS_PASSWORD 注入）
    #[serde(default)]
    pub password: String,

    /// 配置中心 Data ID
    #[serde(default = "default_nacos_data_id")]
    pub data_id: String,

    /// 配置/服务所属 Group
    #[serde(default = "default_nacos_group")]
    pub group: String,

    /// 服务注册名
    #[serde(default = "default_nacos_service_name")]
    pub service_name: String,

    /// 是否启用配置中心拉取/监听（nacos.enabled=true 时默认开启）
    #[serde(default = "default_true")]
    pub config_enabled: bool,

    /// 是否启用服务注册（nacos.enabled=true 时默认开启）
    #[serde(default = "default_true")]
    pub register_enabled: bool,

    /// 拉取远程配置失败时是否阻止启动（false 时记录警告并回退本地配置）
    #[serde(default)]
    pub fail_fast: bool,
}

impl Default for NacosConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_addr: default_nacos_server_addr(),
            grpc_port: None,
            namespace: String::new(),
            username: String::new(),
            password: String::new(),
            data_id: default_nacos_data_id(),
            group: default_nacos_group(),
            service_name: default_nacos_service_name(),
            config_enabled: true,
            register_enabled: true,
            fail_fast: false,
        }
    }
}

fn default_nacos_server_addr() -> String {
    "127.0.0.1:8848".to_string()
}

fn default_nacos_data_id() -> String {
    "sunmao.toml".to_string()
}

fn default_nacos_group() -> String {
    "DEFAULT_GROUP".to_string()
}

fn default_nacos_service_name() -> String {
    "sunmao-server".to_string()
}

fn default_true() -> bool {
    true
}

impl AppConfig {
    /// 从配置文件和环境变量加载配置
    ///
    /// 优先级：环境变量 > 配置文件 > 默认值
    pub fn load() -> anyhow::Result<Self> {
        let base_table = Self::load_local_toml_table()?;
        let config: AppConfig = toml::Value::Table(base_table).try_into()?;

        // 环境变量覆盖
        let config = Self::apply_env_overrides(config);

        // 打印关键生效配置，便于发现配置段/键名不匹配导致的静默回落
        info!(
            kaniko_image = %config.executor.kaniko_image,
            git_image = %config.executor.git_image,
            build_namespace = %config.executor.build_namespace,
            auth_enabled = config.auth.enabled,
            nacos_enabled = config.nacos.enabled,
            "Effective config loaded"
        );

        Ok(config)
    }

    /// 将 Nacos 远程配置内容按格式（TOML / YAML / JSON）合并到本地配置之上，并重新应用环境变量覆盖。
    ///
    /// `[nacos]` 属于本地 bootstrap 配置，远端配置中的 `[nacos]` 段会被显式忽略，避免反向覆盖连接配置。
    /// 最终优先级：环境变量 > Nacos 远程配置（不含 `[nacos]`） > 本地配置文件 > 默认值
    pub fn load_with_remote_override(remote_content: &str, data_id: &str) -> anyhow::Result<Self> {
        let mut base_table = Self::load_local_toml_table()?;
        let mut remote_value = Self::parse_remote_config_value(remote_content, data_id)?;
        if let Some(remote_table) = remote_value.as_table_mut() {
            if remote_table.remove("nacos").is_some() {
                tracing::debug!(
                    data_id = %data_id,
                    "Ignoring [nacos] section in remote Nacos config (bootstrap-only)"
                );
            }
            Self::deep_merge_toml_tables(&mut base_table, remote_table);
        } else {
            anyhow::bail!("Nacos 远程配置根节点必须为对象/表结构");
        }
        let config: AppConfig = toml::Value::Table(base_table).try_into()?;
        Ok(Self::apply_env_overrides(config))
    }

    fn load_local_toml_table() -> anyhow::Result<toml::map::Map<String, toml::Value>> {
        let config_path = std::env::var("SUNMAO_CONFIG")
            .unwrap_or_else(|_| "config/default.toml".to_string());

        if Path::new(&config_path).exists() {
            info!("Loading config from: {}", config_path);
            let content = std::fs::read_to_string(&config_path)?;
            let table: toml::map::Map<String, toml::Value> = toml::from_str(&content)?;
            Ok(table)
        } else {
            info!("Config file not found at {}, using defaults", config_path);
            Ok(toml::map::Map::new())
        }
    }

    fn parse_remote_config_value(content: &str, data_id: &str) -> anyhow::Result<toml::Value> {
        if content.trim().is_empty() {
            anyhow::bail!("Nacos 远程配置内容为空");
        }
        let lower = data_id.to_ascii_lowercase();
        if lower.ends_with(".yaml") || lower.ends_with(".yml") {
            let json_val: serde_json::Value = serde_yaml::from_str(content)?;
            Ok(toml::Value::try_from(json_val)?)
        } else if lower.ends_with(".json") {
            let json_val: serde_json::Value = serde_json::from_str(content)?;
            Ok(toml::Value::try_from(json_val)?)
        } else {
            Ok(toml::from_str(content)?)
        }
    }

    fn deep_merge_toml_tables(
        base: &mut toml::map::Map<String, toml::Value>,
        overlay: &toml::map::Map<String, toml::Value>,
    ) {
        for (k, v) in overlay {
            match (base.get_mut(k), v) {
                (Some(toml::Value::Table(base_sub)), toml::Value::Table(overlay_sub)) => {
                    Self::deep_merge_toml_tables(base_sub, overlay_sub);
                }
                _ => {
                    base.insert(k.clone(), v.clone());
                }
            }
        }
    }

    /// 应用环境变量覆盖
    pub fn apply_env_overrides(mut config: Self) -> Self {
        // 数据库 URL 覆盖
        if let Ok(url) = std::env::var("DATABASE_URL") {
            if !url.trim().is_empty() {
                config.database.url = url;
            }
        }

        // 服务器端口覆盖
        if let Ok(port) = std::env::var("PORT") {
            if let Ok(port) = port.parse() {
                config.server.port = port;
            }
        }

        // 服务器主机覆盖
        if let Ok(host) = std::env::var("HOST") {
            if !host.trim().is_empty() {
                config.server.host = host;
            }
        }

        // JWT 密钥覆盖
        if let Ok(secret) = std::env::var("SUNMAO_JWT_SECRET") {
            if !secret.trim().is_empty() {
                config.auth.jwt_secret = secret;
            }
        }

        // 启用认证覆盖
        if let Ok(enabled) = std::env::var("SUNMAO_AUTH_ENABLED") {
            config.auth.enabled = enabled == "true" || enabled == "1";
        }

        // 管理员账号覆盖
        if let Ok(username) = std::env::var("SUNMAO_ADMIN_USERNAME") {
            if !username.trim().is_empty() {
                config.auth.admin_username = username;
            }
        }

        // 管理员密码覆盖
        if let Ok(password) = std::env::var("SUNMAO_ADMIN_PASSWORD") {
            if !password.trim().is_empty() {
                config.auth.admin_password = password;
            }
        }

        // 凭证加密密钥覆盖
        if let Ok(key) = std::env::var("SUNMAO_ENCRYPTION_KEY") {
            if !key.trim().is_empty() {
                config.auth.encryption_key = key.trim().to_string();
            }
        }

        // Gitee Webhook 密钥覆盖
        if let Ok(secret) = std::env::var("SUNMAO_WEBHOOK_SECRET") {
            config.gitee.webhook_secret = secret;
        }
        if let Ok(secret) = std::env::var("SUNMAO_GITHUB_WEBHOOK_SECRET") {
            config.github.webhook_secret = secret;
        }
        if let Ok(secret) = std::env::var("SUNMAO_GITLAB_WEBHOOK_SECRET") {
            config.gitlab.webhook_secret = secret;
        }
        if let Ok(url) = std::env::var("SUNMAO_PUBLIC_URL") {
            if !url.trim().is_empty() {
                config.server.public_url = url.trim().to_string();
            }
        }

        // Nacos 覆盖
        if let Ok(enabled) = std::env::var("NACOS_ENABLED") {
            config.nacos.enabled = enabled == "true" || enabled == "1";
        }
        if let Ok(addr) = std::env::var("NACOS_SERVER_ADDR") {
            if !addr.trim().is_empty() {
                config.nacos.server_addr = addr;
            }
        }
        if let Ok(grpc_port) = std::env::var("NACOS_GRPC_PORT") {
            if let Ok(port) = grpc_port.parse() {
                config.nacos.grpc_port = Some(port);
            }
        }
        if let Ok(ns) = std::env::var("NACOS_NAMESPACE") {
            config.nacos.namespace = ns;
        }
        if let Ok(group) = std::env::var("NACOS_GROUP") {
            if !group.trim().is_empty() {
                config.nacos.group = group;
            }
        }
        if let Ok(data_id) = std::env::var("NACOS_DATA_ID") {
            if !data_id.trim().is_empty() {
                config.nacos.data_id = data_id;
            }
        }
        if let Ok(svc) = std::env::var("NACOS_SERVICE_NAME") {
            if !svc.trim().is_empty() {
                config.nacos.service_name = svc;
            }
        }
        if let Ok(user) = std::env::var("NACOS_USERNAME").or_else(|_| std::env::var("NACOS_CLIENT_USERNAME")) {
            if !user.trim().is_empty() {
                config.nacos.username = user;
            }
        }
        if let Ok(pass) = std::env::var("NACOS_PASSWORD").or_else(|_| std::env::var("NACOS_CLIENT_PASSWORD")) {
            if !pass.trim().is_empty() {
                config.nacos.password = pass;
            }
        }
        if let Ok(cfg_en) = std::env::var("NACOS_CONFIG_ENABLED") {
            config.nacos.config_enabled = cfg_en == "true" || cfg_en == "1";
        }
        if let Ok(reg_en) = std::env::var("NACOS_REGISTER_ENABLED") {
            config.nacos.register_enabled = reg_en == "true" || reg_en == "1";
        }
        if let Ok(ff) = std::env::var("NACOS_FAIL_FAST") {
            config.nacos.fail_fast = ff == "true" || ff == "1";
        }

        config
    }

    /// 获取服务器监听地址
    pub fn listen_addr(&self) -> String {
        format!("{}:{}", self.server.host, self.server.port)
    }

    /// 生产安全校验（fail-fast）
    ///
    /// 仅当 `auth.enabled = true`（视为生产模式）时收紧检查，开发模式保持宽松：
    /// - JWT 密钥不得为内置默认值；
    /// - 管理员口令不得为内置默认值；
    /// - 必须配置有效的凭证加密密钥（`SUNMAO_ENCRYPTION_KEY`），
    ///   否则凭证会以明文入库（P0-2）。
    ///
    /// 校验失败返回错误字符串列表，由调用方在启动时拒绝启动。
    pub fn validate_production_security(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        // 开发模式（auth 未启用）不做强制收紧
        if !self.auth.enabled {
            return Ok(());
        }

        if self.auth.jwt_secret == default_jwt_secret() || self.auth.jwt_secret.trim().is_empty() {
            errors.push(
                "auth.jwt_secret 仍为默认/空值，请通过环境变量 SUNMAO_JWT_SECRET 设置强随机密钥".to_string(),
            );
        }
        if self.auth.jwt_secret.len() < 16 && self.auth.jwt_secret != default_jwt_secret() {
            errors.push("auth.jwt_secret 过短（建议 >= 32 字符）".to_string());
        }
        if self.auth.admin_password == default_admin_password() {
            errors.push(
                "auth.admin_password 仍为默认值 'admin123'，请通过 SUNMAO_ADMIN_PASSWORD 设置".to_string(),
            );
        }
        // P0-2：生产模式必须启用凭证加密，否则凭证明文入库
        if self.auth.resolved_encryption_key().is_none() {
            errors.push(
                "未配置有效的凭证加密密钥（64 位 hex，请通过 Nacos auth.encryption_key 或环境变量 SUNMAO_ENCRYPTION_KEY 配置），生产模式下拒绝启动".to_string(),
            );
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// 对比两份配置中需要重启进程才能生效的静态基础设施字段
    pub fn diff_static_fields(&self, other: &Self) -> Vec<&'static str> {
        let mut changed = Vec::new();
        if self.server.host != other.server.host {
            changed.push("server.host");
        }
        if self.server.port != other.server.port {
            changed.push("server.port");
        }
        if self.database.url != other.database.url {
            changed.push("database.url");
        }
        if self.database.max_connections != other.database.max_connections {
            changed.push("database.max_connections");
        }
        if self.database.min_connections != other.database.min_connections {
            changed.push("database.min_connections");
        }
        if self.executor.event_bus_capacity != other.executor.event_bus_capacity {
            changed.push("executor.event_bus_capacity");
        }
        if self.nacos.server_addr != other.nacos.server_addr {
            changed.push("nacos.server_addr");
        }
        if self.nacos.grpc_port != other.nacos.grpc_port {
            changed.push("nacos.grpc_port");
        }
        if self.nacos.namespace != other.nacos.namespace {
            changed.push("nacos.namespace");
        }
        if self.nacos.group != other.nacos.group {
            changed.push("nacos.group");
        }
        if self.nacos.data_id != other.nacos.data_id {
            changed.push("nacos.data_id");
        }
        if self.nacos.service_name != other.nacos.service_name {
            changed.push("nacos.service_name");
        }
        changed
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            server: ServerConfig::default(),
            database: DatabaseConfig::default(),
            executor: ExecutorConfig::default(),
            gitee: GiteeConfig::default(),
            github: GithubConfig::default(),
            gitlab: GitlabConfig::default(),
            auth: AuthConfig::default(),
            nacos: NacosConfig::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = AppConfig::default();
        assert_eq!(config.server.host, "0.0.0.0");
        assert_eq!(config.server.port, 8080);
        assert_eq!(config.listen_addr(), "0.0.0.0:8080");
    }

    #[test]
    fn test_config_from_toml() {
        let toml_str = r#"
[server]
host = "127.0.0.1"
port = 3000

[database]
url = "postgres://user:pass@db:5432/mydb"
"#;
        let config: AppConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.server.host, "127.0.0.1");
        assert_eq!(config.server.port, 3000);
        assert_eq!(config.database.url, "postgres://user:pass@db:5432/mydb");
        // 其他字段使用默认值
        assert_eq!(config.executor.max_concurrent, 3);
    }

    /// 开发模式（auth.enabled=false）跳过所有生产校验，
    /// 便于本地开发不配置 SUNMAO_JWT_SECRET / SUNMAO_ENCRYPTION_KEY。
    #[test]
    fn test_validate_production_security_skip_in_dev() {
        let config = AppConfig::default();
        assert!(!config.auth.enabled);
        assert!(config.validate_production_security().is_ok());
    }

    /// 生产模式 + 默认 jwt_secret + 默认 admin_password + 无加密密钥 → 拒绝启动
    #[test]
    fn test_validate_production_security_fails_on_defaults() {
        let mut config = AppConfig::default();
        config.auth.enabled = true;
        // 故意不覆盖默认值
        assert!(config.validate_production_security().is_err());
    }

    /// 生产模式 + 自定义 jwt/admin + 设置加密密钥 → 校验通过
    #[test]
    fn test_validate_production_security_passes_with_env() {
        let mut config = AppConfig::default();
        config.auth.enabled = true;
        config.auth.jwt_secret = "a-strong-random-secret-with-32-chars".to_string();
        config.auth.admin_password = "S3cret!Admin#Pwd".to_string();
        // 64 字符 hex（32 字节）
        std::env::set_var(
            "SUNMAO_ENCRYPTION_KEY",
            "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        );
        let res = config.validate_production_security();
        std::env::remove_var("SUNMAO_ENCRYPTION_KEY");
        assert!(res.is_ok(), "expected ok, got {:?}", res);
    }

    #[test]
    fn test_remote_nacos_toml_and_yaml_merge_ignores_remote_nacos_section() {
        let local_baseline = AppConfig::load().unwrap();
        let remote_toml = r#"
[database]
url = "postgres://sunmao:secret@infra-core-postgres-headless.infra.svc.cluster.local:5432/sunmao?sslmode=disable"
max_connections = 20

[nacos]
enabled = true
server_addr = "evil.invalid:8848"
namespace = "other-ns"
"#;
        let cfg = AppConfig::load_with_remote_override(remote_toml, "sunmao.toml").unwrap();
        assert_eq!(cfg.database.max_connections, 20);
        assert!(cfg.database.url.contains("infra-core-postgres-headless.infra.svc.cluster.local"));
        // 远端 [nacos] 段被忽略，保持本地 bootstrap 值
        assert_eq!(cfg.nacos.enabled, local_baseline.nacos.enabled);
        assert_eq!(cfg.nacos.server_addr, local_baseline.nacos.server_addr);
        assert_eq!(cfg.nacos.namespace, local_baseline.nacos.namespace);

        let remote_yaml = r#"
database:
  max_connections: 30
executor:
  helm_image: "custom.registry/helm:3.17.3"
nacos:
  service_name: overridden-should-be-ignored
"#;
        let cfg_yaml = AppConfig::load_with_remote_override(remote_yaml, "sunmao.yaml").unwrap();
        assert_eq!(cfg_yaml.database.max_connections, 30);
        assert_eq!(cfg_yaml.executor.helm_image, "custom.registry/helm:3.17.3");
        assert_eq!(cfg_yaml.nacos.service_name, local_baseline.nacos.service_name);
    }

    #[test]
    fn test_nacos_full_managed_production_security_without_env() {
        let remote_toml = r#"
[database]
url = "postgres://sunmao:strongpass@infra-core-postgres-headless.infra.svc.cluster.local:5432/sunmao?sslmode=disable"

[auth]
enabled = true
jwt_secret = "nacos-managed-jwt-secret-with-more-than-32-chars"
admin_username = "admin"
admin_password = "Nacos#StrongPassword2026"
encryption_key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
"#;
        let cfg = AppConfig::load_with_remote_override(remote_toml, "sunmao.toml").unwrap();
        assert!(cfg.validate_production_security().is_ok());
        assert!(cfg.auth.resolved_encryption_key().is_some());
    }

    #[test]
    fn test_remote_nacos_empty_content_rejected() {
        assert!(AppConfig::load_with_remote_override("   \n ", "sunmao.toml").is_err());
    }

    #[test]
    fn test_diff_static_fields() {
        let base = AppConfig::default();
        let mut hot = base.clone();
        hot.executor.max_concurrent = 8;
        hot.executor.kaniko_image = "swr.example/kaniko:v2".to_string();
        hot.auth.jwt_secret = "new-jwt-secret-that-is-very-strong-123456".to_string();
        hot.auth.encryption_key =
            "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".to_string();
        hot.server.cors_origins = vec!["https://sunmao.example.com".to_string()];
        assert!(base.diff_static_fields(&hot).is_empty());

        let mut static_changed = base.clone();
        static_changed.server.port = 9090;
        static_changed.database.url = "postgres://u:p@pg17:5432/sunmao".to_string();
        assert_eq!(
            base.diff_static_fields(&static_changed),
            vec!["server.port", "database.url"]
        );
    }

    #[test]
    fn test_resolve_helm_image_multi_version() {
        let mut exec = ExecutorConfig::default();
        exec.helm_image = "swr.cn-east-2.myhuaweicloud.com/dx_x2era/alpine-helm:3.17.3".to_string();
        exec.helm_images.insert(
            "3.14".to_string(),
            "swr.cn-east-2.myhuaweicloud.com/dx_x2era/alpine-helm:3.14.4".to_string(),
        );
        exec.helm_images.insert(
            "3.17".to_string(),
            "swr.cn-east-2.myhuaweicloud.com/dx_x2era/alpine-helm:3.17.3".to_string(),
        );

        // 1. 显式 helm_image 优先
        assert_eq!(
            exec.resolve_helm_image(Some("custom/helm:3.15.0"), Some("3.14")),
            "custom/helm:3.15.0"
        );
        // 2. 映射表精确命中
        assert_eq!(
            exec.resolve_helm_image(None, Some("3.14")),
            "swr.cn-east-2.myhuaweicloud.com/dx_x2era/alpine-helm:3.14.4"
        );
        // 3. 未在映射表时沿用默认仓库前缀并替换 tag
        assert_eq!(
            exec.resolve_helm_image(None, Some("3.16.4")),
            "swr.cn-east-2.myhuaweicloud.com/dx_x2era/alpine-helm:3.16.4"
        );
        // 4. 均未指定时回退默认 helm_image
        assert_eq!(
            exec.resolve_helm_image(None, None),
            "swr.cn-east-2.myhuaweicloud.com/dx_x2era/alpine-helm:3.17.3"
        );
    }
}
