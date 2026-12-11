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
    let mut initial_nacos_md5: Option<String> = None;
    if config.nacos.enabled && config.nacos.config_enabled {
        match sunmao_server::nacos::init_config_center(&config.nacos).await {
            Ok(Some((cfg_svc, remote_content, md5))) => {
                nacos_config_service = Some(cfg_svc);
                match AppConfig::load_with_remote_override(&remote_content, &config.nacos.data_id) {
                    Ok(merged) => {
                        config = merged;
                        initial_nacos_md5 = Some(md5);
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
    // auth.enabled=true 时，拒绝默认密钥/口令，且必须配置凭证加密密钥（支持 Nacos 或环境变量）。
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
    if let Some(md5) = initial_nacos_md5 {
        state.config_manager.mark_initial_nacos_loaded(md5);
    }

    let current_cfg = state.current_config();
    let nacos_cfg = current_cfg.nacos.clone();
    let server_port = current_cfg.server.port;

    // 绑定 Nacos 运行期热更新监听（若配置中心已连接）
    if let Some(cfg_svc) = &nacos_config_service {
        let cfg_mgr = state.config_manager.clone();
        let on_change = std::sync::Arc::new(move |content: &str, data_id: &str, md5: &str| {
            let _ = cfg_mgr.apply_remote_update(content, data_id, Some(md5.to_string()));
        });
        if let Err(e) = sunmao_server::nacos::attach_config_listener(cfg_svc, &nacos_cfg, on_change).await {
            if nacos_cfg.fail_fast {
                anyhow::bail!("绑定 Nacos 配置热更新监听失败: {}", e);
            }
            warn!("Failed to attach Nacos hot-reload listener ({}), continuing", e);
        }
    }

    // 启动后台构建 Worker（共享运行期热更新配置）
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let mut build_worker = BuildWorker::new(
        state.db.clone(),
        state.event_bus.clone(),
        state.shared_config(),
        state.cancel_tokens.clone(),
    )
    .with_in_flight(state.worker_in_flight.clone());

    // 尝试初始化 K8s 客户端（集群内环境可能不可用），成功时自动幂等登记 in_cluster_kubernetes 一等公民
    match KubeClient::new().await {
        Ok(kube) => {
            build_worker = build_worker.with_kube(kube);
            info!("Kubernetes client initialized");
            let eff_build_ns = {
                let row: Option<serde_json::Value> = sqlx::query_scalar(
                    "SELECT value FROM platform_settings WHERE setting_key = 'toolchain_baseline'",
                )
                .fetch_optional(&state.db)
                .await
                .ok()
                .flatten();
                row.and_then(|v| serde_json::from_value::<sunmao_shared::config::ToolchainBaseline>(v).ok())
                    .map(|b| current_cfg.executor.apply_toolchain_baseline(&b).build_namespace)
                    .unwrap_or_else(|| current_cfg.executor.build_namespace.clone())
            };
            if let Err(e) = sunmao_server::handlers::clusters::ensure_in_cluster_bootstrap(
                &state.db,
                &eff_build_ns,
            )
            .await
            {
                warn!("Failed to bootstrap in_cluster_kubernetes cluster record: {}", e);
            }
        }
        Err(e) => {
            warn!("Kubernetes client not available ({}), Kaniko builds will be disabled", e);
        }
    }

    let _worker_handle = build_worker.spawn(shutdown_rx);
    info!("Build worker spawned (max_concurrent={})", current_cfg.executor.max_concurrent);

    // 创建路由
    let app = router::create_router(state);

    // 启动 HTTP 服务器
    let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
    info!("Server started successfully");

    // 注册服务实例到 Nacos（若仅开启配置中心则同样保留 NacosRuntime 维持热更新长连接）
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
        nacos_config_service.map(|svc| sunmao_server::nacos::runtime_config_only(&nacos_cfg, svc))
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
