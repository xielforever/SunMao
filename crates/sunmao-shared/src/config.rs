//! 应用配置模块
//!
//! 支持从 TOML 文件加载配置，并可通过环境变量覆盖。
//! 配置文件查找顺序：
//! 1. 环境变量 `SUNMAO_CONFIG` 指定的路径
//! 2. `config/default.toml`
//! 3. 内置默认值

use serde::Deserialize;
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

    /// 华为云 SWR 配置
    #[serde(default)]
    pub swr: SwrConfig,

    /// 认证配置
    #[serde(default)]
    pub auth: AuthConfig,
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
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
            cors_origins: default_cors_origins(),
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
        }
    }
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

/// 华为云 SWR 配置
#[derive(Debug, Clone, Deserialize)]
pub struct SwrConfig {
    /// SWR 区域
    #[serde(default = "default_swr_region")]
    pub region: String,

    /// SWR 仓库地址
    #[serde(default = "default_swr_registry")]
    pub registry: String,

    /// SWR 组织名
    #[serde(default)]
    pub organization: String,
}

impl Default for SwrConfig {
    fn default() -> Self {
        Self {
            region: default_swr_region(),
            registry: default_swr_registry(),
            organization: String::new(),
        }
    }
}

fn default_swr_region() -> String {
    "cn-east-2".to_string()
}

fn default_swr_registry() -> String {
    "swr.cn-east-2.myhuaweicloud.com".to_string()
}

/// 认证配置
#[derive(Debug, Clone, Deserialize)]
pub struct AuthConfig {
    /// 是否启用认证（开发环境可关闭）
    #[serde(default)]
    pub enabled: bool,

    /// JWT 签名密钥（从环境变量 SUNMAO_JWT_SECRET 读取）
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
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            jwt_secret: default_jwt_secret(),
            token_expiry_secs: default_token_expiry(),
            admin_username: default_admin_username(),
            admin_password: default_admin_password(),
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

impl AppConfig {
    /// 从配置文件和环境变量加载配置
    ///
    /// 优先级：环境变量 > 配置文件 > 默认值
    pub fn load() -> anyhow::Result<Self> {
        // 确定配置文件路径
        let config_path = std::env::var("SUNMAO_CONFIG")
            .unwrap_or_else(|_| "config/default.toml".to_string());

        let config = if Path::new(&config_path).exists() {
            info!("Loading config from: {}", config_path);
            let content = std::fs::read_to_string(&config_path)?;
            toml::from_str(&content)?
        } else {
            info!("Config file not found at {}, using defaults", config_path);
            AppConfig::default()
        };

        // 环境变量覆盖
        let config = Self::apply_env_overrides(config);

        // 打印关键生效配置，便于发现配置段/键名不匹配导致的静默回落
        info!(
            kaniko_image = %config.executor.kaniko_image,
            git_image = %config.executor.git_image,
            build_namespace = %config.executor.build_namespace,
            auth_enabled = config.auth.enabled,
            "Effective config loaded"
        );

        Ok(config)
    }

    /// 应用环境变量覆盖
    fn apply_env_overrides(mut config: Self) -> Self {
        // 数据库 URL 覆盖
        if let Ok(url) = std::env::var("DATABASE_URL") {
            config.database.url = url;
        }

        // 服务器端口覆盖
        if let Ok(port) = std::env::var("PORT") {
            if let Ok(port) = port.parse() {
                config.server.port = port;
            }
        }

        // 服务器主机覆盖
        if let Ok(host) = std::env::var("HOST") {
            config.server.host = host;
        }

        // JWT 密钥覆盖
        if let Ok(secret) = std::env::var("SUNMAO_JWT_SECRET") {
            config.auth.jwt_secret = secret;
        }

        // 启用认证覆盖
        if let Ok(enabled) = std::env::var("SUNMAO_AUTH_ENABLED") {
            config.auth.enabled = enabled == "true" || enabled == "1";
        }

        // 管理员账号覆盖
        if let Ok(username) = std::env::var("SUNMAO_ADMIN_USERNAME") {
            config.auth.admin_username = username;
        }

        // 管理员密码覆盖
        if let Ok(password) = std::env::var("SUNMAO_ADMIN_PASSWORD") {
            config.auth.admin_password = password;
        }

        // Gitee Webhook 密钥覆盖
        if let Ok(secret) = std::env::var("SUNMAO_WEBHOOK_SECRET") {
            config.gitee.webhook_secret = secret;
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
        if crate::crypto::load_encryption_key().is_none() {
            errors.push(
                "未配置有效的 SUNMAO_ENCRYPTION_KEY（64 位 hex），凭证将明文入库；生产模式下拒绝启动".to_string(),
            );
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            server: ServerConfig::default(),
            database: DatabaseConfig::default(),
            executor: ExecutorConfig::default(),
            gitee: GiteeConfig::default(),
            swr: SwrConfig::default(),
            auth: AuthConfig::default(),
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
}
