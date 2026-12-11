//! 后台构建 Worker
//!
//! 轮询数据库中 pending 状态的构建，使用支持运行期热更新的动态并发限流器，
//! 为每个构建启动 PipelineRunner 执行。

use crate::app_state::SharedConfig;
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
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

/// 单流水线互斥守卫（离开作用域自动释放 pipeline_id 占位，防止同一流水线并发发布撞锁）
#[derive(Debug)]
struct PipelineSlotGuard {
    pipeline_id: Uuid,
    running_pipelines: Arc<Mutex<HashSet<Uuid>>>,
}

impl Drop for PipelineSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.running_pipelines.lock() {
            set.remove(&self.pipeline_id);
        }
    }
}

fn try_acquire_pipeline_slot(
    running_pipelines: &Arc<Mutex<HashSet<Uuid>>>,
    pipeline_id: Uuid,
) -> Option<PipelineSlotGuard> {
    let mut set = running_pipelines.lock().ok()?;
    if set.insert(pipeline_id) {
        Some(PipelineSlotGuard {
            pipeline_id,
            running_pipelines: running_pipelines.clone(),
        })
    } else {
        None
    }
}

/// 构建 Worker
///
/// 后台轮询 pending builds，按最新配置中的 `executor.max_concurrent` 动态控制全局并发，
/// 同时按 `pipeline_id` 执行单流水线互斥排队（避免同一 Release 并发升级冲突）。
pub struct BuildWorker {
    db: PgPool,
    event_bus: EventBus,
    in_flight: Arc<AtomicUsize>,
    running_pipelines: Arc<Mutex<HashSet<Uuid>>>,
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
            running_pipelines: Arc::new(Mutex::new(HashSet::new())),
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

    /// 绑定共享并发计数句柄（供 `/metrics` 读取真实在跑任务数）
    pub fn with_in_flight(mut self, in_flight: Arc<AtomicUsize>) -> Self {
        self.in_flight = in_flight;
        self
    }

