//! 后台构建 Worker
//!
//! 轮询数据库中 pending 状态的构建，使用支持运行期热更新的动态并发限流器，
//! 为每个构建启动 PipelineRunner 执行。

use crate::app_state::SharedConfig;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use sunmao_engine::clients::kubernetes::KubeClient;
use sunmao_engine::event::EventBus;
use sunmao_engine::runner::PipelineRunner;
use sunmao_shared::config::ExecutorConfig;
use sunmao_shared::models::Build;
use sunmao_shared::pipeline::PipelineDef;
use tokio::sync::{watch, RwLock};
use tokio::time::{interval, Duration};
use tracing::{error, info, warn};
use uuid::Uuid;

/// 动态并发名额守卫（离开作用域自动归还名额，支持热更新 max_concurrent）
#[derive(Debug)]
struct ConcurrencyGuard {
    in_flight: Arc<AtomicUsize>,
}

impl Drop for ConcurrencyGuard {
    fn drop(&mut self) {
        self.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

fn try_acquire_slot(in_flight: &Arc<AtomicUsize>, max_concurrent: usize) -> Option<ConcurrencyGuard> {
    let limit = max_concurrent.max(1);
    let mut current = in_flight.load(Ordering::Acquire);
    while current < limit {
        match in_flight.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                return Some(ConcurrencyGuard {
                    in_flight: in_flight.clone(),
                });
            }
            Err(observed) => current = observed,
        }
    }
    None
}

/// 构建 Worker
///
/// 后台轮询 pending builds，按最新配置中的 `executor.max_concurrent` 动态控制并发。
pub struct BuildWorker {
    db: PgPool,
    event_bus: EventBus,
    in_flight: Arc<AtomicUsize>,
    poll_interval: Duration,
    config: SharedConfig,
    kube: Option<KubeClient>,
    cancel_tokens: Arc<RwLock<HashMap<Uuid, watch::Sender<bool>>>>,
}

impl BuildWorker {
    /// 创建 Worker
    pub fn new(
        db: PgPool,
        event_bus: EventBus,
        config: SharedConfig,
        cancel_tokens: Arc<RwLock<HashMap<Uuid, watch::Sender<bool>>>>,
    ) -> Self {
        Self {
            db,
            event_bus,
            in_flight: Arc::new(AtomicUsize::new(0)),
            poll_interval: Duration::from_secs(2),
            config,
            kube: None,
            cancel_tokens,
        }
    }

    fn current_executor_config(&self) -> ExecutorConfig {
        self.config
            .read()
            .expect("worker config read lock poisoned")
            .executor
            .clone()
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
                let ns = self.current_executor_config().build_namespace;
                if let Err(e) = kube.cleanup_stale_pods(&ns, 7200).await {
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
            let executor_config = self.current_executor_config();
            // 按当前热更新后的 max_concurrent 动态申请并发名额
            let permit = match try_acquire_slot(&self.in_flight, executor_config.max_concurrent) {
                Some(permit) => permit,
                None => {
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

                drop(permit); // 释放并发名额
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dynamic_concurrency_slot_scale_up_and_down() {
        let in_flight = Arc::new(AtomicUsize::new(0));

        // 初始并发上限为 2
        let g1 = try_acquire_slot(&in_flight, 2).unwrap();
        let g2 = try_acquire_slot(&in_flight, 2).unwrap();
        assert!(try_acquire_slot(&in_flight, 2).is_none());

        // 热更新扩容到 3：可立即拿到第 3 个名额
        let g3 = try_acquire_slot(&in_flight, 3).unwrap();
        assert!(try_acquire_slot(&in_flight, 3).is_none());

        // 热更新缩容到 1：现有 3 个任务运行中不中断，新任务暂停准入直到降至 0
        assert!(try_acquire_slot(&in_flight, 1).is_none());
        drop(g3);
        drop(g2);
        assert_eq!(in_flight.load(Ordering::Acquire), 1);
        assert!(try_acquire_slot(&in_flight, 1).is_none());
        drop(g1);
        assert_eq!(in_flight.load(Ordering::Acquire), 0);
        let _g4 = try_acquire_slot(&in_flight, 1).unwrap();
    }
}
