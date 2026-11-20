//! 后台构建 Worker
//!
//! 轮询数据库中 pending 状态的构建，使用 Semaphore 控制并发，
//! 为每个构建启动 PipelineRunner 执行。

use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::Arc;
use sunmao_engine::clients::kubernetes::KubeClient;
use sunmao_engine::event::EventBus;
use sunmao_engine::runner::PipelineRunner;
use sunmao_shared::config::ExecutorConfig;
use sunmao_shared::models::Build;
use sunmao_shared::pipeline::PipelineDef;
use tokio::sync::{watch, RwLock, Semaphore};
use tokio::time::{interval, Duration};
use tracing::{error, info, warn};
use uuid::Uuid;

/// 构建 Worker
///
/// 后台轮询 pending builds，并发执行（受 Semaphore 限制）。
pub struct BuildWorker {
    db: PgPool,
    event_bus: EventBus,
    semaphore: Arc<Semaphore>,
    poll_interval: Duration,
    executor_config: ExecutorConfig,
    kube: Option<KubeClient>,
    cancel_tokens: Arc<RwLock<HashMap<Uuid, watch::Sender<bool>>>>,
}

impl BuildWorker {
    /// 创建 Worker
    pub fn new(
        db: PgPool,
        event_bus: EventBus,
        executor_config: ExecutorConfig,
        cancel_tokens: Arc<RwLock<HashMap<Uuid, watch::Sender<bool>>>>,
    ) -> Self {
        let max_concurrent = executor_config.max_concurrent;
        Self {
            db,
            event_bus,
            semaphore: Arc::new(Semaphore::new(max_concurrent)),
            poll_interval: Duration::from_secs(2),
            executor_config,
            kube: None,
            cancel_tokens,
        }
    }

    /// 设置 K8s 客户端
    pub fn with_kube(mut self, kube: KubeClient) -> Self {
        self.kube = Some(kube);
        self
    }

