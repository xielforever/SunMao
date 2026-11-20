//! SunMao Server - HTTP API 服务入口
//!
//! 基于 Axum 的 HTTP 服务器，提供 REST API 和 SSE 日志流。

use sunmao_server::app_state::AppState;
use sunmao_server::router;
use sunmao_server::worker::BuildWorker;
use sunmao_engine::clients::kubernetes::KubeClient;
use sunmao_shared::AppConfig;
use tracing::{info, warn};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // 初始化日志系统
    init_tracing();

    info!("Starting SunMao Server v{}", env!("CARGO_PKG_VERSION"));

    // 加载配置
    let config = AppConfig::load()?;

    // 生产安全 fail-fast 校验（P0-2 / P0-3）：
    // auth.enabled=true 时，拒绝默认密钥/口令，且必须配置凭证加密密钥。
    if let Err(errors) = config.validate_production_security() {
        for e in &errors {
            tracing::error!("[security] {}", e);
        }
        anyhow::bail!(
            "生产安全校验失败（{} 项），请修复上述配置后重试启动",
            errors.len()
        );
    }

    let listen_addr = config.listen_addr();
    info!("Configuration loaded, listening on: {}", listen_addr);

    // 创建应用状态
    let state = AppState::new(config).await?;

    // 启动后台构建 Worker
    let executor_config = state.config.executor.clone();
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let mut build_worker = BuildWorker::new(
        state.db.clone(),
        state.event_bus.clone(),
        executor_config,
        state.cancel_tokens.clone(),
    );

    // 尝试初始化 K8s 客户端（集群内环境可能不可用）
    match KubeClient::new().await {
        Ok(kube) => {
            build_worker = build_worker.with_kube(kube);
            info!("Kubernetes client initialized");
        }
        Err(e) => {
            warn!("Kubernetes client not available ({}), Kaniko builds will be disabled", e);
        }
    }

    let _worker_handle = build_worker.spawn(shutdown_rx);
    info!("Build worker spawned (max_concurrent={})", state.config.executor.max_concurrent);

    // 创建路由
    let app = router::create_router(state);

    // 启动 HTTP 服务器
    let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
    info!("Server started successfully");

    // 优雅关闭
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    // 通知 Worker 停止轮询
    let _ = shutdown_tx.send(true);
    // 等待 Worker 完成当前任务
    let _ = _worker_handle.await;

    info!("Server shutdown complete");
    Ok(())
}

/// 初始化 tracing 日志系统
fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,sunmao=debug"));

    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_target(true))
        .init();
}

/// 监听关闭信号 (Ctrl+C)
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("Failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("Failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            info!("Received Ctrl+C, initiating graceful shutdown");
        }
        _ = terminate => {
            info!("Received SIGTERM, initiating graceful shutdown");
        }
    }
}
