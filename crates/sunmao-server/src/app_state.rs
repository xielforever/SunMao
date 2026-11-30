//! 应用共享状态
//!
//! 包含所有在 handler 之间共享的资源，通过 Axum 的 State 提取器访问。
//! 支持 Nacos 运行期配置原子热更新（含安全校验与失败回滚保护）。

use chrono::Utc;
use serde::Serialize;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, RwLock as StdRwLock};
use sunmao_engine::event::EventBus;
use sunmao_shared::AppConfig;
use tokio::sync::{watch, RwLock};
use tracing::{error, info, warn};
use uuid::Uuid;

/// 线程安全、支持原子替换的共享配置句柄
pub type SharedConfig = Arc<StdRwLock<Arc<AppConfig>>>;

/// 运行期配置状态快照（仅暴露脱敏元数据，用于 `/readyz` 与排障观测）
#[derive(Debug, Clone, Serialize)]
pub struct ConfigRuntimeStatus {
    pub source: String,
    pub nacos_enabled: bool,
    pub nacos_namespace: Option<String>,
    pub nacos_group: Option<String>,
    pub nacos_data_id: Option<String>,
    pub md5: Option<String>,
    pub reload_count: u64,
    pub last_reloaded_at: Option<String>,
    pub last_reload_error: Option<String>,
    pub pending_restart_fields: Vec<String>,
}

/// 热更新结果摘要
#[derive(Debug, Clone)]
pub struct ConfigReloadResult {
    pub reload_count: u64,
    pub pending_restart_fields: Vec<String>,
}

/// 运行期配置管理器（封装快照读取、原子热更新与状态观测）
#[derive(Clone)]
pub struct ConfigManager {
    bootstrap: Arc<AppConfig>,
    current: SharedConfig,
    status: Arc<StdRwLock<ConfigRuntimeStatus>>,
}

impl ConfigManager {
    pub fn new(initial: AppConfig) -> Self {
        let initial_arc = Arc::new(initial);
        sunmao_shared::crypto::set_runtime_encryption_key(
            initial_arc.auth.resolved_encryption_key(),
        );

        let nacos_enabled = initial_arc.nacos.enabled;
        let status = ConfigRuntimeStatus {
            source: "local".to_string(),
            nacos_enabled,
            nacos_namespace: nacos_enabled.then(|| initial_arc.nacos.namespace.clone()),
            nacos_group: nacos_enabled.then(|| initial_arc.nacos.group.clone()),
            nacos_data_id: nacos_enabled.then(|| initial_arc.nacos.data_id.clone()),
            md5: None,
            reload_count: 0,
            last_reloaded_at: None,
            last_reload_error: None,
            pending_restart_fields: Vec::new(),
        };

        Self {
            bootstrap: initial_arc.clone(),
            current: Arc::new(StdRwLock::new(initial_arc)),
            status: Arc::new(StdRwLock::new(status)),
        }
    }

    /// 标记启动时已成功加载 Nacos 初始配置
    pub fn mark_initial_nacos_loaded(&self, md5: String) {
        if let Ok(mut guard) = self.status.write() {
            guard.source = "nacos".to_string();
            guard.md5 = (!md5.is_empty()).then_some(md5);
            guard.last_reload_error = None;
        }
    }

    /// 读取当前生效配置快照（仅短暂持有读锁并克隆 Arc）
    pub fn current(&self) -> Arc<AppConfig> {
        self.current
            .read()
            .expect("config read lock poisoned")
            .clone()
    }

    /// 返回底层共享句柄（供 BuildWorker / CORS predicate 等同步读取）
    pub fn shared(&self) -> SharedConfig {
        self.current.clone()
    }

    /// 读取脱敏配置运行状态
    pub fn status(&self) -> ConfigRuntimeStatus {
        self.status
            .read()
            .expect("config status read lock poisoned")
            .clone()
    }