    /// 启动 Worker 主循环
    ///
    /// 返回 JoinHandle，可用于优雅关闭。
    /// 当 shutdown_rx 收到 true 时停止轮询并等待运行中任务完成。
    pub fn spawn(self, mut shutdown_rx: watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            info!("Build worker started (poll interval: {:?})", self.poll_interval);

            // 启动时清理残留 Pod（超过 2 小时的）
            if let Some(kube) = &self.kube {
                let ns = &self.executor_config.build_namespace;
                if let Err(e) = kube.cleanup_stale_pods(ns, 7200).await {
                    warn!("Failed to cleanup stale pods: {}", e);
                }
            }

            let mut ticker = interval(self.poll_interval);

            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        if let Err(e) = self.poll_and_dispatch().await {
                            error!("Worker poll error: {}", e);
                        }
                    }
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            info!("Build worker received shutdown signal, stopping poll loop");
                            break;
                        }
                    }
                }
            }

            info!("Build worker stopped");
        })
    }

    /// 轮询 pending builds 并分发执行
    async fn poll_and_dispatch(&self) -> anyhow::Result<()> {
        // 查询 pending builds（按创建时间排序，FIFO）
        let pending_builds = sqlx::query_as::<_, Build>(
            "SELECT id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order \
             FROM builds WHERE status = 'pending' ORDER BY created_at ASC LIMIT 5"
        )
        .fetch_all(&self.db)
        .await?;

        for build in pending_builds {
            // 尝试获取信号量（非阻塞）
            let permit = match self.semaphore.clone().try_acquire_owned() {
                Ok(permit) => permit,
                Err(_) => {
                    // 并发已满，跳过本轮
                    break;
                }
            };

            // 标记为 running（乐观锁：只有从 pending 转为 running 才执行）
            let updated = sqlx::query(
                "UPDATE builds SET status = 'running', started_at = now() WHERE id = $1 AND status = 'pending'"
            )
            .bind(build.id)
            .execute(&self.db)
            .await?;

            if updated.rows_affected() == 0 {
                // 已被其他 worker 抢占
                drop(permit);
                continue;
            }

            info!(build_id = %build.id, pipeline_id = %build.pipeline_id, "Dispatching build");

            // 获取 pipeline definition
            let pipeline_def = match self.load_pipeline_def(build.pipeline_id).await {
                Ok(def) => def,
                Err(e) => {
                    error!(build_id = %build.id, "Failed to load pipeline definition: {}", e);
                    self.mark_build_failed(build.id, &format!("Failed to load pipeline: {}", e)).await;
                    drop(permit);
                    continue;
                }
            };

            // 启动执行任务
            let db = self.db.clone();
            let event_bus = self.event_bus.clone();
            let build_id = build.id;
            let build_branch = build.branch.clone();
            let executor_config = self.executor_config.clone();
            let kube = self.kube.clone();
            let cancel_tokens = self.cancel_tokens.clone();
            // 恢复派发：有 resume_state 则从挂起点续跑
            let is_resume = build.resume_state.is_some();

            // 创建取消令牌
            let (cancel_tx, cancel_rx) = watch::channel(false);
            cancel_tokens.write().await.insert(build_id, cancel_tx);

            tokio::spawn(async move {
                let mut runner = PipelineRunner::new(db.clone(), event_bus)
                    .with_executor_config(executor_config);
                if let Some(k) = kube {
                    runner = runner.with_kube(k);
                }
                let exec_result = if is_resume {
                    runner.resume(build_id, &pipeline_def, &build_branch, Some(cancel_rx)).await
                } else {
                    runner.run(build_id, &pipeline_def, &build_branch, Some(cancel_rx)).await
                };
                if let Err(e) = exec_result {
                    error!(build_id = %build_id, "Pipeline execution error: {}", e);
                }
                // 清理取消令牌
                cancel_tokens.write().await.remove(&build_id);

                // 检查连续失败告警
                check_consecutive_failures(&db, build_id).await;

                drop(permit); // 释放信号量
            });
        }

        Ok(())
    }

    /// 加载 Pipeline 定义
    async fn load_pipeline_def(&self, pipeline_id: Uuid) -> anyhow::Result<PipelineDef> {
        let row: (serde_json::Value,) = sqlx::query_as(
            "SELECT definition FROM pipelines WHERE id = $1"
        )
        .bind(pipeline_id)
        .fetch_one(&self.db)
        .await?;

        PipelineDef::from_json(&row.0)
            .map_err(|e| anyhow::anyhow!("Invalid pipeline definition: {}", e))
    }

    /// 标记构建失败
    async fn mark_build_failed(&self, build_id: Uuid, reason: &str) {
        let _ = sqlx::query(
            "UPDATE builds SET status = 'failed', finished_at = now() WHERE id = $1"
        )
        .bind(build_id)
        .execute(&self.db)
        .await;

        warn!(build_id = %build_id, reason, "Build marked as failed");
    }
}

/// 检查连续失败告警（同一 pipeline 连续 3 次失败时发出警告）
async fn check_consecutive_failures(db: &PgPool, build_id: Uuid) {
    let result: Option<(uuid::Uuid, String)> = sqlx::query_as(
        "SELECT pipeline_id, status FROM builds WHERE id = $1"
    )
    .bind(build_id)
    .fetch_optional(db)
    .await
    .unwrap_or(None);

    let (pipeline_id, status) = match result {
        Some(r) => r,
        None => return,
    };

    // 只检查失败的构建
    if status != "failed" {
        return;
    }

    // 查询最近 3 次构建的状态
    let recent: Vec<(String,)> = sqlx::query_as(
        "SELECT status FROM builds WHERE pipeline_id = $1 ORDER BY number DESC LIMIT 3"
    )
    .bind(pipeline_id)
    .fetch_all(db)
    .await
    .unwrap_or_default();

    // 如果最近 3 次全部失败，发出告警
    if recent.len() == 3 && recent.iter().all(|(s,)| s == "failed") {
        warn!(
            pipeline_id = %pipeline_id,
            build_id = %build_id,
            "ALERT: Pipeline has failed 3 consecutive times!"
        );

        // 尝试发送告警通知
        let notification_url: Option<(String,)> = sqlx::query_as(
            "SELECT notification_url FROM pipelines WHERE id = $1 AND notification_url != ''"
        )
        .bind(pipeline_id)
        .fetch_optional(db)
        .await
        .unwrap_or(None);

        if let Some((url,)) = notification_url {
            let payload = serde_json::json!({
                "event": "consecutive_failures",
                "pipeline_id": pipeline_id.to_string(),
                "consecutive_count": 3,
                "message": "Pipeline has failed 3 consecutive times",
            });
            let client = reqwest::Client::new();
            let _ = client.post(&url).json(&payload).send().await;
        }
    }
}
