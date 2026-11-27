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

    // 加载本地配置与环境变量
    let mut config = AppConfig::load()?;

    // 若启用 Nacos 配置中心，则拉取远程配置并合并（优先级：环境变量 > Nacos > 本地文件 > 默认值）
    let mut nacos_config_service = None;
    if config.nacos.enabled && config.nacos.config_enabled {
        match sunmao_server::nacos::init_config_center(&config.nacos).await {
            Ok(Some((cfg_svc, remote_content))) => {
                nacos_config_service = Some(cfg_svc);
                match AppConfig::load_with_remote_override(&remote_content, &config.nacos.data_id) {
                    Ok(merged) => {
                        config = merged;
                        info!("Merged remote Nacos configuration successfully");
                    }
                    Err(e) if config.nacos.fail_fast => {
                        anyhow::bail!("解析 Nacos 远程配置失败: {}", e);
                    }
                    Err(e) => {
                        warn!("Failed to parse Nacos remote config ({}), using local config", e);
                    }
                }
            }
            Ok(None) => {}
            Err(e) if config.nacos.fail_fast => {
                anyhow::bail!("连接 Nacos 配置中心失败: {}", e);
            }
            Err(e) => {
                warn!("Nacos config center unavailable ({}), using local config", e);
            }
        }
    }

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
    let nacos_cfg = state.config.nacos.clone();
    let server_port = state.config.server.port;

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

    // 注册服务实例到 Nacos（若启用）
    let nacos_runtime = if nacos_cfg.enabled && nacos_cfg.register_enabled {
        match sunmao_server::nacos::init_service_registration(
            &nacos_cfg,
            nacos_config_service,
            server_port,
        )
        .await
        {
            Ok(rt) => Some(rt),
            Err(e) if nacos_cfg.fail_fast => {
                anyhow::bail!("Nacos 服务注册失败: {}", e);
            }
            Err(e) => {
                warn!("Failed to register service to Nacos ({}), continuing", e);
                None
            }
        }
    } else {
        None
    };

    // 优雅关闭
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    if let Some(rt) = nacos_runtime {
        rt.shutdown().await;
    }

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