    /// 应用来自 Nacos 的新配置：先解析合并与生产安全校验，通过后原子切换；失败则保留旧配置。
    pub fn apply_remote_update(
        &self,
        remote_content: &str,
        data_id: &str,
        md5: Option<String>,
    ) -> anyhow::Result<ConfigReloadResult> {
        let merged = match AppConfig::load_with_remote_override(remote_content, data_id) {
            Ok(cfg) => cfg,
            Err(err) => {
                self.record_reload_error(format!("parse failed: {}", err));
                return Err(err);
            }
        };

        if let Err(errors) = merged.validate_production_security() {
            let summary = errors.join("; ");
            self.record_reload_error(format!("security validation failed: {}", summary));
            anyhow::bail!("热更新生产安全校验失败: {}", summary);
        }

        let pending_restart_fields: Vec<String> = self
            .bootstrap
            .diff_static_fields(&merged)
            .into_iter()
            .map(str::to_string)
            .collect();

        let new_enc_key = merged.auth.resolved_encryption_key();
        let new_arc = Arc::new(merged);

        {
            let mut guard = self
                .current
                .write()
                .expect("config write lock poisoned");
            *guard = new_arc.clone();
        }
        sunmao_shared::crypto::set_runtime_encryption_key(new_enc_key);

        let reload_count = {
            let mut st = self
                .status
                .write()
                .expect("config status write lock poisoned");
            st.source = "nacos".to_string();
            if let Some(m) = md5.filter(|m| !m.is_empty()) {
                st.md5 = Some(m);
            }
            st.reload_count += 1;
            st.last_reloaded_at = Some(Utc::now().to_rfc3339());
            st.last_reload_error = None;
            st.pending_restart_fields = pending_restart_fields.clone();
            st.reload_count
        };

        if !pending_restart_fields.is_empty() {
            warn!(
                fields = ?pending_restart_fields,
                reload_count,
                "Nacos hot-reload applied dynamic fields; static bootstrap fields require pod restart"
            );
        } else {
            info!(
                reload_count,
                max_concurrent = new_arc.executor.max_concurrent,
                build_namespace = %new_arc.executor.build_namespace,
                kaniko_image = %new_arc.executor.kaniko_image,
                auth_enabled = new_arc.auth.enabled,
                "Nacos configuration hot-reloaded successfully"
            );
        }

        Ok(ConfigReloadResult {
            reload_count,
            pending_restart_fields,
        })
    }

    fn record_reload_error(&self, msg: String) {
        error!(error = %msg, "Rejected Nacos hot-reload update; keeping previous active config");
        if let Ok(mut st) = self.status.write() {
            st.last_reload_error = Some(msg);
        }
    }
}

/// 应用共享状态
///
/// 通过 `State<AppState>` 在 handler 中提取使用。
/// 所有字段都使用 Arc 包装，Clone 操作是廉价的引用计数增加。
#[derive(Clone)]
pub struct AppState {
    /// 运行期配置管理器（支持 Nacos 热更新）
    pub config_manager: ConfigManager,
    /// 数据库连接池
    pub db: PgPool,
    /// 启动时检测到的 PostgreSQL 服务端版本
    pub db_version: String,
    /// 事件总线（用于 SSE 日志推送）
    pub event_bus: EventBus,
    /// 构建取消令牌注册表
    pub cancel_tokens: Arc<RwLock<HashMap<Uuid, watch::Sender<bool>>>>,
    /// Worker 当前并发执行中的构建计数（供 `/metrics` 观测）
    pub worker_in_flight: Arc<AtomicUsize>,
}

impl AppState {
    /// 创建新的应用状态
    pub async fn new(config: AppConfig) -> anyhow::Result<Self> {
        let config_manager = ConfigManager::new(config);
        let cfg = config_manager.current();

        // 连接数据库
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(cfg.database.max_connections)
            .min_connections(cfg.database.min_connections)
            .connect(&cfg.database.url)
            .await?;

        let db_version: String = sqlx::query_scalar("SHOW server_version")
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|_| "unknown".to_string());

        tracing::info!(server_version = %db_version, "Database connected successfully");

        // 运行迁移
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await?;

        tracing::info!("Database migrations applied");

        bootstrap_default_admin(&pool, &cfg.auth).await?;

        let event_bus_capacity = cfg.executor.event_bus_capacity;