    /// 启动 Worker 主循环
    ///
    /// 返回 JoinHandle，可用于优雅关闭。
    /// 当 shutdown_rx 收到 true 时停止轮询并等待运行中任务完成。
    pub fn spawn(self, mut shutdown_rx: watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            info!("Build worker started (poll interval: {:?})", self.poll_interval);

            // 启动崩溃自愈：标记意外中断的 running 构建并精准回收孤儿 Pod/Secret
            if let Err(e) = self.recover_interrupted_builds().await {
                warn!("Failed to recover interrupted builds on startup: {}", e);
            }

            // 启动时清理残留 Pod 与过期工作区 PVC（超过 1 小时/2 小时的兜底清理）
            if let Some(kube) = &self.kube {
                let ns = self.effective_build_namespace().await;
                if let Err(e) = kube.cleanup_stale_pods(&ns, 7200).await {
                    warn!("Failed to cleanup stale pods: {}", e);
                }
                if let Err(e) = kube.cleanup_expired_build_pvcs(&ns, 3600).await {
                    warn!("Failed to cleanup expired build PVCs: {}", e);
                }
            }

            let mut ticker = interval(self.poll_interval);
            let mut schedule_ticker = interval(Duration::from_secs(15));
            let mut pvc_gc_counter: u32 = 0;

            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        if let Err(e) = self.poll_and_dispatch().await {
                            error!("Worker poll error: {}", e);
                        }
                    }
                    _ = schedule_ticker.tick() => {
                        if let Err(e) = self.poll_due_schedules().await {
                            error!("Schedule poll error: {}", e);
                        }
                        if let Err(e) = self.poll_expired_approvals().await {
                            error!("Expired approval poll error: {}", e);
                        }
                        pvc_gc_counter = pvc_gc_counter.wrapping_add(1);
                        if pvc_gc_counter % 40 == 0 {
                            if let Some(kube) = &self.kube {
                                let ns = self.effective_build_namespace().await;
                                if let Err(e) = kube.cleanup_expired_build_pvcs(&ns, 3600).await {
                                    warn!("Periodic expired build PVC cleanup failed: {}", e);
                                }
                            }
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

    /// 读取合并后的生效构建命名空间（DB `toolchain_baseline` 优先于 Nacos `executor.build_namespace`）
    async fn effective_build_namespace(&self) -> String {
        let base = self.current_executor_config();
        let row: Option<serde_json::Value> = sqlx::query_scalar(
            "SELECT value FROM platform_settings WHERE setting_key = 'toolchain_baseline'",
        )
        .fetch_optional(&self.db)
        .await
        .ok()
        .flatten();
        if let Some(val) = row {
            if let Ok(baseline) = serde_json::from_value::<sunmao_shared::config::ToolchainBaseline>(val) {
                return base.apply_toolchain_baseline(&baseline).build_namespace;
            }
        }
        base.build_namespace
    }

    /// 单副本重启崩溃自愈：将意外中断的 running 构建及步骤标记为 failed，并清理其关联的孤儿 K8s 资源
    pub async fn recover_interrupted_builds(&self) -> anyhow::Result<Vec<Uuid>> {
        let recovered: Vec<(Uuid,)> = sqlx::query_as(
            "UPDATE builds SET status = 'failed', finished_at = now() \
             WHERE status = 'running' RETURNING id",
        )
        .fetch_all(&self.db)
        .await?;

        let recovered_ids: Vec<Uuid> = recovered.into_iter().map(|(id,)| id).collect();
        if recovered_ids.is_empty() {
            return Ok(recovered_ids);
        }

        sqlx::query(
            "UPDATE build_steps \
             SET status = 'failed', \
                 finished_at = now(), \
                 log_output = COALESCE(log_output, '') || E'\n[system] Build interrupted due to server restart\n', \
                 metadata = jsonb_set(COALESCE(metadata, '{}'::jsonb), '{error}', '\"server_restarted\"'::jsonb, true) \
             WHERE build_id = ANY($1) AND status = 'running'",
        )
        .bind(&recovered_ids)
        .execute(&self.db)
        .await?;

        warn!(
            count = recovered_ids.len(),
            "Recovered interrupted running builds after server restart"
        );

        if let Some(kube) = &self.kube {
            let ns = self.effective_build_namespace().await;
            match kube
                .cleanup_orphaned_build_resources(&ns, &recovered_ids)
                .await
            {
                Ok((pods, secrets)) if pods > 0 || secrets > 0 => {
                    info!(
                        namespace = %ns,
                        pods,
                        secrets,
                        "Cleaned up orphaned Kubernetes resources from interrupted builds"
                    );
                }
                Ok(_) => {}
                Err(e) => {
                    warn!(namespace = %ns, error = %e, "Failed to cleanup orphaned build resources");
                }
            }
        }

        Ok(recovered_ids)
    }

    /// 定时扫描到期 Cron 调度并原子触发构建（FOR UPDATE SKIP LOCKED 防重触发）
    async fn poll_due_schedules(&self) -> anyhow::Result<u32> {
        let mut tx = self.db.begin().await?;
        let due: Vec<(Uuid, Uuid, String, String, String, String, serde_json::Value)> =
            sqlx::query_as(
                "SELECT id, pipeline_id, name, cron_expr, timezone, branch, params \
                 FROM pipeline_schedules \
                 WHERE enabled = true AND next_run_at IS NOT NULL AND next_run_at <= now() \
                 FOR UPDATE SKIP LOCKED LIMIT 20",
            )
            .fetch_all(&mut *tx)
            .await?;

        if due.is_empty() {
            tx.commit().await?;
            return Ok(0);
        }

        let now = chrono::Utc::now();
        let mut triggered = 0u32;
        let mut jobs = Vec::with_capacity(due.len());

        for (id, pipeline_id, name, cron_expr, timezone, branch, params) in due {
            let next_run = crate::handlers::schedules::compute_next_run(&cron_expr, &timezone, now)
                .ok();
            // 先在锁内推进 next_run_at，避免崩溃/异常导致死循环重复触发
            sqlx::query(
                "UPDATE pipeline_schedules SET next_run_at = $2, updated_at = now() WHERE id = $1",
            )
            .bind(id)
            .bind(next_run)
            .execute(&mut *tx)
            .await?;

            jobs.push((id, pipeline_id, name, branch, params));
        }
        tx.commit().await?;

        for (id, pipeline_id, name, branch, params) in jobs {
            let triggered_by = format!("schedule:{name}");
            match crate::handlers::schedules::enqueue_build_for_schedule(
                &self.db,
                pipeline_id,
                &branch,
                &params,
                &triggered_by,
            )
            .await
            {
                Ok((build_id, number)) => {
                    triggered += 1;
                    let _ = sqlx::query(
                        "UPDATE pipeline_schedules SET last_run_at = now(), last_build_id = $2, updated_at = now() WHERE id = $1",
                    )
                    .bind(id)
                    .bind(build_id)
                    .execute(&self.db)
                    .await;
                    let _ = sqlx::query(
                        "INSERT INTO audit_logs (action, resource, resource_id, username, detail) \
                         VALUES ('trigger_schedule', 'schedule', $1, $2, $3)",
                    )
                    .bind(id.to_string())
                    .bind(&triggered_by)
                    .bind(serde_json::json!({ "build_id": build_id, "build_number": number }))
                    .execute(&self.db)
                    .await;
                    info!(schedule_id = %id, pipeline_id = %pipeline_id, build_id = %build_id, number, "Cron schedule triggered build");
                }
                Err(e) => {
                    warn!(schedule_id = %id, pipeline_id = %pipeline_id, error = %e, "Failed to enqueue scheduled build");
                }
            }
        }

        Ok(triggered)
    }

    /// 定时扫描超时的人工审批构建并自动置为 failed（`FOR UPDATE OF b SKIP LOCKED LIMIT 20`）
    async fn poll_expired_approvals(&self) -> anyhow::Result<u32> {
        let mut tx = self.db.begin().await?;
        let expired: Vec<(Uuid, Uuid, i32, String)> = sqlx::query_as(
            "SELECT b.id, s.id, b.number, s.step_name \
             FROM builds b \
             JOIN build_steps s ON s.build_id = b.id \
               AND s.step_type = 'manual_approval' \
               AND s.status = 'waiting' \
             WHERE b.status = 'waiting' \
               AND s.metadata ? 'approval_deadline' \
               AND (s.metadata->>'approval_deadline')::timestamptz <= now() \
             FOR UPDATE OF b SKIP LOCKED LIMIT 20",
        )
        .fetch_all(&mut *tx)
        .await?;

        if expired.is_empty() {
            tx.commit().await?;
            return Ok(0);
        }

        let mut timed_out_ids = Vec::with_capacity(expired.len());
        for (build_id, step_id, build_number, step_name) in expired {
            sqlx::query(
                "UPDATE builds \
                 SET status = 'failed', finished_at = now(), resume_state = NULL, paused_step_order = NULL \
                 WHERE id = $1",
            )
            .bind(build_id)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                "UPDATE build_steps \
                 SET status = 'failed', \
                     finished_at = now(), \
                     log_output = COALESCE(log_output, '') || E'\n[approval] Timed out waiting for manual approval\n', \
                     metadata = jsonb_set(COALESCE(metadata, '{}'::jsonb), '{error}', '\"approval_timeout\"'::jsonb, true) \
                 WHERE id = $1",
            )
            .bind(step_id)
            .execute(&mut *tx)
            .await?;

            sqlx::query(
                "INSERT INTO audit_logs (action, resource, resource_id, username, detail) \
                 VALUES ('approval_timeout', 'build', $1, 'system', $2)",
            )
            .bind(build_id.to_string())
            .bind(serde_json::json!({
                "build_number": build_number,
                "step_name": step_name,
            }))
            .execute(&mut *tx)
            .await?;

            timed_out_ids.push((build_id, step_name));
        }
        tx.commit().await?;

        let cfg = self
            .config
            .read()
            .expect("worker config read lock poisoned")
            .clone();
        let count = timed_out_ids.len() as u32;
        for (build_id, step_name) in timed_out_ids {
            warn!(build_id = %build_id, step = %step_name, "Manual approval timed out; build marked failed");
            self.event_bus
                .publish(sunmao_engine::event::PipelineEvent::StepFinished {
                    build_id,
                    step_name,
                    success: false,
                });
            self.event_bus
                .publish(sunmao_engine::event::PipelineEvent::BuildFinished {
                    build_id,
                    success: false,
                });
            crate::handlers::git_host::report_git_commit_status(
                &self.db,
                &cfg,
                build_id,
                crate::handlers::git_host::CommitStatusState::Failure,
            )
            .await;
        }

        Ok(count)
    }

    /// 轮询 pending builds 并分发执行
    async fn poll_and_dispatch(&self) -> anyhow::Result<()> {
        // 每条当前无 running 构建的流水线最多取最早的 1 条 pending，既保证单流水线互斥，又避免某条流水线积压饿死其他流水线
        let mut pending_builds = sqlx::query_as::<_, Build>(
            "SELECT DISTINCT ON (b.pipeline_id) \
                b.id, b.pipeline_id, b.number, b.status, b.branch, b.commit_sha, b.commit_msg, \
                b.triggered_by, b.started_at, b.finished_at, b.created_at, b.params, b.resume_state, b.paused_step_order \
             FROM builds b \
             WHERE b.status = 'pending' \
               AND NOT EXISTS ( \
                   SELECT 1 FROM builds r \
                   WHERE r.pipeline_id = b.pipeline_id AND r.status = 'running' \
               ) \
             ORDER BY b.pipeline_id, b.created_at ASC"
        )
        .fetch_all(&self.db)
        .await?;
        // 跨流水线按创建时间 FIFO 排序
        pending_builds.sort_by_key(|b| b.created_at);

        for build in pending_builds {
            let executor_config = self.current_executor_config();
            // 先申请单流水线互斥锁（同 pipeline 已有在跑则跳过，继续检查其他流水线）
            let pipeline_guard = match try_acquire_pipeline_slot(&self.running_pipelines, build.pipeline_id) {
                Some(guard) => guard,
                None => continue,
            };

            // 按当前热更新后的 max_concurrent 动态申请全局并发名额
            let permit = match try_acquire_slot(&self.in_flight, executor_config.max_concurrent) {
                Some(permit) => permit,
                None => {
                    drop(pipeline_guard);
                    // 全局并发已满，跳过本轮
                    break;
                }
            };

            // 标记为 running（数据库级双保险：pending 且同一 pipeline 无其他 running）
            let updated = sqlx::query(
                "UPDATE builds SET status = 'running', started_at = now() \
                 WHERE id = $1 AND status = 'pending' \
                   AND NOT EXISTS (SELECT 1 FROM builds WHERE pipeline_id = $2 AND status = 'running')"
            )
            .bind(build.id)
            .bind(build.pipeline_id)
            .execute(&self.db)
            .await?;

            if updated.rows_affected() == 0 {
                // 已被其他 worker 抢占或同流水线刚启动
                drop(permit);
                drop(pipeline_guard);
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
                    drop(pipeline_guard);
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
            let shared_config = self.config.clone();
            // 恢复派发：有 resume_state 则从挂起点续跑
            let is_resume = build.resume_state.is_some();

            // 创建取消令牌
            let (cancel_tx, cancel_rx) = watch::channel(false);
            cancel_tokens.write().await.insert(build_id, cancel_tx);

            tokio::spawn(async move {
                let initial_cfg = shared_config.read().expect("worker config poisoned").clone();
                crate::handlers::git_host::report_git_commit_status(
                    &db,
                    &initial_cfg,
                    build_id,
                    crate::handlers::git_host::CommitStatusState::Pending,
                )
                .await;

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

                // 回写 Git Commit Status（waiting 审批挂起态暂不回写终态）
                if let Ok(Some((final_status,))) = sqlx::query_as::<_, (String,)>(
                    "SELECT status FROM builds WHERE id = $1",
                )
                .bind(build_id)
                .fetch_optional(&db)
                .await
                {
                    let report_state = match final_status.as_str() {
                        "success" => Some(crate::handlers::git_host::CommitStatusState::Success),
                        "failed" | "cancelled" => Some(crate::handlers::git_host::CommitStatusState::Failure),
                        _ => None,
                    };
                    if let Some(st) = report_state {
                        let latest_cfg = shared_config.read().expect("worker config poisoned").clone();
                        crate::handlers::git_host::report_git_commit_status(&db, &latest_cfg, build_id, st).await;
                    }
                }

                // 检查连续失败告警
                check_consecutive_failures(&db, build_id).await;

                drop(permit); // 释放全局并发名额
                drop(pipeline_guard); // 释放单流水线互斥锁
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

/// 计算人工审批截止时间（用于超时控制与 UI 倒计时）
pub fn compute_approval_deadline(
    waiting_since: Option<chrono::DateTime<chrono::Utc>>,
    timeout_secs: Option<u64>,
) -> Option<chrono::DateTime<chrono::Utc>> {
    match (waiting_since, timeout_secs) {
        (Some(since), Some(secs)) if secs > 0 => {
            Some(since + chrono::Duration::seconds(secs.min(365 * 86400) as i64))
        }
        _ => None,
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

    #[test]
    fn test_per_pipeline_slot_exclusion_and_release() {
        let running = Arc::new(Mutex::new(HashSet::new()));
        let p1 = Uuid::new_v4();
        let p2 = Uuid::new_v4();

        // 同一 pipeline 同时只允许 1 个槽位，不同 pipeline 互不阻塞
        let g1 = try_acquire_pipeline_slot(&running, p1).unwrap();
        assert!(try_acquire_pipeline_slot(&running, p1).is_none());
        let g2 = try_acquire_pipeline_slot(&running, p2).unwrap();
        assert!(try_acquire_pipeline_slot(&running, p2).is_none());

        // 释放 p1 后可重新获取
        drop(g1);
        let _g1_next = try_acquire_pipeline_slot(&running, p1).unwrap();
        drop(g2);
    }

    #[test]
    fn test_compute_approval_deadline() {
        use chrono::TimeZone;

        let base = chrono::Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap();
        let dl = compute_approval_deadline(Some(base), Some(1800)).unwrap();
        assert_eq!(dl, chrono::Utc.with_ymd_and_hms(2026, 11, 30, 12, 30, 0).unwrap());
        assert!(compute_approval_deadline(Some(base), None).is_none());
        assert!(compute_approval_deadline(Some(base), Some(0)).is_none());
        assert!(compute_approval_deadline(None, Some(60)).is_none());
    }
}
