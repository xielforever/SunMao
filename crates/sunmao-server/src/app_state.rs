//! 应用共享状态
//!
//! 包含所有在 handler 之间共享的资源，通过 Axum 的 State 提取器访问。

use std::sync::Arc;
use sqlx::PgPool;
use sunmao_engine::event::EventBus;
use sunmao_shared::AppConfig;

/// 应用共享状态
///
/// 通过 `State<AppState>` 在 handler 中提取使用。
/// 所有字段都使用 Arc 包装，Clone 操作是廉价的引用计数增加。
#[derive(Clone)]
pub struct AppState {
    /// 应用配置
    pub config: Arc<AppConfig>,
    /// 数据库连接池
    pub db: PgPool,
    /// 事件总线（用于 SSE 日志推送）
    pub event_bus: EventBus,
}

impl AppState {
    /// 创建新的应用状态
    pub async fn new(config: AppConfig) -> anyhow::Result<Self> {
        // 连接数据库
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(config.database.max_connections)
            .min_connections(config.database.min_connections)
            .connect(&config.database.url)
            .await?;

        tracing::info!("Database connected successfully");

        // 运行迁移
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await?;

        tracing::info!("Database migrations applied");

        Ok(Self {
            config: Arc::new(config),
            db: pool,
            event_bus: EventBus::default(),
        })
    }
}