        Ok(Self {
            config_manager,
            db: pool,
            db_version,
            event_bus: EventBus::new(event_bus_capacity),
            cancel_tokens: Arc::new(RwLock::new(HashMap::new())),
            worker_in_flight: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// 读取当前生效配置快照
    pub fn current_config(&self) -> Arc<AppConfig> {
        self.config_manager.current()
    }

    /// 获取底层共享配置句柄
    pub fn shared_config(&self) -> SharedConfig {
        self.config_manager.shared()
    }

    /// 读取脱敏配置状态
    pub fn current_config_status(&self) -> ConfigRuntimeStatus {
        self.config_manager.status()
    }
}

/// 当 `users` 表为空时，将配置中的管理员账号作为首个 `is_admin = true` 用户写入数据库
async fn bootstrap_default_admin(
    pool: &PgPool,
    auth: &sunmao_shared::config::AuthConfig,
) -> anyhow::Result<()> {
    let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?;
    if count > 0 {
        return Ok(());
    }

    let username = if auth.admin_username.trim().is_empty() {
        "admin"
    } else {
        auth.admin_username.trim()
    };
    let password_hash = crate::middleware::auth::hash_password(&auth.admin_password)
        .map_err(|e| anyhow::anyhow!(e))?;
    let all_global: Vec<String> = sunmao_shared::dto::GLOBAL_PERMISSIONS
        .iter()
        .map(|s| (*s).to_string())
        .collect();

    sqlx::query(
        "INSERT INTO users (username, display_name, password_hash, is_admin, global_permissions) \
         VALUES ($1, $2, $3, true, $4) ON CONFLICT (username) DO NOTHING",
    )
    .bind(username)
    .bind("管理员")
    .bind(&password_hash)
    .bind(&all_global)
    .execute(pool)
    .await?;

    info!(username = %username, "Bootstrapped initial admin user into users table");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_prod_toml(max_concurrent: usize, port: u16) -> String {
        format!(
            r#"
[server]
host = "0.0.0.0"
port = {port}
cors_origins = ["https://sunmao.example.com"]

[database]
url = "postgres://sunmao:secret@infra-core-postgres-headless.infra.svc.cluster.local:5432/sunmao?sslmode=disable"
max_connections = 10
min_connections = 2

[executor]
max_concurrent = {max_concurrent}
kaniko_image = "swr.cn-east-2.myhuaweicloud.com/dx_x2era/kaniko-executor:v1.23.2"
build_namespace = "sunmao"

[gitee]
api_base = "https://gitee.com/api/v5"
webhook_secret = "hook-v1"

[auth]
enabled = true
jwt_secret = "nacos-hot-reload-jwt-secret-32-chars-minimum"
admin_username = "admin"
admin_password = "Strong#Password2026"
encryption_key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
"#
        )
    }

    #[test]
    fn test_hot_reload_updates_dynamic_fields_and_tracks_static_fields() {
        let initial =
            AppConfig::load_with_remote_override(&valid_prod_toml(3, 8080), "sunmao.toml").unwrap();
        let mgr = ConfigManager::new(initial);
        mgr.mark_initial_nacos_loaded("md5-init".to_string());
        assert_eq!(mgr.current().executor.max_concurrent, 3);
        assert_eq!(mgr.status().source, "nacos");
        assert_eq!(mgr.status().md5.as_deref(), Some("md5-init"));

        // 热更新动态字段：并发数改为 6
        let res = mgr
            .apply_remote_update(&valid_prod_toml(6, 8080), "sunmao.toml", Some("md5-v2".into()))
            .unwrap();
        assert_eq!(res.reload_count, 1);
        assert!(res.pending_restart_fields.is_empty());
        assert_eq!(mgr.current().executor.max_concurrent, 6);
        assert_eq!(mgr.status().md5.as_deref(), Some("md5-v2"));
        assert!(mgr.status().last_reload_error.is_none());

        // 热更新静态字段（port=9090）：接受动态配置并提示需重启字段
        let res2 = mgr
            .apply_remote_update(&valid_prod_toml(8, 9090), "sunmao.toml", Some("md5-v3".into()))
            .unwrap();
        assert_eq!(res2.reload_count, 2);
        assert_eq!(res2.pending_restart_fields, vec!["server.port"]);
        assert_eq!(mgr.current().executor.max_concurrent, 8);
        assert_eq!(mgr.status().pending_restart_fields, vec!["server.port"]);

        sunmao_shared::crypto::set_runtime_encryption_key(None);
    }

    #[test]
    fn test_hot_reload_rejects_invalid_or_insecure_config_and_keeps_previous() {
        let initial =
            AppConfig::load_with_remote_override(&valid_prod_toml(4, 8080), "sunmao.toml").unwrap();
        let mgr = ConfigManager::new(initial);

        // 非法 TOML 语法
        let err = mgr.apply_remote_update("[broken", "sunmao.toml", Some("md5-bad".into()));
        assert!(err.is_err());
        assert_eq!(mgr.current().executor.max_concurrent, 4);
        assert!(mgr.status().last_reload_error.is_some());

        // 缺少 encryption_key 且开启 auth.enabled=true -> 安全校验拒绝
        let insecure_toml = r#"
[auth]
enabled = true
jwt_secret = "nacos-hot-reload-jwt-secret-32-chars-minimum"
admin_password = "Strong#Password2026"
encryption_key = ""
"#;
        let err2 = mgr.apply_remote_update(insecure_toml, "sunmao.toml", Some("md5-insec".into()));
        assert!(err2.is_err());
        assert_eq!(mgr.current().executor.max_concurrent, 4);
        assert_eq!(mgr.status().reload_count, 0);

        sunmao_shared::crypto::set_runtime_encryption_key(None);
    }
}
