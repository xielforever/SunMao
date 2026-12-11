//! Pipeline 执行器
//!
//! 按顺序执行 Pipeline 中的步骤，更新数据库状态，发布事件。

use crate::clients::kubernetes::KubeClient;
use crate::dsl;
use crate::dsl::expr::{substitute_env, WhenResult};
use crate::event::{EventBus, PipelineEvent};
use crate::log_capture::{LogCapture, SecretMasker};
use crate::steps;
use sqlx::PgPool;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use sunmao_shared::config::{ExecutorConfig, ToolchainBaseline};
use sunmao_shared::models::BuildStatus;
use sunmao_shared::pipeline::{NotificationChannel, PipelineDef, StepDef};
use tokio::sync::watch;
use tracing::{error, info};
use uuid::Uuid;

/// 执行结果：正常完成（携带 success 标记）或挂起等待人工审批
pub enum RunOutcome {
    /// 全部步骤执行完毕
    Completed(bool),
    /// 命中 manual_approval，已持久化检查点并返回释放并发槽
    Suspended { next_step: usize },
}

struct MainLoopOutcome {
    success: bool,
    suspended_next: Option<usize>,
}

#[derive(Debug, Clone, Default)]
struct PipelineRunSettings {
    environment: Option<String>,
    strict_image_runtime: bool,
    default_image: Option<String>,
    executor_config: ExecutorConfig,
    toolchain_baseline: ToolchainBaseline,
    cleanup_pvcs: Arc<Mutex<Vec<(String, String)>>>,
    cleanup_s3_keys: Arc<Mutex<Vec<(crate::workspace::ObjectStoreWorkspaceConfig, String)>>>,
}

fn resolve_shell_raw_image(
    step_image: Option<&str>,
    pipeline_default_image: Option<&str>,
    env_default_runtime_image: Option<&str>,
    env_default_build_image: Option<&str>,
    executor_default_shell_image: &str,
) -> (String, &'static str) {
    let pick = |opt: Option<&str>| {
        opt.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    if let Some(img) = pick(step_image) {
        return (img, "step.image");
    }
    if let Some(img) = pick(pipeline_default_image) {
        return (img, "pipeline.default_image");
    }
    if let Some(img) = pick(env_default_runtime_image) {
        return (img, "env.default_runtime_image");
    }
    if let Some(img) = pick(env_default_build_image) {
        return (img, "env.default_build_image");
    }
    let exec_trimmed = executor_default_shell_image.trim();
    let final_img = if exec_trimmed.is_empty() {
        "alpine:3.19".to_string()
    } else {
        exec_trimmed.to_string()
    };
    (final_img, "executor.default_shell_image")
}

fn evaluate_host_shell_image(
    explicit_image: Option<&str>,
    strict_image_runtime: bool,
) -> Result<Option<String>, String> {
    let Some(img) = explicit_image.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if strict_image_runtime {
        Err(format!(
            "[shell] Host runtime cannot honor explicit image '{img}' because strict_image_runtime is enabled"
        ))
    } else {
        Ok(Some(format!(
            "[shell] WARNING: Host runtime ignores explicit image '{img}'\n"
        )))
    }
}

// when 条件求值已迁移到 crate::dsl::expr::eval_condition（兼容并增强）
pub(crate) use dsl::expr::eval_condition;

fn finish_shell_output(
    output: std::process::Output,
    environment: &str,
    log: &mut LogCapture,
) -> anyhow::Result<Option<steps::kaniko_build::CommitInfo>> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stdout.is_empty() {
        log.append(&stdout);
    }
    if !stderr.is_empty() {
        log.append(&stderr);
    }
    if !output.status.success() {
        return Err(anyhow::anyhow!(
            "shell failed in environment '{environment}' (exit {:?})",
            output.status.code()
        ));
    }
    Ok(None)
}

/// 主机安装时使用这台机器上已经有的 shell。PATH 里没有 `sh` 时，改用 Git 自带的 sh。
fn host_shell_program() -> std::path::PathBuf {
    if let Some(found) = command_on_path("sh") {
        return found;
    }
    #[cfg(windows)]
    {
        for candidate in [
            r"C:\Program Files\Git\usr\bin\sh.exe",
            r"C:\Program Files\Git\bin\sh.exe",
        ] {
            let path = std::path::PathBuf::from(candidate);
            if path.is_file() {
                return path;
            }
        }
    }
    std::path::PathBuf::from("sh")
}

fn command_on_path(name: &str) -> Option<std::path::PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let direct = dir.join(name);
        if direct.is_file() {
            return Some(direct);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{name}.exe"));
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

/// Pipeline 执行器
pub struct PipelineRunner {
    db: PgPool,
    event_bus: EventBus,
    kube: Option<KubeClient>,
    executor_config: ExecutorConfig,
}

impl PipelineRunner {
    /// 创建执行器
    pub fn new(db: PgPool, event_bus: EventBus) -> Self {
        Self {
            db,
            event_bus,
            kube: None,
            executor_config: ExecutorConfig::default(),
        }
    }

    /// 设置 K8s 客户端
    pub fn with_kube(mut self, kube: KubeClient) -> Self {
        self.kube = Some(kube);
        self
    }

    /// 设置执行器配置
    pub fn with_executor_config(mut self, config: ExecutorConfig) -> Self {
        self.executor_config = config;
        self
    }

    /// 执行一个构建（全新构建入口）
    ///
    /// 构建初始 env（注入用户参数 + 内置变量），从第 0 步开始执行。
    /// 在执行前会先调用 `dsl::expand::expand_for_each` 把所有 `ForEach` 展开为普通步骤。
    pub async fn run(
        &self,
        build_id: Uuid,
        pipeline_def: &PipelineDef,
        branch: &str,
        cancel_rx: Option<watch::Receiver<bool>>,
    ) -> anyhow::Result<()> {
        // 全局环境变量（跨步骤持久）
        let mut env = pipeline_def.env.clone().unwrap_or_default();

        // 兜底注入流水线声明的 params 默认值（先于 builds.params，确保 Webhook 等路径也有默认值）
        for param in &pipeline_def.params {
            if let Some(default_val) = &param.default {
                env.insert(param.name.clone(), default_val.clone());
            }
        }

        // 注入用户参数（先于内置变量，防止覆盖保留字）
        if let Ok((params_json,)) = sqlx::query_as::<_, (serde_json::Value,)>(
            "SELECT params FROM builds WHERE id = $1"
        ).bind(build_id).fetch_one(&self.db).await {
            if let Some(obj) = params_json.as_object() {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        env.insert(k.clone(), s.to_string());
                    }
                }
            }
        }

        // 注入内置变量（后注入，内置优先）
        env.insert("TIMESTAMP".to_string(), chrono::Utc::now().format("%Y%m%d%H%M%S").to_string());
        env.insert("BRANCH".to_string(), branch.to_string());
        if let Ok((build_number,)) = sqlx::query_as::<_, (i32,)>(
            "SELECT number FROM builds WHERE id = $1"
        ).bind(build_id).fetch_one(&self.db).await {
            env.insert("BUILD_NUMBER".to_string(), build_number.to_string());
        }

        self.run_from(build_id, pipeline_def, branch, 0, env, cancel_rx).await?;
        Ok(())
    }

    /// 恢复一个挂起的构建（审批通过后由 worker 续跑）
    ///
    /// 从持久化的 env 快照与 paused_step_order 恢复，绝不重算 TIMESTAMP/COMMIT_SHA。
    pub async fn resume(
        &self,
        build_id: Uuid,
        pipeline_def: &PipelineDef,
        branch: &str,
        cancel_rx: Option<watch::Receiver<bool>>,
    ) -> anyhow::Result<()> {
        let row = sqlx::query_as::<_, (Option<serde_json::Value>, Option<i16>)>(
            "SELECT resume_state, paused_step_order FROM builds WHERE id = $1"
        ).bind(build_id).fetch_one(&self.db).await?;
        let env: HashMap<String, String> = row.0
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let start = row.1.unwrap_or(0).max(0) as usize;
        info!(build_id = %build_id, start_index = start, "Resuming suspended build");
        self.run_from(build_id, pipeline_def, branch, start, env, cancel_rx).await?;
        Ok(())
    }

    /// 从指定步骤索引开始执行（支持 suspend/resume）
    async fn run_from(
        &self,
        build_id: Uuid,
        pipeline_def: &PipelineDef,
        branch: &str,
        start_index: usize,
        mut env: HashMap<String, String>,
        cancel_rx: Option<watch::Receiver<bool>>,
    ) -> anyhow::Result<RunOutcome> {
        info!(build_id = %build_id, pipeline = %pipeline_def.name, start_index, "Starting pipeline execution");

        let project_id = self.resolve_build_project_id(build_id).await?;
        let masker = SecretMasker::new();

        // 发布构建开始事件（状态已由 worker 通过乐观锁更新为 running）
        self.event_bus.publish(PipelineEvent::BuildStarted { build_id });

        // 先把 for_each 展开为普通步骤列表（runner 不感知循环）
        let expanded_steps = dsl::expand::expand_for_each(pipeline_def.steps.clone(), &env)
            .map_err(|e| anyhow::anyhow!("for_each expansion failed: {}", e))?;

        // 构造主流程有效取消信号：同时响应外部 cancel_rx 与流水线总超时 timeout_secs
        let (eff_tx, eff_rx) = watch::channel(
            cancel_rx.as_ref().is_some_and(|rx| *rx.borrow())
        );
        let timed_out_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut guard_tasks: Vec<tokio::task::JoinHandle<()>> = Vec::new();

        if let Some(outer_rx) = cancel_rx.clone() {
            let tx = eff_tx.clone();
            let mut rx = outer_rx;
            guard_tasks.push(tokio::spawn(async move {
                loop {
                    if *rx.borrow() {
                        let _ = tx.send(true);
                        break;
                    }
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            }));
        }

        if let Some(timeout_secs) = pipeline_def.timeout_secs {
            let tx = eff_tx.clone();
            let flag = timed_out_flag.clone();
            let pipeline_name = pipeline_def.name.clone();
            guard_tasks.push(tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(timeout_secs)).await;
                tracing::warn!(
                    build_id = %build_id,
                    pipeline = %pipeline_name,
                    timeout_secs,
                    "Pipeline exceeded total timeout_secs; signalling cancellation"
                );
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = tx.send(true);
            }));
        }

        let (effective_executor_config, toolchain_baseline) =
            self.load_effective_toolchain().await;

        let run_settings = PipelineRunSettings {
            environment: pipeline_def.effective_build_cluster().map(str::to_string),
            strict_image_runtime: pipeline_def.strict_image_runtime,
            default_image: pipeline_def.default_image.clone(),
            executor_config: effective_executor_config,
            toolchain_baseline,
            cleanup_pvcs: Arc::new(Mutex::new(Vec::new())),
            cleanup_s3_keys: Arc::new(Mutex::new(Vec::new())),
        };

        // 执行主步骤（带可选硬性超时保护，避免忽略 cancel_rx 的步骤永久阻塞）
        let main_future = self.run_main_steps(
            build_id,
            project_id,
            &masker,
            &expanded_steps,
            start_index,
            &mut env,
            branch,
            Some(&eff_rx),
            &run_settings,
        );
        let main_res = if let Some(timeout_secs) = pipeline_def.timeout_secs {
            // 给响应 eff_rx 的步骤留 5 秒清理宽限期
            let hard_limit = std::time::Duration::from_secs(timeout_secs.saturating_add(5));
            match tokio::time::timeout(hard_limit, main_future).await {
                Ok(res) => res?,
                Err(_) => {
                    timed_out_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    let _ = eff_tx.send(true);
                    MainLoopOutcome { success: false, suspended_next: None }
                }
            }
        } else {
            main_future.await?
        };

        for handle in guard_tasks {
            handle.abort();
        }

        if let Some(next_step) = main_res.suspended_next {
            return Ok(RunOutcome::Suspended { next_step });
        }

        let external_cancelled = cancel_rx.as_ref().is_some_and(|rx| *rx.borrow());
        let timed_out = timed_out_flag.load(std::sync::atomic::Ordering::SeqCst);
        let main_success = main_res.success && !external_cancelled && !timed_out;

        // 执行 post 钩子（on_success / on_failure，随后无条件执行 always）
        if let Some(post) = &pipeline_def.post {
            let mut post_env = env.clone();
            let build_status_str = if external_cancelled {
                "cancelled"
            } else if main_success {
                "success"
            } else {
                "failed"
            };
            post_env
                .entry("BUILD_STATUS".to_string())
                .or_insert_with(|| build_status_str.to_string());

            if main_success && !post.on_success.is_empty() {
                let _ = self
                    .run_post_phase(
                        build_id,
                        project_id,
                        &masker,
                        "on_success",
                        &post.on_success,
                        &mut post_env,
                        branch,
                        cancel_rx.as_ref(),
                        &run_settings,
                    )
                    .await;
            } else if !main_success && !post.on_failure.is_empty() {
                // 若外部取消或超时，给 post.on_failure 60 秒清理窗口，避免立即再次中止
                let fut = self.run_post_phase(
                    build_id,
                    project_id,
                    &masker,
                    "on_failure",
                    &post.on_failure,
                    &mut post_env,
                    branch,
                    if external_cancelled || timed_out { None } else { cancel_rx.as_ref() },
                    &run_settings,
                );
                if external_cancelled || timed_out {
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(60), fut).await;
                } else {
                    let _ = fut.await;
                }
            }

            if !post.always.is_empty() {
                let always_fut = self.run_post_phase(
                    build_id,
                    project_id,
                    &masker,
                    "always",
                    &post.always,
                    &mut post_env,
                    branch,
                    None,
                    &run_settings,
                );
                if external_cancelled || timed_out {
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(60), always_fut).await;
                } else {
                    let _ = always_fut.await;
                }
            }
        }

        // 更新构建最终状态（post 完成后再发 BuildFinished）
        let final_status = if external_cancelled {
            BuildStatus::Cancelled
        } else if main_success {
            BuildStatus::Success
        } else {
            BuildStatus::Failed
        };
        self.cleanup_build_remote_workspaces(
            build_id,
            Some(project_id),
            &masker,
            main_success,
            &run_settings,
        )
        .await;
        self.update_build_status(build_id, final_status).await?;
        self.event_bus.publish(PipelineEvent::BuildFinished { build_id, success: main_success });

        // 发送构建通知（如果配置了 notification_url）
        self.send_build_notification(build_id, &pipeline_def.name, final_status, &env).await;

        info!(build_id = %build_id, status = %final_status, timed_out, "Pipeline execution finished");
        Ok(RunOutcome::Completed(main_success))
    }

    async fn run_main_steps(
        &self,
        build_id: Uuid,
        project_id: Uuid,
        masker: &SecretMasker,
        expanded_steps: &[StepDef],
        start_index: usize,
        env: &mut HashMap<String, String>,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        run_settings: &PipelineRunSettings,
    ) -> anyhow::Result<MainLoopOutcome> {
        let mut success = true;
        let mut i = start_index;
        while i < expanded_steps.len() {
            // 检查取消或超时信号
            if let Some(rx) = cancel_rx {
                if *rx.borrow() {
                    info!(build_id = %build_id, "Build stopped before step {}", expanded_steps[i].name());
                    return Ok(MainLoopOutcome { success: false, suspended_next: None });
                }
            }

            let step = &expanded_steps[i];
            let group = step.parallel_group();

            // 收集同一并行组的连续步骤
            let mut group_steps = vec![(i, step)];
            if let Some(group_name) = group {
                let mut j = i + 1;
                while j < expanded_steps.len() {
                    if expanded_steps[j].parallel_group() == Some(group_name) {
                        group_steps.push((j, &expanded_steps[j]));
                        j += 1;
                    } else {
                        break;
                    }
                }
                i = j;
            } else {
                i += 1;
            }

            if group_steps.len() == 1 {
                // 单步骤顺序执行
                let (idx, step) = group_steps[0];

                // when 条件求值
                match self.check_when(build_id, step, idx as i16, env).await {
                    WhenResult::Run => {}
                    WhenResult::Skip => continue,
                    WhenResult::Error(e) => {
                        error!(build_id = %build_id, step = %step.name(), "when condition error: {}", e);
                        self.update_step_status(build_id, step.name(), "failed").await?;
                        self.event_bus.publish(PipelineEvent::StepFinished {
                            build_id, step_name: step.name().to_string(), success: false,
                        });
                        success = false;
                        break;
                    }
                }

                // manual_approval：suspend-to-DB
                if let StepDef::ManualApproval {
                    name,
                    prompt,
                    timeout_secs,
                    notify_url,
                    notify_channel,
                    ..
                } = step
                {
                    if self.approval_done(build_id, name).await {
                        // 已审批通过（恢复路径），跳过 continue
                        continue;
                    }
                    self.suspend_for_approval(
                        build_id,
                        name,
                        idx as i16,
                        env,
                        prompt.clone(),
                        *timeout_secs,
                        notify_url.clone(),
                        *notify_channel,
                    )
                    .await?;
                    info!(build_id = %build_id, step = %name, timeout_secs = ?timeout_secs, "Suspended for manual approval");
                    return Ok(MainLoopOutcome { success: true, suspended_next: Some(idx) });
                }

                let step_result = self.execute_single_step(
                    build_id,
                    Some(project_id),
                    masker,
                    step,
                    idx as i16,
                    env,
                    branch,
                    cancel_rx,
                    run_settings,
                ).await;
                match step_result {
                    Ok(commit_info) => {
                        if let Some(info) = commit_info {
                            env.insert("COMMIT_SHA".to_string(), info.sha.clone());
                            env.insert("COMMIT_SHA_SHORT".to_string(), info.sha.chars().take(8).collect());
                            env.insert("COMMIT_MSG".to_string(), info.message.clone());
                            let _ = sqlx::query("UPDATE builds SET commit_sha = $1, commit_msg = $2 WHERE id = $3")
                                .bind(&info.sha).bind(&info.message).bind(build_id)
                                .execute(&self.db).await;
                        }
                    }
                    Err(_) => {
                        if step.continue_on_error() {
                            info!(build_id = %build_id, step = %step.name(), "Step failed but continue_on_error=true");
                        } else {
                            success = false;
                            break;
                        }
                    }
                }
            } else {
                // 并行执行同组步骤
                info!(build_id = %build_id, group = ?group, count = group_steps.len(), "Executing parallel group");

                // 先处理 when 跳过；when 求值错误直接失败整个构建
                let mut runnable: Vec<(usize, &StepDef)> = Vec::new();
                let mut when_error = false;
                for (idx, step) in &group_steps {
                    match self.check_when(build_id, step, *idx as i16, env).await {
                        WhenResult::Run => runnable.push((*idx, *step)),
                        WhenResult::Skip => {}
                        WhenResult::Error(e) => {
                            error!(build_id = %build_id, step = %step.name(), "when condition error: {}", e);
                            self.update_step_status(build_id, step.name(), "failed").await?;
                            when_error = true;
                        }
                    }
                }
                if when_error {
                    success = false;
                    break;
                }

                // continue_on_error 查询表
                let coe: HashMap<String, bool> = runnable.iter()
                    .map(|(_, s)| (s.name().to_string(), s.continue_on_error()))
                    .collect();

                let mut set = tokio::task::JoinSet::new();
                for (idx, step) in &runnable {
                    let step_name = step.name().to_string();
                    let step_order = *idx as i16;
                    self.update_step_status(build_id, &step_name, "running").await?;
                    self.event_bus.publish(PipelineEvent::StepStarted {
                        build_id,
                        step_name: step_name.clone(),
                        step_order,
                    });
                }

                for (idx, step) in &runnable {
                    let step_name = step.name().to_string();
                    let step_order = *idx as i16;
                    let db = self.db.clone();
                    let event_bus = self.event_bus.clone();
                    let kube = self.kube.clone();
                    let executor_config = self.executor_config.clone();
                    let env_clone = env.clone();
                    let branch_str = branch.to_string();
                    let step_clone = (*step).clone();
                    let cancel_clone = cancel_rx.cloned();
                    let settings_clone = run_settings.clone();
                    let masker_clone = masker.clone();

                    set.spawn(async move {
                        let runner = PipelineRunner { db, event_bus, kube, executor_config };
                        let mut log_capture = LogCapture::with_masker(
                            build_id,
                            step_name.clone(),
                            runner.event_bus.clone(),
                            masker_clone.clone(),
                        );
                        let (result, attempts) = runner.execute_step_with_retries(
                            build_id,
                            Some(project_id),
                            &masker_clone,
                            &step_clone,
                            &env_clone,
                            &mut log_capture,
                            &branch_str,
                            cancel_clone.as_ref(),
                            &settings_clone,
                        ).await;
                        log_capture.flush();
                        // 持久化日志
                        let _ = sqlx::query("UPDATE build_steps SET log_output = $1 WHERE build_id = $2 AND step_name = $3")
                            .bind(log_capture.full_log()).bind(build_id).bind(&step_name)
                            .execute(&runner.db).await;
                        (step_name, step_order, result, attempts)
                    });
                }

                // 收集结果
                let mut group_success = true;
                while let Some(join_result) = set.join_next().await {
                    match join_result {
                        Ok((step_name, _step_order, Ok(commit_info), attempts)) => {
                            if let Some(info) = commit_info {
                                env.insert("COMMIT_SHA".to_string(), info.sha.clone());
                                env.insert("COMMIT_SHA_SHORT".to_string(), info.sha.chars().take(8).collect());
                                let _ = sqlx::query("UPDATE builds SET commit_sha = $1, commit_msg = $2 WHERE id = $3")
                                    .bind(&info.sha).bind(&info.message).bind(build_id)
                                    .execute(&self.db).await;
                            }
                            if attempts > 1 {
                                let metadata = serde_json::json!({ "attempts": attempts });
                                let _ = sqlx::query("UPDATE build_steps SET metadata = $1 WHERE build_id = $2 AND step_name = $3")
                                    .bind(&metadata).bind(build_id).bind(&step_name)
                                    .execute(&self.db).await;
                            }
                            self.update_step_status(build_id, &step_name, "success").await?;
                            self.event_bus.publish(PipelineEvent::StepFinished { build_id, step_name, success: true });
                        }
                        Ok((step_name, _step_order, Err(e), attempts)) => {
                            error!(build_id = %build_id, step = %step_name, attempts, error = %e, "Parallel step failed");
                            let metadata = serde_json::json!({ "error": e.to_string(), "attempts": attempts });
                            let _ = sqlx::query("UPDATE build_steps SET metadata = $1 WHERE build_id = $2 AND step_name = $3")
                                .bind(&metadata).bind(build_id).bind(&step_name)
                                .execute(&self.db).await;
                            self.update_step_status(build_id, &step_name, "failed").await?;
                            self.event_bus.publish(PipelineEvent::StepFinished { build_id, step_name: step_name.clone(), success: false });
                            // continue_on_error 的步骤失败不拖垮整组
                            if !coe.get(&step_name).copied().unwrap_or(false) {
                                group_success = false;
                            }
                        }
                        Err(join_err) => {
                            error!(build_id = %build_id, "Parallel step task panicked: {}", join_err);
                            group_success = false;
                        }
                    }
                }

                if !group_success {
                    success = false;
                    break;
                }
            }
        }

        Ok(MainLoopOutcome { success, suspended_next: None })
    }

    /// 执行单个 post 阶段（`on_success` / `on_failure` / `always`），步骤自动补全为 `post:<phase>:<name>`
    async fn run_post_phase(
        &self,
        build_id: Uuid,
        project_id: Uuid,
        masker: &SecretMasker,
        phase: &str,
        steps: &[StepDef],
        env: &mut HashMap<String, String>,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        run_settings: &PipelineRunSettings,
    ) -> anyhow::Result<bool> {
        let mut expanded = dsl::expand::expand_for_each(steps.to_vec(), env)
            .map_err(|e| anyhow::anyhow!("post.{} for_each expansion failed: {}", phase, e))?;
        for step in &mut expanded {
            let prefixed = format!("post:{}:{}", phase, step.name());
            step.set_name(prefixed);
        }

        let max_order: Option<i16> = sqlx::query_scalar(
            "SELECT MAX(step_order) FROM build_steps WHERE build_id = $1"
        )
        .bind(build_id)
        .fetch_one(&self.db)
        .await
        .unwrap_or(None);
        let base_order = max_order.map(|o| o.saturating_add(1)).unwrap_or(0);

        let mut all_ok = true;
        for (offset, step) in expanded.iter().enumerate() {
            let order = base_order.saturating_add(offset as i16);
            match self.check_when(build_id, step, order, env).await {
                WhenResult::Run => {}
                WhenResult::Skip => continue,
                WhenResult::Error(e) => {
                    error!(build_id = %build_id, step = %step.name(), "post.{} when condition error: {}", phase, e);
                    let _ = self.ensure_build_step_row(build_id, step.name(), step.step_type()).await;
                    let _ = self.update_step_status(build_id, step.name(), "failed").await;
                    self.event_bus.publish(PipelineEvent::StepFinished {
                        build_id,
                        step_name: step.name().to_string(),
                        success: false,
                    });
                    all_ok = false;
                    if phase != "always" {
                        break;
                    }
                    continue;
                }
            }
            if let Err(e) = self
                .execute_single_step(
                    build_id,
                    Some(project_id),
                    masker,
                    step,
                    order,
                    env,
                    branch,
                    cancel_rx,
                    run_settings,
                )
                .await
            {
                tracing::warn!(build_id = %build_id, phase, step = %step.name(), "post step failed: {}", e);
                all_ok = false;
                if !step.continue_on_error() && phase != "always" {
                    break;
                }
            }
        }
        Ok(all_ok)
    }

    /// 求值步骤的 when 条件；为假时标记 skipped 并发事件
    async fn check_when(
        &self,
        build_id: Uuid,
        step: &StepDef,
        step_order: i16,
        env: &HashMap<String, String>,
    ) -> WhenResult {
        let expr = match step.when() {
            Some(e) => e,
            None => return WhenResult::Run,
        };
        match eval_condition(expr, env) {
            Ok(true) => WhenResult::Run,
            Ok(false) => {
                let _ = self.ensure_build_step_row(build_id, step.name(), step.step_type()).await;
                let _ = self.update_step_status(build_id, step.name(), "skipped").await;
                self.event_bus.publish(PipelineEvent::StepSkipped {
                    build_id,
                    step_name: step.name().to_string(),
                    step_order,
                });
                WhenResult::Skip
            }
            Err(e) => WhenResult::Error(e),
        }
    }

    /// 判断某审批步骤是否已通过（恢复路径用）
    async fn approval_done(&self, build_id: Uuid, step_name: &str) -> bool {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT status FROM build_steps WHERE build_id = $1 AND step_name = $2"
        ).bind(build_id).bind(step_name).fetch_optional(&self.db).await.unwrap_or(None);
        matches!(row, Some((s,)) if s == "success")
    }

    /// 为人工审批持久化检查点并置构建为 waiting（suspend-to-DB）
    async fn suspend_for_approval(
        &self,
        build_id: Uuid,
        step_name: &str,
        step_order: i16,
        env: &HashMap<String, String>,
        prompt: Option<String>,
        timeout_secs: Option<u64>,
        notify_url: Option<String>,
        notify_channel: NotificationChannel,
    ) -> anyhow::Result<()> {
        let prompt = prompt.map(|p| substitute_env(&p, env));
        let deadline = timeout_secs.map(|secs| {
            chrono::Utc::now() + chrono::Duration::seconds(secs.min(365 * 86400) as i64)
        });

        let mut step_meta = serde_json::Map::new();
        if let Some(ref p) = prompt {
            step_meta.insert("prompt".to_string(), serde_json::json!(p));
        }
        if let Some(secs) = timeout_secs {
            step_meta.insert("timeout_secs".to_string(), serde_json::json!(secs));
        }
        if let Some(dl) = deadline {
            step_meta.insert("approval_deadline".to_string(), serde_json::json!(dl.to_rfc3339()));
        }
        let step_meta_val = serde_json::Value::Object(step_meta);

        let snapshot = serde_json::to_value(env).unwrap_or_else(|_| serde_json::json!({}));
        sqlx::query(
            "UPDATE builds SET resume_state = $1, paused_step_order = $2, status = 'waiting' WHERE id = $3"
        )
        .bind(&snapshot)
        .bind(step_order)
        .bind(build_id)
        .execute(&self.db)
        .await?;
        sqlx::query(
            "UPDATE build_steps \
             SET status = 'waiting', \
                 started_at = COALESCE(started_at, now()), \
                 metadata = COALESCE(metadata, '{}'::jsonb) || $1::jsonb \
             WHERE build_id = $2 AND step_name = $3"
        )
        .bind(&step_meta_val)
        .bind(build_id)
        .bind(step_name)
        .execute(&self.db)
        .await?;
        self.event_bus.publish(PipelineEvent::StepWaiting {
            build_id,
            step_name: step_name.to_string(),
            step_order,
            prompt: prompt.clone(),
        });

        // 审批挂起通知（优先步骤 notify_url，兜底流水线 notification_url）
        let pipeline_row: Option<(String, String)> = sqlx::query_as(
            "SELECT p.name, p.notification_url FROM pipelines p JOIN builds b ON b.pipeline_id = p.id WHERE b.id = $1"
        )
        .bind(build_id)
        .fetch_optional(&self.db)
        .await
        .unwrap_or(None);

        let (pipeline_name, fallback_url) = pipeline_row
            .map(|(n, u)| (n, Some(u)))
            .unwrap_or_else(|| ("pipeline".to_string(), None));

        let resolved_notify_url = notify_url
            .map(|u| substitute_env(&u, env))
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .or_else(|| fallback_url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()));

        if let Some(target_url) = resolved_notify_url {
            let build_number = env.get("BUILD_NUMBER").map(String::as_str).unwrap_or("?");
            let title = format!("[SunMao] 等待人工审批: {} #{}", pipeline_name, build_number);
            let mut lines = vec![
                format!("**流水线**: {}", pipeline_name),
                format!("**构建号**: #{}", build_number),
                format!("**审批步骤**: {}", step_name),
            ];
            if let Some(ref p) = prompt {
                if !p.trim().is_empty() {
                    lines.push(format!("**审批说明**: {}", p.trim()));
                }
            }
            if let Some(dl) = deadline {
                lines.push(format!("**审批截止**: {}", dl.format("%Y-%m-%d %H:%M:%S UTC")));
            }
            let message = lines.join("\n");
            steps::notification::send_card_best_effort(
                &target_url,
                notify_channel,
                &title,
                &message,
                None,
            )
            .await;
        }

        Ok(())
    }

    /// 执行单个步骤（包含状态更新、日志、错误处理）
    async fn execute_single_step(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        step: &StepDef,
        step_order: i16,
        env: &HashMap<String, String>,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        run_settings: &PipelineRunSettings,
    ) -> anyhow::Result<Option<steps::kaniko_build::CommitInfo>> {
        let step_name = step.name().to_string();
        info!(build_id = %build_id, step = %step_name, "Executing step");

        self.ensure_build_step_row(build_id, &step_name, step.step_type()).await?;
        self.update_step_status(build_id, &step_name, "running").await?;
        self.event_bus.publish(PipelineEvent::StepStarted {
            build_id,
            step_name: step_name.clone(),
            step_order,
        });

        let mut log_capture = LogCapture::with_masker(
            build_id,
            step_name.clone(),
            self.event_bus.clone(),
            masker.clone(),
        );
        if let Some(loop_idx) = env.get("loop_index") {
            log_capture.append(&format!("── 迭代 #{} (loop_index={}) ──\n", loop_idx, loop_idx));
        }
        let (result, attempts) = self
            .execute_step_with_retries(
                build_id,
                project_id,
                masker,
                step,
                env,
                &mut log_capture,
                branch,
                cancel_rx,
                run_settings,
            )
            .await;
        log_capture.flush();
        self.persist_step_log(build_id, &step_name, log_capture.full_log()).await;

        match result {
            Ok(commit_info) => {
                info!(build_id = %build_id, step = %step_name, attempts, "Step completed successfully");
                if attempts > 1 {
                    let metadata = serde_json::json!({ "attempts": attempts });
                    let _ = sqlx::query(
                        "UPDATE build_steps SET metadata = $1 WHERE build_id = $2 AND step_name = $3"
                    )
                    .bind(&metadata).bind(build_id).bind(&step_name)
                    .execute(&self.db).await;
                }
                self.update_step_status(build_id, &step_name, "success").await?;
                self.event_bus.publish(PipelineEvent::StepFinished {
                    build_id,
                    step_name,
                    success: true,
                });
                Ok(commit_info)
            }
            Err(e) => {
                error!(build_id = %build_id, step = %step_name, attempts, error = %e, "Step failed");
                let metadata = serde_json::json!({ "error": e.to_string(), "attempts": attempts });
                let _ = sqlx::query(
                    "UPDATE build_steps SET metadata = $1 WHERE build_id = $2 AND step_name = $3"
                )
                .bind(&metadata).bind(build_id).bind(&step_name)
                .execute(&self.db).await;
                self.update_step_status(build_id, &step_name, "failed").await?;
                self.event_bus.publish(PipelineEvent::StepFinished {
                    build_id,
                    step_name,
                    success: false,
                });
                Err(e)
            }
        }
    }

    /// 取消感知的重试等待，正常完成返回 true，被取消或超时返回 false
    async fn sleep_or_cancel(secs: u64, cancel_rx: Option<&watch::Receiver<bool>>) -> bool {
        let sleep = tokio::time::sleep(std::time::Duration::from_secs(secs));
        let Some(rx_ref) = cancel_rx else {
            sleep.await;
            return true;
        };
        if *rx_ref.borrow() {
            return false;
        }
        let mut rx = rx_ref.clone();
        tokio::select! {
            _ = sleep => true,
            _ = async {
                loop {
                    if *rx.borrow() {
                        break;
                    }
                    if rx.changed().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
            } => false,
        }
    }

    /// 带重试循环执行底层步骤，返回 `(Result, attempts_count)`
    async fn execute_step_with_retries(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        step: &StepDef,
        env: &HashMap<String, String>,
        log: &mut LogCapture,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        run_settings: &PipelineRunSettings,
    ) -> (anyhow::Result<Option<steps::kaniko_build::CommitInfo>>, u32) {
        let max_retries = step.retries().min(5) as u32;
        let total_attempts = max_retries + 1;
        let delay_secs = step.retry_delay_secs();
        let mut attempts: u32 = 0;

        for attempt in 0..=max_retries {
            if cancel_rx.is_some_and(|rx| *rx.borrow()) {
                return (
                    Err(anyhow::anyhow!("step cancelled before attempt {}", attempt + 1)),
                    attempts,
                );
            }
            attempts = attempt + 1;
            if attempt > 0 {
                log.append(&format!(
                    "\n── 重试 #{}/{} (step={}) ──\n",
                    attempts,
                    total_attempts,
                    step.name()
                ));
            }
            match self
                .execute_step(
                    build_id,
                    project_id,
                    masker,
                    step,
                    env,
                    log,
                    branch,
                    cancel_rx,
                    run_settings,
                )
                .await
            {
                Ok(info) => return (Ok(info), attempts),
                Err(e) => {
                    if attempt < max_retries && !cancel_rx.is_some_and(|rx| *rx.borrow()) {
                        log.append(&format!(
                            "[retry] Attempt {}/{} failed: {}. Waiting {}s before retry...\n",
                            attempts, total_attempts, e, delay_secs
                        ));
                        if !Self::sleep_or_cancel(delay_secs, cancel_rx).await {
                            return (
                                Err(anyhow::anyhow!(
                                    "retry aborted due to cancellation/timeout (last error: {})",
                                    e
                                )),
                                attempts,
                            );
                        }
                    } else {
                        return (Err(e), attempts);
                    }
                }
            }
        }
        unreachable!("loop guarantees return on attempt == max_retries")
    }

    /// 执行单个步骤（底层）
    async fn execute_step(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        step: &StepDef,
        env: &HashMap<String, String>,
        log: &mut LogCapture,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        run_settings: &PipelineRunSettings,
    ) -> anyhow::Result<Option<steps::kaniko_build::CommitInfo>> {
        match step {
            StepDef::GitClone { name: _, url, branch: step_branch, credential, .. } => {
                let work_dir = format!("{}/{}", run_settings.executor_config.work_dir, build_id);
                let mut url = substitute_env(url, env);
                let effective_branch = step_branch.clone().unwrap_or_else(|| branch.to_string());
                let effective_branch = substitute_env(&effective_branch, env);
                let provider_tls = self.load_project_git_provider_tls(build_id).await?;
                let mut cred = match credential {
                    Some(c) if !c.trim().is_empty() => {
                        Some(self.load_git_credential(build_id, project_id, masker, &substitute_env(c, env)).await?)
                    }
                    _ => self.load_project_git_credential(build_id, project_id, masker).await?,
                };
                if let Some((ca_cert, tls_verify)) = provider_tls {
                    let target = cred.get_or_insert_with(steps::git_clone::GitCredential::default);
                    if target.ca_cert.is_none() {
                        target.ca_cert = ca_cert;
                    }
                    if !tls_verify {
                        target.tls_verify = false;
                    }
                } else if cred.as_ref().is_some_and(|c| c.ca_cert.is_none()) {
                    // 无关联 git_provider 时使用默认 tls_verify=true
                }
                if url.trim().is_empty() {
                    if let Some(repo_url) = self.load_project_repo_url(build_id).await? {
                        url = repo_url;
                    }
                }
                let commit_info = steps::git_clone::execute(
                    &url,
                    Some(&effective_branch),
                    &work_dir,
                    cred.as_ref(),
                    log,
                )
                .await?;
                Ok(commit_info)
            }
            StepDef::KanikoBuild { name: _, dockerfile, context, destination, registry, credential, resources, timeout_secs, workspace, .. } => {
                let dockerfile = substitute_env(dockerfile, env);
                let context = substitute_env(context, env);
                let destination = substitute_env(destination, env);
                let explicit_registry = registry
                    .as_deref()
                    .map(|r| substitute_env(r, env))
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty());
                let explicit_cred = credential
                    .as_deref()
                    .map(|c| substitute_env(c, env))
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty());
                let registered = self.load_execution_environments().await?;
                let requested = run_settings.environment.as_deref().map(str::trim).filter(|value| !value.is_empty());
                let capabilities = crate::clients::docker::DeploymentCapabilities {
                    kubernetes: self.kube.is_some(),
                    local_docker: crate::clients::docker::local_docker_available().await,
                };
                let mut choice = crate::clients::docker::select_runtime(requested, &registered, capabilities)
                    .map_err(|err| anyhow::anyhow!(err))?;
                let env_name_for_img = chosen_env_name(&choice, requested).map(str::to_string);
                let tier = if matches!(choice, crate::clients::docker::RuntimeChoice::Kubernetes { .. }) { "k8s" } else { "docker" };
                let env_ctx = self
                    .load_env_image_context(build_id, project_id, masker, tier, env_name_for_img.as_deref(), &run_settings.toolchain_baseline)
                    .await?;
                let explicit_reg_res = if let Some(ref reg_name) = explicit_registry {
                    Some(self.resolve_artifact_registry(build_id, project_id, masker, reg_name).await?)
                } else {
                    None
                };
                let dest_res = self
                    .resolve_step_image(
                        build_id,
                        project_id,
                        masker,
                        &env_ctx,
                        &destination,
                        explicit_reg_res.as_ref(),
                        explicit_cred.as_deref(),
                        None,
                    )
                    .await?;
                let effective_dest = dest_res.resolved.effective_image.clone();
                if matches!(
                    choice,
                    crate::clients::docker::RuntimeChoice::LocalDocker
                        | crate::clients::docker::RuntimeChoice::RemoteDocker { .. }
                ) {
                    log.append(&format!("[docker] {}\n", dest_res.resolved.log_line()));
                    log.append(&format!("[docker] build {effective_dest}\n"));
                    let auth_ctx = self
                        .prepare_docker_runtime(build_id, project_id, masker, &registered, &mut choice, log)
                        .await?;
                    let work_dir = format!("{}/{}", run_settings.executor_config.work_dir, build_id);
                    let dockerfile_path = if std::path::Path::new(&dockerfile).is_absolute() {
                        dockerfile.clone()
                    } else {
                        format!("{work_dir}/{dockerfile}")
                    };
                    let context_path = if std::path::Path::new(&context).is_absolute() {
                        context.clone()
                    } else {
                        format!("{work_dir}/{context}")
                    };
                    let (build, push) = crate::clients::docker::plan_image_build(
                        &choice,
                        &dockerfile_path,
                        &context_path,
                        &effective_dest,
                    )
                    .map_err(|err| anyhow::anyhow!(err))?;
                    let built = crate::clients::docker::run_planned(&build, auth_ctx.as_ref(), log).await?;
                    finish_shell_output(built, "docker build", log)?;

                    if let Some((reg_host, username, password)) = dest_res.auth.clone() {
                        if push.adapter.is_ssh_cli() {
                            let pushed = crate::clients::docker::run_ssh_cli_with_ephemeral_auth(
                                &push,
                                auth_ctx.as_ref(),
                                &reg_host,
                                &username,
                                &password,
                                log,
                            )
                            .await?;
                            return finish_shell_output(pushed, "docker push", log);
                        }
                        let login = crate::clients::docker::plan_docker_login(&choice, &reg_host, &username)
                            .map_err(|err| anyhow::anyhow!(err))?;
                        let logged = crate::clients::docker::run_with_secret_stdin(&login, auth_ctx.as_ref(), &password, log).await?;
                        finish_shell_output(logged, "docker login", log)?;
                    }
                    let pushed = crate::clients::docker::run_planned(&push, auth_ctx.as_ref(), log).await?;
                    return finish_shell_output(pushed, "docker push", log);
                }
                if matches!(choice, crate::clients::docker::RuntimeChoice::Host) {
                    return Err(anyhow::anyhow!(
                        "image build needs Docker or Kubernetes, host environment cannot build images"
                    ));
                }

                let (ext_cred_id, ext_namespace, env_name) = match &choice {
                    crate::clients::docker::RuntimeChoice::Kubernetes {
                        name,
                        credential_id,
                        namespace,
                    } => (credential_id.clone(), namespace.clone(), name.clone()),
                    _ => (None, None, None),
                };

                let ext_kube;
                let kube = if let Some(ref cid) = ext_cred_id {
                    log.append(&format!(
                        "[kaniko] execution cluster: external kubernetes {}\n",
                        env_name.as_deref().unwrap_or(cid)
                    ));
                    ext_kube = self.load_kube_client_by_credential_id(build_id, project_id, masker, cid).await?;
                    &ext_kube
                } else {
                    self.kube.as_ref().ok_or_else(|| {
                        anyhow::anyhow!("Kubernetes client not available for Kaniko build")
                    })?
                };

                let target_namespace = ext_namespace
                    .clone()
                    .unwrap_or_else(|| run_settings.executor_config.build_namespace.clone());

                let swr_secret = if env_ctx.profile.image_auth_policy
                    == crate::clients::docker::ImageAuthPolicy::LocalOnly
                {
                    None
                } else {
                    let include_env_bindings = matches!(
                        env_ctx.profile.image_auth_policy,
                        crate::clients::docker::ImageAuthPolicy::AutoByDomain
                            | crate::clients::docker::ImageAuthPolicy::Public
                    );
                    match self
                        .create_merged_registry_secret_with_reg(
                            build_id,
                            project_id,
                            masker,
                            kube,
                            &target_namespace,
                            explicit_reg_res.as_ref(),
                            explicit_cred.as_deref(),
                            env_name.as_deref().or(requested),
                            &effective_dest,
                            include_env_bindings,
                        )
                        .await
                    {
                        Ok(Some(secret_name)) => Some(secret_name),
                        Ok(None) => {
                            let fallback = run_settings.executor_config.image_pull_secret.trim();
                            if !fallback.is_empty() && include_env_bindings {
                                log.append(&format!("[kaniko] using fallback registry secret: {}\n", fallback));
                                Some(fallback.to_string())
                            } else {
                                None
                            }
                        }
                        Err(e) => {
                            let fallback = run_settings.executor_config.image_pull_secret.trim();
                            if !fallback.is_empty() && include_env_bindings {
                                log.append(&format!("[kaniko] using fallback registry secret: {}\n", fallback));
                                Some(fallback.to_string())
                            } else {
                                tracing::warn!("Failed to create registry secret: {}, proceeding without auth", e);
                                None
                            }
                        }
                    }
                };

                let git_repo = if context.starts_with("git://")
                    || (context.starts_with("https://") && context.ends_with(".git"))
                    || (context.starts_with("http://") && context.ends_with(".git"))
                {
                    Some(context.clone())
                } else {
                    None
                };

                let work_dir = format!("{}/{}", run_settings.executor_config.work_dir, build_id);
                let (workspace_mount, workspace_host_path) = if *workspace && git_repo.is_none() {
                    let wm = self
                        .resolve_build_workspace_mount(
                            build_id,
                            project_id,
                            masker,
                            kube,
                            &target_namespace,
                            env_name.as_deref().or(requested),
                            &work_dir,
                            ext_cred_id.is_some(),
                            &run_settings,
                            log,
                        )
                        .await?;
                    let hp = match &wm {
                        Some(crate::workspace::KubeWorkspaceMount::HostPath { host_path, .. }) => Some(host_path.clone()),
                        _ => None,
                    };
                    (wm, hp)
                } else {
                    (None, None)
                };
                let node_name = match &workspace_mount {
                    Some(crate::workspace::KubeWorkspaceMount::HostPath { node_name, .. }) => node_name.clone(),
                    _ => if workspace_host_path.is_some() { pod_node_name() } else { None },
                };

                let mut kaniko_extra_args = Vec::new();
                if let Some(ref reg_res) = explicit_reg_res {
                    if !reg_res.tls_verify {
                        kaniko_extra_args.push("--skip-tls-verify".to_string());
                    }
                } else if env_ctx.registries.iter().any(|r| !r.tls_verify) {
                    kaniko_extra_args.push("--skip-tls-verify".to_string());
                }

                let raw_kaniko = env_ctx
                    .profile
                    .kaniko_image
                    .as_deref()
                    .unwrap_or(&run_settings.executor_config.kaniko_image);
                let kaniko_res = self
                    .resolve_step_image(build_id, project_id, masker, &env_ctx, raw_kaniko, None, None, None)
                    .await?;
                log.append(&format!("[kaniko] {}\n", kaniko_res.resolved.log_line()));

                let resolved_git_image = if git_repo.is_some() {
                    let raw_git = env_ctx
                        .profile
                        .git_clone_image
                        .as_deref()
                        .unwrap_or(&run_settings.executor_config.git_image);
                    let git_res = self
                        .resolve_step_image(build_id, project_id, masker, &env_ctx, raw_git, None, None, None)
                        .await?;
                    log.append(&format!("[kaniko-git] {}\n", git_res.resolved.log_line()));
                    Some(git_res.resolved.effective_image)
                } else {
                    Some(run_settings.executor_config.git_image.clone())
                };
                log.append(&format!("[kaniko-dest] {}\n", dest_res.resolved.log_line()));

                let params = steps::kaniko_build::KanikoBuildParams {
                    build_id,
                    dockerfile: dockerfile.clone(),
                    context: context.clone(),
                    destination: effective_dest.clone(),
                    kaniko_image: kaniko_res.resolved.effective_image,
                    namespace: target_namespace,
                    cpu: resources.as_ref().map(|r| r.cpu.clone()).unwrap_or_else(|| "2".to_string()),
                    memory: resources.as_ref().map(|r| r.memory.clone()).unwrap_or_else(|| "4Gi".to_string()),
                    requests_cpu: resources.as_ref().and_then(|r| r.requests_cpu.clone()),
                    requests_memory: resources.as_ref().and_then(|r| r.requests_memory.clone()),
                    timeout_secs: timeout_secs.unwrap_or(600),
                    branch: branch.to_string(),
                    swr_secret_name: swr_secret,
                    git_repo,
                    git_image: resolved_git_image,
                    workspace_host_path,
                    workspace_mount,
                    extra_args: kaniko_extra_args,
                    node_name,
                };

                let kaniko_result = steps::kaniko_build::execute(kube, &params, log).await;
                let named_cluster = requested.is_some() || ext_cred_id.is_some();
                if kaniko_result.is_ok() || !capabilities.local_docker || named_cluster {
                    return kaniko_result;
                }
                log.append("[docker] kubernetes build failed, falling back to local docker\n");
                    let fallback = crate::clients::docker::RuntimeChoice::LocalDocker;
                    let fallback_auth = self
                        .load_docker_auth_context(build_id, project_id, masker, &fallback)
                        .await?;
                    let dockerfile_path = if std::path::Path::new(&dockerfile).is_absolute() {
                        dockerfile.clone()
                    } else {
                        format!("{work_dir}/{dockerfile}")
                    };
                    let context_path = if std::path::Path::new(&context).is_absolute() {
                        context.clone()
                    } else {
                        format!("{work_dir}/{context}")
                    };
                    let (build, push) = crate::clients::docker::plan_image_build(
                        &fallback,
                        &dockerfile_path,
                        &context_path,
                        &effective_dest,
                    )
                    .map_err(|err| anyhow::anyhow!(err))?;
                    let built = crate::clients::docker::run_planned(&build, fallback_auth.as_ref(), log).await?;
                    finish_shell_output(built, "docker build", log)?;
                    if let Some((reg_host, username, password)) = dest_res.auth {
                        let login = crate::clients::docker::plan_docker_login(&fallback, &reg_host, &username)
                            .map_err(|err| anyhow::anyhow!(err))?;
                        let logged = crate::clients::docker::run_with_secret_stdin(&login, fallback_auth.as_ref(), &password, log).await?;
                        finish_shell_output(logged, "docker login", log)?;
                    }
                    let pushed = crate::clients::docker::run_planned(&push, fallback_auth.as_ref(), log).await?;
                    return finish_shell_output(pushed, "docker push", log);
            }
            StepDef::RenderTemplate { name: _, template, output, vars, .. } => {
                let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);
                let template = substitute_env(template, env);
                let output = substitute_env(output, env);
                let (plain_env, resolved_env_secrets) = self
                    .extract_env_creds(build_id, project_id, masker, env)
                    .await?;
                let mut render_env = plain_env;
                for (k, v) in resolved_env_secrets {
                    render_env.insert(k, v);
                }
                let resolved_vars = if let Some(var_map) = vars {
                    let mut out_vars = HashMap::with_capacity(var_map.len());
                    for (k, v) in var_map {
                        let (rv, _is_sec) = self
                            .resolve_template_and_creds(build_id, project_id, masker, &render_env, v)
                            .await?;
                        out_vars.insert(k.clone(), rv);
                    }
                    Some(out_vars)
                } else {
                    None
                };
                steps::render_template::execute(
                    &work_dir,
                    &template,
                    &output,
                    resolved_vars.as_ref(),
                    &render_env,
                    log,
                )
                .await?;
                Ok(None)
            }
            // ForEach 在 run_from 入口处已被 dsl::expand 展开为普通步骤，
            // 这里不应该再出现；若意外到达视为错误以便尽早暴露问题。
            StepDef::ForEach { name, .. } => {
                Err(anyhow::anyhow!(
                    "for_each step '{}' was not expanded before execution",
                    name
                ))
            }
            StepDef::Print { message, .. } => {
                let text = substitute_env(message, env);
                log.append(&format!("{text}\n"));
                Ok(None)
            }
            StepDef::If { name, condition, then_steps, else_steps, .. } => {
                let taken = eval_condition(condition, env)
                    .map_err(|err| anyhow::anyhow!("if condition error in '{name}': {err}"))?;
                let branch_name = if taken { "then" } else { "else" };
                log.append(&format!("[if] {name} condition '{condition}' -> {branch_name}\n"));
                let (chosen, skipped) = if taken {
                    (then_steps, else_steps)
                } else {
                    (else_steps, then_steps)
                };
                if !skipped.is_empty() {
                    self.mark_steps_skipped(build_id, skipped).await;
                }
                self.run_control_steps(build_id, project_id, masker, chosen, env, branch, cancel_rx, run_settings).await?;
                Ok(None)
            }
            StepDef::While { name, condition, steps, .. } => {
                const MAX_WHILE: usize = 100;
                let mut index = 0usize;
                loop {
                    let mut loop_env = env.clone();
                    loop_env.insert("loop_index".to_string(), index.to_string());
                    let cont = eval_condition(condition, &loop_env)
                        .map_err(|err| anyhow::anyhow!("while condition error in '{name}': {err}"))?;
                    if !cont {
                        log.append(&format!("[while] {name} stopped at loop_index={index}\n"));
                        break;
                    }
                    if index >= MAX_WHILE {
                        return Err(anyhow::anyhow!("while '{name}' exceeded {MAX_WHILE} iterations"));
                    }
                    log.append(&format!("[while] {name} iteration {index}\n"));
                    self.run_control_steps(build_id, project_id, masker, steps, &loop_env, branch, cancel_rx, run_settings).await?;
                    index += 1;
                }
                Ok(None)
            }
            StepDef::ContainerDeploy {
                name,
                image,
                target_cluster,
                container_name,
                ports,
                env: container_env,
                volumes,
                network,
                restart_policy,
                pull_policy,
                registry,
                registry_credential,
                extra_args,
                health_check_secs,
                ..
            } => {
                let image = substitute_env(image, env);
                let container_name = container_name
                    .clone()
                    .map(|value| substitute_env(&value, env))
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| format!("sunmao-{name}"));
                let sub_ports: Vec<String> = ports.iter().map(|p| substitute_env(p, env)).collect();
                let mut sub_env = HashMap::new();
                for (k, v) in container_env {
                    sub_env.insert(substitute_env(k, env), substitute_env(v, env));
                }
                let sub_volumes: Vec<String> = volumes.iter().map(|v| substitute_env(v, env)).collect();
                let sub_network = network
                    .as_deref()
                    .map(|n| substitute_env(n, env))
                    .filter(|n| !n.trim().is_empty());
                let effective_restart = restart_policy
                    .as_deref()
                    .map(|r| substitute_env(r, env))
                    .filter(|r| !r.trim().is_empty())
                    .unwrap_or_else(|| "unless-stopped".to_string());
                let explicit_step_pull = pull_policy
                    .as_deref()
                    .map(|p| substitute_env(p, env))
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty());
                let sub_extra_args: Vec<String> = extra_args.iter().map(|a| substitute_env(a, env)).collect();

                let registered = self.load_execution_environments().await?;
                let req_target = target_cluster
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let requested = req_target
                    .as_deref()
                    .or_else(|| run_settings.environment.as_deref().map(str::trim).filter(|value| !value.is_empty()));
                let mut choice = if let Some(tc) = req_target.as_deref() {
                    self.resolve_target_docker_cluster(tc, &registered)?
                } else {
                    let capabilities = crate::clients::docker::DeploymentCapabilities {
                        kubernetes: false,
                        local_docker: crate::clients::docker::local_docker_available().await,
                    };
                    crate::clients::docker::select_runtime(requested, &registered, capabilities)
                        .map_err(|err| anyhow::anyhow!(err))?
                };
                let auth_ctx = self
                    .prepare_docker_runtime(build_id, project_id, masker, &registered, &mut choice, log)
                    .await?;

                let explicit_deploy_reg = if let Some(rname) = registry
                    .as_deref()
                    .map(|r| substitute_env(r, env))
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
                {
                    Some(self.resolve_artifact_registry(build_id, project_id, masker, &rname).await?)
                } else {
                    None
                };
                let explicit_deploy_cred = registry_credential
                    .as_deref()
                    .map(|c| substitute_env(c, env))
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty());
                let env_name_for_img = chosen_env_name(&choice, requested).map(str::to_string);
                let env_ctx = self
                    .load_env_image_context(build_id, project_id, masker, "docker", env_name_for_img.as_deref(), &run_settings.toolchain_baseline)
                    .await?;
                let compat_pull = explicit_step_pull.as_deref().or_else(|| {
                    if !env_ctx.has_explicit_pull_policy
                        && env_ctx.profile.image_auth_policy != crate::clients::docker::ImageAuthPolicy::LocalOnly
                    {
                        Some("always")
                    } else {
                        None
                    }
                });
                let img_res = self
                    .resolve_step_image(
                        build_id,
                        project_id,
                        masker,
                        &env_ctx,
                        &image,
                        explicit_deploy_reg.as_ref(),
                        explicit_deploy_cred.as_deref(),
                        compat_pull,
                    )
                    .await?;
                log.append(&format!("{}\n", img_res.resolved.log_line()));

                let ready_image = self
                    .ensure_docker_image_ready(&choice, auth_ctx.as_ref(), &img_res, log)
                    .await?;
                let effective_pull = img_res.resolved.effective_pull_policy.as_str().to_string();
                let spec = crate::clients::docker::ContainerDeploySpec {
                    image: ready_image.clone(),
                    container_name: container_name.clone(),
                    ports: sub_ports,
                    env: sub_env,
                    volumes: sub_volumes,
                    network: sub_network,
                    restart_policy: effective_restart,
                    pull_policy: effective_pull,
                    extra_args: sub_extra_args,
                };
                let plans = crate::clients::docker::plan_container_deploy(&choice, &spec)
                    .map_err(|err| anyhow::anyhow!(err))?;

                log.append(&format!("[container_deploy] removing previous container {container_name} if present\n"));
                let rm_out = crate::clients::docker::run_planned(&plans.remove_old, auth_ctx.as_ref(), log).await?;
                if !rm_out.status.success() {
                    let stderr = String::from_utf8_lossy(&rm_out.stderr);
                    if !stderr.contains("No such container") {
                        log.append(&format!("[container_deploy] note on rm -f: {stderr}\n"));
                    }
                }

                log.append(&format!("[container_deploy] starting {container_name} from {ready_image}\n"));
                let run_out = crate::clients::docker::run_planned(&plans.run, auth_ctx.as_ref(), log).await?;
                finish_shell_output(run_out, "container run", log)?;

                let wait_secs = health_check_secs.unwrap_or(3).min(120);
                if wait_secs > 0 {
                    if let Some(rx) = cancel_rx {
                        let mut rx_clone = rx.clone();
                        tokio::select! {
                            _ = tokio::time::sleep(std::time::Duration::from_secs(wait_secs)) => {}
                            _ = rx_clone.changed() => {
                                if *rx_clone.borrow() {
                                    return Err(anyhow::anyhow!("Build cancelled during container health wait"));
                                }
                            }
                        }
                    } else {
                        tokio::time::sleep(std::time::Duration::from_secs(wait_secs)).await;
                    }
                }

                let insp = crate::clients::docker::run_planned(&plans.inspect, auth_ctx.as_ref(), log).await?;
                let insp_stdout = String::from_utf8_lossy(&insp.stdout).trim().to_string();
                if !insp.status.success() || !insp_stdout.starts_with("true") {
                    if let Ok(logs_out) = crate::clients::docker::run_planned(&plans.logs, auth_ctx.as_ref(), log).await {
                        log.append("--- Container Logs (tail 50) ---\n");
                        log.append(&String::from_utf8_lossy(&logs_out.stdout));
                        log.append(&String::from_utf8_lossy(&logs_out.stderr));
                        log.append("\n--- End Container Logs ---\n");
                    }
                    return Err(anyhow::anyhow!(
                        "container '{container_name}' is not running after deploy (inspect='{insp_stdout}')"
                    ));
                }

                log.append(&format!("[container_deploy] container '{container_name}' is running ({insp_stdout})\n"));
                Ok(None)
            }
            StepDef::Deploy { name: _, namespace, deployment, image_overrides, target_cluster, kubeconfig_credential, .. } => {
                let namespace = substitute_env(namespace, env);
                let deployment = substitute_env(deployment, env);
                let tc = target_cluster
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());
                let kc = kubeconfig_credential
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());
                let (custom_kube, _resolved_cluster_ns) = self
                    .resolve_target_k8s_client(
                        build_id,
                        project_id,
                        masker,
                        tc.as_deref(),
                        kc.as_deref(),
                        run_settings.environment.as_deref(),
                        Some(&namespace),
                        log,
                    )
                    .await?;
                let kube = custom_kube.as_ref().or(self.kube.as_ref()).ok_or_else(|| {
                    anyhow::anyhow!("Kubernetes client not available for deploy")
                })?;

                let image_overrides: Vec<_> = image_overrides.iter().map(|io| {
                    sunmao_shared::pipeline::ImageOverride {
                        container: io.container.clone(),
                        image: substitute_env(&io.image, env),
                    }
                }).collect();

                steps::deploy::execute(kube, &namespace, &deployment, &image_overrides, run_settings.executor_config.deploy_timeout_secs, log).await?;
                Ok(None)
            }
            StepDef::HealthCheck {
                name: _,
                namespace,
                deployment,
                target_cluster,
                kubeconfig_credential,
                http_url,
                timeout_secs,
                poll_interval_secs,
                ..
            } => {
                let namespace = namespace
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());
                let deployment = deployment
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());
                let http_url = http_url
                    .as_deref()
                    .map(|u| substitute_env(u, env))
                    .filter(|s| !s.trim().is_empty());
                let tc = target_cluster
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());
                let kc = kubeconfig_credential
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());

                let (custom_kube, _) = if deployment.is_some() {
                    self.resolve_target_k8s_client(
                        build_id,
                        project_id,
                        masker,
                        tc.as_deref(),
                        kc.as_deref(),
                        run_settings.environment.as_deref(),
                        namespace.as_deref(),
                        log,
                    )
                    .await?
                } else {
                    (None, None)
                };
                let target_kube = custom_kube.as_ref().or(self.kube.as_ref());

                steps::health_check::execute(
                    target_kube,
                    namespace.as_deref(),
                    deployment.as_deref(),
                    http_url.as_deref(),
                    timeout_secs.unwrap_or(120),
                    poll_interval_secs.unwrap_or(5),
                    log,
                )
                .await?;
                Ok(None)
            }
            StepDef::Notification { name: _, url, channel, title, message, secret, payload, .. } => {
                let (url, _) = self.resolve_template_and_creds(build_id, project_id, masker, env, url).await?;
                let title = title.as_deref().map(|t| substitute_env(t, env));
                let message = message.as_deref().map(|m| substitute_env(m, env));
                let secret = match secret.as_deref() {
                    Some(s) => {
                        let (rs, _) = self.resolve_template_and_creds(build_id, project_id, masker, env, s).await?;
                        if !rs.is_empty() {
                            masker.register(&rs);
                        }
                        Some(rs)
                    }
                    None => None,
                };
                let payload = payload.as_ref().map(|p| substitute_env(p, env));
                let params = steps::notification::NotificationParams {
                    url: &url,
                    channel: *channel,
                    title: title.as_deref(),
                    message: message.as_deref(),
                    secret: secret.as_deref(),
                    raw_payload: payload.as_deref(),
                };
                steps::notification::execute(&params, log).await?;
                Ok(None)
            }
            StepDef::HttpRequest { name: _, url, method, headers, body, expect_status, .. } => {
                let (url, _) = self.resolve_template_and_creds(build_id, project_id, masker, env, url).await?;
                let body = match body.as_ref() {
                    Some(b) => Some(self.resolve_template_and_creds(build_id, project_id, masker, env, b).await?.0),
                    None => None,
                };
                let headers_sub: Option<HashMap<String, String>> = match headers.as_ref() {
                    Some(h) => {
                        let mut out = HashMap::with_capacity(h.len());
                        for (k, v) in h {
                            let (rv, _) = self.resolve_template_and_creds(build_id, project_id, masker, env, v).await?;
                            out.insert(k.clone(), rv);
                        }
                        Some(out)
                    }
                    None => None,
                };
                steps::http_request::execute(
                    &url,
                    method.as_deref(),
                    headers_sub.as_ref(),
                    body.as_deref(),
                    *expect_status,
                    log,
                ).await?;
                Ok(None)
            }
            StepDef::Wait { name: _, duration_secs, .. } => {
                steps::wait::execute(*duration_secs, cancel_rx, log).await?;
                Ok(None)
            }
            StepDef::Shell {
                name: _,
                script,
                image,
                kubeconfig_credential,
                registry,
                registry_credential,
                env: step_env,
                credentials: step_credentials,
                resources,
                timeout_secs,
                workspace,
                ..
            } => {
                let (plain_global_env, resolved_shell) = self
                    .resolve_shell_env_and_credentials(
                        build_id,
                        project_id,
                        masker,
                        env,
                        step_env.as_ref(),
                        step_credentials,
                    )
                    .await?;
                let script = substitute_env(script, &plain_global_env);
                let step_image = image
                    .as_deref()
                    .map(|s| substitute_env(s, &plain_global_env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let pipeline_default_image = run_settings
                    .default_image
                    .as_deref()
                    .map(|s| substitute_env(s, &plain_global_env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let kubeconfig = match kubeconfig_credential
                    .as_deref()
                    .map(|s| substitute_env(s, &plain_global_env))
                    .filter(|s| !s.trim().is_empty())
                {
                    Some(cred_name) => Some(self.load_kubeconfig_credential(build_id, project_id, masker, &cred_name).await?),
                    None => None,
                };
                let explicit_registry_opt = if let Some(rname) = registry
                    .as_deref()
                    .map(|s| substitute_env(s, &plain_global_env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    Some(self.resolve_artifact_registry(build_id, project_id, masker, &rname).await?)
                } else {
                    None
                };
                let explicit_reg_cred = registry_credential
                    .as_deref()
                    .map(|s| substitute_env(s, &plain_global_env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let work_dir = format!("{}/{}", run_settings.executor_config.work_dir, build_id);
                let workspace_host_path = if *workspace {
                    Some(work_dir.clone())
                } else {
                    None
                };
                let registered = self.load_execution_environments().await?;
                let requested = run_settings
                    .environment
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty());
                let capabilities = crate::clients::docker::DeploymentCapabilities {
                    kubernetes: self.kube.is_some(),
                    local_docker: crate::clients::docker::local_docker_available().await,
                };
                let mut choice = crate::clients::docker::select_runtime(requested, &registered, capabilities)
                    .map_err(|err| anyhow::anyhow!(err))?;
                if matches!(choice, crate::clients::docker::RuntimeChoice::Host) {
                    let effective_strict = run_settings.strict_image_runtime || run_settings.executor_config.strict_image_runtime;
                    let explicit_host_img = step_image.as_deref().or(pipeline_default_image.as_deref());
                    match evaluate_host_shell_image(explicit_host_img, effective_strict) {
                        Ok(Some(warn_line)) => log.append(&warn_line),
                        Ok(None) => {}
                        Err(msg) => {
                            log.append(&format!("{msg}\n"));
                            return Err(anyhow::anyhow!(msg));
                        }
                    }
                    let shell = host_shell_program();
                    log.append(&format!(
                        "[shell] execution environment: host ({})\n",
                        shell.display()
                    ));
                    let _sec_guard = prepare_host_shell_files(&resolved_shell.mounted_files)?;
                    let mut cmd = tokio::process::Command::new(&shell);
                    cmd.args(["-c", &script]);
                    for (k, v) in &resolved_shell.plain_env {
                        cmd.env(k, v);
                    }
                    for (k, v) in &resolved_shell.secret_env {
                        cmd.env(k, v);
                    }
                    if let Some(ref guard) = _sec_guard {
                        for (env_k, host_path) in &guard.file_env_paths {
                            cmd.env(env_k, host_path);
                        }
                    }
                    if let Some(dir) = workspace_host_path.as_deref() {
                        cmd.current_dir(dir);
                    }
                    let output = cmd.output().await.map_err(|err| {
                        anyhow::anyhow!("Failed to execute host shell: {err}")
                    })?;
                    return finish_shell_output(output, "host", log);
                }

                let auth_ctx = if matches!(
                    choice,
                    crate::clients::docker::RuntimeChoice::LocalDocker
                        | crate::clients::docker::RuntimeChoice::RemoteDocker { .. }
                ) {
                    self.prepare_docker_runtime(build_id, project_id, masker, &registered, &mut choice, log)
                        .await?
                } else {
                    None
                };

                let env_name_for_img = chosen_env_name(&choice, requested).map(str::to_string);
                let tier = if matches!(choice, crate::clients::docker::RuntimeChoice::Kubernetes { .. }) { "k8s" } else { "docker" };
                let env_ctx = self
                    .load_env_image_context(build_id, project_id, masker, tier, env_name_for_img.as_deref(), &run_settings.toolchain_baseline)
                    .await?;
                let (raw_image, image_source) = resolve_shell_raw_image(
                    step_image.as_deref(),
                    pipeline_default_image.as_deref(),
                    env_ctx.profile.default_runtime_image.as_deref(),
                    env_ctx.profile.default_build_image.as_deref(),
                    &run_settings.executor_config.default_shell_image,
                );
                let img_res = self
                    .resolve_step_image(
                        build_id,
                        project_id,
                        masker,
                        &env_ctx,
                        &raw_image,
                        explicit_registry_opt.as_ref(),
                        explicit_reg_cred.as_deref(),
                        None,
                    )
                    .await?;
                log.append(&format!(
                    "[shell] image_source={} {}\n",
                    image_source,
                    img_res.resolved.log_line()
                ));

                let (ext_cred_id, ext_namespace, env_name) = match &choice {
                    crate::clients::docker::RuntimeChoice::Kubernetes {
                        name,
                        credential_id,
                        namespace,
                    } => {
                        if let Some(ref env_name) = name {
                            log.append(&format!(
                                "[shell] execution environment: external kubernetes {env_name}\n"
                            ));
                        } else {
                            log.append("[shell] execution environment: current kubernetes cluster\n");
                        }
                        (credential_id.clone(), namespace.clone(), name.clone())
                    }
                    crate::clients::docker::RuntimeChoice::LocalDocker => {
                        log.append("[shell] execution environment: local docker\n");
                        let ready_image = self
                            .ensure_docker_image_ready(&choice, auth_ctx.as_ref(), &img_res, log)
                            .await?;
                        return execute_local_docker_shell_with_secrets(
                            &choice,
                            auth_ctx.as_ref(),
                            &ready_image,
                            &script,
                            workspace_host_path.as_deref(),
                            &resolved_shell,
                            "local docker",
                            log,
                        )
                        .await;
                    }
                    crate::clients::docker::RuntimeChoice::RemoteDocker { name, runtime_adapter, .. } => {
                        let env_label = name.clone();
                        log.append(&format!("[shell] execution environment: remote docker {env_label}\n"));
                        let ready_image = self
                            .ensure_docker_image_ready(&choice, auth_ctx.as_ref(), &img_res, log)
                            .await?;
                        if runtime_adapter.is_ssh_cli() {
                            let combined_env = resolved_shell.combined_container_env();
                            let remote_files: Vec<crate::clients::docker::RemoteShellFilePayload> = resolved_shell
                                .mounted_files
                                .iter()
                                .map(|mf| crate::clients::docker::RemoteShellFilePayload {
                                    key: mf.key.clone(),
                                    container_path: mf.mount_path.clone(),
                                    content: mf.content.clone(),
                                })
                                .collect();
                            let output = crate::clients::docker::run_ssh_cli_shell_with_secrets(
                                &choice,
                                auth_ctx.as_ref(),
                                &ready_image,
                                &script,
                                &combined_env,
                                &remote_files,
                                log,
                            )
                            .await?;
                            return finish_shell_output(output, &env_label, log);
                        }
                        if !resolved_shell.mounted_files.is_empty() {
                            return Err(anyhow::anyhow!(
                                "远程 Docker TLS (docker_socket) 不支持将本地只读凭证文件绑定挂载到远端容器；请改用 ssh_cli 适配器或通过环境变量注入"
                            ));
                        }
                        let _sec_guard = prepare_docker_env_file_only(&resolved_shell)?;
                        let plan = crate::clients::docker::plan_shell_run_with_secrets(
                            &choice,
                            &ready_image,
                            &script,
                            workspace_host_path.as_deref(),
                            _sec_guard.as_ref().and_then(|g| g.env_file.as_deref()),
                            &[],
                        )
                        .map_err(|err| anyhow::anyhow!(err))?;
                        return finish_shell_output(
                            crate::clients::docker::run_planned(&plan, auth_ctx.as_ref(), log).await?,
                            &env_label,
                            log,
                        );
                    }
                    crate::clients::docker::RuntimeChoice::Host => unreachable!(),
                };
                let ext_kube;
                let kube = if let Some(ref cid) = ext_cred_id {
                    ext_kube = self.load_kube_client_by_credential_id(build_id, project_id, masker, cid).await?;
                    &ext_kube
                } else {
                    self.kube.as_ref().ok_or_else(|| {
                        anyhow::anyhow!("Kubernetes was selected, but the client is not available")
                    })?
                };
                let shell_namespace = ext_namespace.unwrap_or_else(|| run_settings.executor_config.build_namespace.clone());
                let (shell_ws_mount, shell_ws_host_path) = if *workspace {
                    let wm = self
                        .resolve_build_workspace_mount(
                            build_id,
                            project_id,
                            masker,
                            kube,
                            &shell_namespace,
                            env_name.as_deref().or(requested),
                            &work_dir,
                            ext_cred_id.is_some(),
                            &run_settings,
                            log,
                        )
                        .await?;
                    let hp = match &wm {
                        Some(crate::workspace::KubeWorkspaceMount::HostPath { host_path, .. }) => Some(host_path.clone()),
                        _ => None,
                    };
                    (wm, hp)
                } else {
                    (None, None)
                };
                let shell_node_name = match &shell_ws_mount {
                    Some(crate::workspace::KubeWorkspaceMount::HostPath { node_name, .. }) => node_name.clone(),
                    _ => if shell_ws_host_path.is_some() { pod_node_name() } else { None },
                };
                let global_secret = {
                    let name = run_settings.executor_config.image_pull_secret.trim();
                    if name.is_empty() { None } else { Some(name.to_string()) }
                };
                let ephemeral_pull_secret = if img_res.auth.is_some() || explicit_registry_opt.as_ref().is_some_and(|r| r.auth.is_some()) {
                    self.create_ephemeral_registry_secret_with_reg(
                        build_id,
                        project_id,
                        masker,
                        kube,
                        &shell_namespace,
                        explicit_registry_opt.as_ref(),
                        explicit_reg_cred.as_deref(),
                        env_name.as_deref().or(requested),
                        &img_res.resolved.effective_image,
                        !matches!(
                            env_ctx.profile.image_auth_policy,
                            crate::clients::docker::ImageAuthPolicy::LocalOnly
                        ),
                    )
                    .await?
                } else {
                    None
                };
                let image_pull_secret = ephemeral_pull_secret.clone().or(global_secret);
                let params = steps::shell::ShellParams {
                    build_id,
                    script: script.clone(),
                    image: img_res.resolved.effective_image.clone(),
                    namespace: shell_namespace.clone(),
                    cpu: resources.as_ref().map(|r| r.cpu.clone()).unwrap_or_else(|| "1".to_string()),
                    memory: resources.as_ref().map(|r| r.memory.clone()).unwrap_or_else(|| "2Gi".to_string()),
                    requests_cpu: resources.as_ref().and_then(|r| r.requests_cpu.clone()),
                    requests_memory: resources.as_ref().and_then(|r| r.requests_memory.clone()),
                    timeout_secs: timeout_secs.unwrap_or(600),
                    workspace_host_path: shell_ws_host_path,
                    workspace_mount: shell_ws_mount,
                    kubeconfig,
                    image_pull_secret,
                    node_name: shell_node_name,
                    plain_env: resolved_shell.plain_env.clone(),
                    secret_env: resolved_shell.secret_env.clone(),
                    mounted_files: resolved_shell.mounted_files.clone(),
                };
                let kube_result = steps::shell::execute(kube, &params, log).await;
                if let Some(sec_name) = ephemeral_pull_secret.as_deref() {
                    if let Err(e) = kube.delete_secret(&shell_namespace, sec_name).await {
                        tracing::warn!(
                            namespace = %shell_namespace,
                            secret = %sec_name,
                            error = %e,
                            "Failed to cleanup ephemeral shell registry secret"
                        );
                    }
                }
                let named_cluster = requested.is_some() || ext_cred_id.is_some();
                if kube_result.is_err() && capabilities.local_docker && !named_cluster {
                    log.append("[shell] kubernetes failed, falling back to local docker\n");
                    let fallback = crate::clients::docker::RuntimeChoice::LocalDocker;
                    let fallback_auth = self
                        .load_docker_auth_context(build_id, project_id, masker, &fallback)
                        .await?;
                    let ready_image = self
                        .ensure_docker_image_ready(&fallback, fallback_auth.as_ref(), &img_res, log)
                        .await?;
                    return execute_local_docker_shell_with_secrets(
                        &fallback,
                        fallback_auth.as_ref(),
                        &ready_image,
                        &script,
                        workspace_host_path.as_deref(),
                        &resolved_shell,
                        "local docker",
                        log,
                    )
                    .await;
                }
                kube_result?;
                Ok(None)
            }
            StepDef::SshDeploy {
                name: _,
                host_group,
                host_names,
                credential,
                user,
                hosts,
                strategy,
                artifact,
                hooks,
                health_check,
                on_failure,
                rollback,
                ..
            } => {
                let hgroup = host_group
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let sub_host_names: Vec<String> = host_names
                    .iter()
                    .map(|h| substitute_env(h, env))
                    .filter(|s| !s.trim().is_empty())
                    .collect();
                let bare_cred = credential
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let bare_user = user
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let targets = self
                    .resolve_ssh_deploy_targets(
                        build_id,
                        project_id,
                        masker,
                        hgroup.as_deref(),
                        &sub_host_names,
                        bare_cred.as_deref(),
                        bare_user.as_deref(),
                        hosts,
                        env,
                    )
                    .await?;
                let work_dir = format!("{}/{}", run_settings.executor_config.work_dir, build_id);
                let params = steps::ssh_deploy::SshDeployParams {
                    targets,
                    private_key: String::new(),
                    user: bare_user.unwrap_or_default(),
                    hosts: hosts.clone(),
                    strategy: strategy.clone(),
                    artifact: artifact.clone(),
                    hooks: hooks.clone(),
                    health_check: health_check.clone(),
                    on_failure: *on_failure,
                    rollback: rollback.clone(),
                    env: env.clone(),
                    work_dir,
                };
                steps::ssh_deploy::execute(&params, cancel_rx, log).await?;
                Ok(None)
            }
            StepDef::ManualApproval { .. } => {
                // 审批步骤的挂起/恢复在 run_from 控制流中处理，此处无操作
                Ok(None)
            }
            StepDef::HelmDeploy {
                name: _,
                action,
                release,
                namespace,
                target_cluster,
                helm_repo,
                chart,
                chart_template,
                repo_url,
                version,
                helm_version,
                helm_image,
                values_files,
                values_inline,
                set,
                set_string,
                set_secrets,
                dependency_update,
                kubeconfig_credential,
                registry_credential,
                service_account,
                create_namespace,
                atomic,
                wait,
                dry_run,
                keep_history,
                revision,
                timeout_secs,
                extra_args,
                resources,
                workspace,
                ..
            } => {
                let release = substitute_env(release, env);
                let namespace = substitute_env(namespace, env);
                let mut eff_repo_url = repo_url.as_deref().map(|s| substitute_env(s, env)).filter(|s| !s.trim().is_empty());
                let version = version.as_deref().map(|s| substitute_env(s, env)).filter(|s| !s.trim().is_empty());
                let helm_version = helm_version.as_deref().map(|s| substitute_env(s, env));
                let helm_image_override = helm_image.as_deref().map(|s| substitute_env(s, env));
                let resolved_helm_image = run_settings.executor_config.resolve_helm_image(
                    helm_image_override.as_deref(),
                    helm_version.as_deref(),
                );
                let work_dir = format!("{}/{}", run_settings.executor_config.work_dir, build_id);

                let helm_repo_res = if let Some(rname) = helm_repo
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    Some(self.resolve_artifact_registry(build_id, project_id, masker, &rname).await?)
                } else {
                    None
                };

                let mut raw_chart = chart.as_deref().map(|s| substitute_env(s, env));
                let mut helm_ca_cert: Option<String> = None;
                let mut helm_tls_verify = true;
                let mut repo_reg_auth: Option<(Option<String>, String, String)> = None;

                if let Some(ref reg_res) = helm_repo_res {
                    helm_tls_verify = reg_res.tls_verify;
                    helm_ca_cert = reg_res.ca_cert.clone();
                    if let Some((h, u, p)) = &reg_res.auth {
                        repo_reg_auth = Some((Some(h.clone()), u.clone(), p.clone()));
                    }
                    if reg_res.kind == "helm_http" {
                        if eff_repo_url.is_none() {
                            eff_repo_url = Some(reg_res.endpoint.clone());
                        }
                    } else if reg_res.kind == "oci" {
                        if let Some(ch) = raw_chart.as_deref().map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("oci://") && !s.starts_with("platform://")) {
                            let base_ep = reg_res.endpoint.trim_end_matches('/');
                            let ns_part = reg_res.default_namespace.trim_matches('/');
                            let full_oci = if ns_part.is_empty() {
                                format!("oci://{base_ep}/{}", ch.trim_start_matches('/'))
                            } else {
                                format!("oci://{base_ep}/{ns_part}/{}", ch.trim_start_matches('/'))
                            };
                            raw_chart = Some(full_oci);
                        }
                    }
                }

                let raw_tpl = chart_template.as_deref().map(|s| substitute_env(s, env));
                let platform_chart_name = raw_tpl
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        raw_chart
                            .as_deref()
                            .and_then(|c| c.trim().strip_prefix("platform://"))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    });

                let mut needs_workspace = *workspace;
                let mut platform_chart_files: Option<BTreeMap<String, String>> = None;
                let effective_chart = if let Some(tpl_name) = platform_chart_name {
                    let (files, used_ver) = self
                        .load_helm_chart_files(&tpl_name, version.as_deref())
                        .await?;
                    log.append(&format!(
                        "[helm_deploy] Loaded platform chart '{}' (version={}, {} files)\n",
                        tpl_name,
                        used_ver.as_deref().unwrap_or("active"),
                        files.len(),
                    ));
                    platform_chart_files = Some(files);
                    Some(tpl_name)
                } else {
                    if is_local_chart_path(raw_chart.as_deref(), eff_repo_url.as_deref()) {
                        if !needs_workspace {
                            log.append(&format!(
                                "[helm_deploy] Detected local chart path '{}', automatically mounting workspace\n",
                                raw_chart.as_deref().unwrap_or("")
                            ));
                        }
                        needs_workspace = true;
                    }
                    raw_chart
                };

                let sub_values_files: Vec<String> = values_files
                    .iter()
                    .map(|vf| substitute_env(vf, env))
                    .collect();
                if !sub_values_files.is_empty() {
                    needs_workspace = true;
                }
                let sub_values_inline = values_inline.as_deref().map(|s| substitute_env(s, env));

                let mut sub_set = std::collections::BTreeMap::new();
                for (k, v) in set {
                    sub_set.insert(substitute_env(k, env), substitute_env(v, env));
                }

                let mut sub_set_string = std::collections::BTreeMap::new();
                for (k, v) in set_string {
                    sub_set_string.insert(substitute_env(k, env), substitute_env(v, env));
                }

                let mut sub_set_secrets = std::collections::BTreeMap::new();
                for (k, v) in set_secrets {
                    let key = substitute_env(k, env);
                    let (resolved_val, _) = self
                        .resolve_template_and_creds(build_id, project_id, masker, env, v)
                        .await?;
                    masker.register(&resolved_val);
                    sub_set_secrets.insert(key, resolved_val);
                }

                let tc_helm = target_cluster
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());
                let kc_helm = kubeconfig_credential
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());
                let kubeconfig = self
                    .resolve_target_kubeconfig_yaml(
                        build_id,
                        project_id,
                        masker,
                        tc_helm.as_deref(),
                        kc_helm.as_deref(),
                        run_settings.environment.as_deref(),
                        Some(&namespace),
                        log,
                    )
                    .await?;

                let explicit_cred_auth = match registry_credential
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty())
                {
                    Some(cred_name) => self.load_registry_login_with_host(build_id, project_id, masker, &cred_name).await?,
                    None => None,
                };
                let registry_auth = repo_reg_auth.or(explicit_cred_auth);

                let service_account = service_account
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());

                let sub_extra_args: Vec<String> = extra_args
                    .iter()
                    .map(|a| substitute_env(a, env))
                    .collect();

                let registered = self.load_execution_environments().await?;
                let requested = run_settings
                    .environment
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty());
                let capabilities = crate::clients::docker::DeploymentCapabilities {
                    kubernetes: self.kube.is_some(),
                    local_docker: crate::clients::docker::local_docker_available().await,
                };
                let mut choice =
                    crate::clients::docker::select_runtime(requested, &registered, capabilities)
                        .map_err(|err| anyhow::anyhow!(err))?;

                let mut params = steps::helm_deploy::HelmDeployParams {
                    build_id,
                    action: *action,
                    release,
                    namespace,
                    chart: effective_chart,
                    repo_url: eff_repo_url,
                    version: if platform_chart_files.is_some() { None } else { version },
                    helm_image: resolved_helm_image,
                    values_files: sub_values_files,
                    values_inline: sub_values_inline,
                    set: sub_set,
                    set_string: sub_set_string,
                    set_secrets: sub_set_secrets,
                    dependency_update: *dependency_update,
                    kubeconfig,
                    registry_auth,
                    service_account,
                    create_namespace: *create_namespace,
                    atomic: *atomic,
                    wait: *wait,
                    dry_run: *dry_run,
                    keep_history: *keep_history,
                    revision: *revision,
                    timeout_secs: timeout_secs.unwrap_or(300),
                    extra_args: sub_extra_args,
                    cpu: resources
                        .as_ref()
                        .map(|r| r.cpu.clone())
                        .unwrap_or_else(|| "500m".to_string()),
                    memory: resources
                        .as_ref()
                        .map(|r| r.memory.clone())
                        .unwrap_or_else(|| "512Mi".to_string()),
                    build_namespace: run_settings.executor_config.build_namespace.clone(),
                    workspace_host_path: if needs_workspace { Some(work_dir.clone()) } else { None },
                    workspace_mount: None,
                    chart_files: platform_chart_files.clone(),
                    ca_cert: helm_ca_cert,
                    tls_verify: helm_tls_verify,
                    image_pull_secret: {
                        let name = run_settings.executor_config.image_pull_secret.trim();
                        if name.is_empty() {
                            None
                        } else {
                            Some(name.to_string())
                        }
                    },
                    node_name: None,
                };

                let mut env_ctx_opt: Option<EnvImageContext> = None;
                let mut helm_res_opt: Option<StepImageResolution> = None;
                if !matches!(choice, crate::clients::docker::RuntimeChoice::Host) {
                    let env_name_for_img = chosen_env_name(&choice, requested).map(str::to_string);
                    let tier = if matches!(choice, crate::clients::docker::RuntimeChoice::Kubernetes { .. }) { "k8s" } else { "docker" };
                    let env_ctx = self
                        .load_env_image_context(build_id, project_id, masker, tier, env_name_for_img.as_deref(), &run_settings.toolchain_baseline)
                        .await?;
                    if params.registry_auth.is_none() {
                        if let Some(oci_path) = params
                            .chart
                            .as_deref()
                            .map(str::trim)
                            .and_then(|c| c.strip_prefix("oci://"))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            let oci_ref = match params.version.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                                Some(ver) => format!("{}:{}", oci_path.trim_end_matches('/'), ver),
                                None => oci_path.to_string(),
                            };
                            if let Ok(oci_res) = self
                                .resolve_step_image(build_id, project_id, masker, &env_ctx, &oci_ref, None, None, None)
                                .await
                            {
                                if let Some((reg_host, user, pass)) = oci_res.auth {
                                    masker.register(&pass);
                                    log.append(&format!(
                                        "[helm_deploy] inherited OCI registry credentials from cluster ({reg_host})\n"
                                    ));
                                    params.registry_auth = Some((Some(reg_host), user, pass));
                                }
                            }
                        }
                    }

                    let raw_helm_image = if helm_image_override
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
                        || helm_version
                            .as_deref()
                            .is_some_and(|s| !s.trim().is_empty())
                    {
                        if let Some(hv) = helm_version.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                            if helm_image_override.as_deref().is_none_or(|s| s.trim().is_empty()) {
                                sunmao_shared::pipeline::resolve_helm_image_with_map(
                                    env_ctx.profile.helm_image.as_deref().unwrap_or(&run_settings.executor_config.helm_image),
                                    &env_ctx.profile.helm_images,
                                    None,
                                    Some(hv),
                                )
                            } else {
                                params.helm_image.clone()
                            }
                        } else {
                            params.helm_image.clone()
                        }
                    } else if let Some(ref prof_helm) = env_ctx.profile.helm_image {
                        prof_helm.clone()
                    } else {
                        params.helm_image.clone()
                    };
                    let helm_res = self
                        .resolve_step_image(
                            build_id,
                            project_id,
                            masker,
                            &env_ctx,
                            &raw_helm_image,
                            None,
                            None,
                            None,
                        )
                        .await?;
                    log.append(&format!("[helm_deploy] {}\n", helm_res.resolved.log_line()));
                    params.helm_image = helm_res.resolved.effective_image.clone();

                    if matches!(
                        choice,
                        crate::clients::docker::RuntimeChoice::LocalDocker
                            | crate::clients::docker::RuntimeChoice::RemoteDocker { .. }
                    ) {
                        let auth_ctx = self
                            .prepare_docker_runtime(build_id, project_id, masker, &registered, &mut choice, log)
                            .await?;
                        params.helm_image = self
                            .ensure_docker_image_ready(&choice, auth_ctx.as_ref(), &helm_res, log)
                            .await?;
                        log.append("[helm_deploy] execution environment: temporary docker container\n");
                        steps::helm_deploy::execute_in_docker(&choice, auth_ctx.as_ref(), &params, log).await?;
                        return Ok(None);
                    }
                    env_ctx_opt = Some(env_ctx);
                    helm_res_opt = Some(helm_res);
                }

                match &choice {
                    crate::clients::docker::RuntimeChoice::Kubernetes {
                        name,
                        credential_id,
                        namespace,
                    } => {
                        if let Some(ext_ns) = namespace.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                            params.build_namespace = ext_ns.to_string();
                        }
                        let ext_kube;
                        let kube = if let Some(ref cid) = credential_id {
                            log.append(&format!(
                                "[helm_deploy] execution cluster: external kubernetes {}\n",
                                name.as_deref().unwrap_or(cid)
                            ));
                            ext_kube = self.load_kube_client_by_credential_id(build_id, project_id, masker, cid).await?;
                            &ext_kube
                        } else {
                            log.append("[helm_deploy] execution cluster: temporary kubernetes pod\n");
                            self.kube.as_ref().ok_or_else(|| {
                                anyhow::anyhow!("Kubernetes client not available for helm_deploy")
                            })?
                        };
                        if needs_workspace {
                            let wm = self
                                .resolve_build_workspace_mount(
                                    build_id,
                                    project_id,
                                    masker,
                                    kube,
                                    &params.build_namespace,
                                    name.as_deref().or(requested),
                                    &work_dir,
                                    credential_id.is_some(),
                                    &run_settings,
                                    log,
                                )
                                .await?;
                            params.node_name = match &wm {
                                Some(crate::workspace::KubeWorkspaceMount::HostPath { node_name, .. }) => node_name.clone(),
                                _ => None,
                            };
                            params.workspace_host_path = match &wm {
                                Some(crate::workspace::KubeWorkspaceMount::HostPath { host_path, .. }) => Some(host_path.clone()),
                                _ => None,
                            };
                            params.workspace_mount = wm;
                        }
                        let mut ephemeral_pull_secret: Option<String> = None;
                        if helm_res_opt.as_ref().is_some_and(|r| r.auth.is_some()) {
                            let include_env = !matches!(
                                env_ctx_opt.as_ref().map(|c| c.profile.image_auth_policy),
                                Some(crate::clients::docker::ImageAuthPolicy::LocalOnly)
                            );
                            if let Some(sec) = self
                                .create_ephemeral_registry_secret_with_reg(
                                    build_id,
                                    project_id,
                                    masker,
                                    kube,
                                    &params.build_namespace,
                                    None,
                                    None,
                                    name.as_deref().or(requested),
                                    &params.helm_image,
                                    include_env,
                                )
                                .await?
                            {
                                params.image_pull_secret = Some(sec.clone());
                                ephemeral_pull_secret = Some(sec);
                            }
                        }
                        let exec_res = steps::helm_deploy::execute_in_kubernetes(kube, &params, cancel_rx, log).await;
                        if let Some(sec_name) = ephemeral_pull_secret.as_deref() {
                            if let Err(e) = kube.delete_secret(&params.build_namespace, sec_name).await {
                                tracing::warn!(
                                    namespace = %params.build_namespace,
                                    secret = %sec_name,
                                    error = %e,
                                    "Failed to cleanup ephemeral helm registry secret"
                                );
                            }
                        }
                        exec_res?;
                    }
                    crate::clients::docker::RuntimeChoice::LocalDocker
                    | crate::clients::docker::RuntimeChoice::RemoteDocker { .. } => unreachable!(),
                    crate::clients::docker::RuntimeChoice::Host => {
                        if let Some(ref files) = platform_chart_files {
                            let rel = materialize_helm_chart(&work_dir, params.chart.as_deref().unwrap_or("chart"), files)?;
                            params.chart = Some(rel);
                            params.chart_files = None;
                            params.workspace_host_path = Some(work_dir);
                        }
                        log.append("[helm_deploy] execution environment: host helm cli\n");
                        steps::helm_deploy::execute_on_host(&params, log).await?;
                    }
                }
                Ok(None)
            }
        }
    }

    /// 更新构建状态
    async fn update_build_status(&self, build_id: Uuid, status: BuildStatus) -> anyhow::Result<()> {
        let query = match status {
            BuildStatus::Running => "UPDATE builds SET status = $1, started_at = now() WHERE id = $2",
            BuildStatus::Success | BuildStatus::Failed | BuildStatus::Cancelled =>
                "UPDATE builds SET status = $1, finished_at = now() WHERE id = $2",
            _ => "UPDATE builds SET status = $1 WHERE id = $2",
        };

        sqlx::query(query)
            .bind(status.as_str())
            .bind(build_id)
            .execute(&self.db)
            .await?;

        Ok(())
    }

    /// 确保构建步骤在 `build_steps` 中有记录（供控制流动态展开步骤兜底补行）
    async fn ensure_build_step_row(
        &self,
        build_id: Uuid,
        step_name: &str,
        step_type: &str,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO build_steps (build_id, step_name, step_type, step_order)
             SELECT $1, $2, $3, (SELECT COALESCE(MAX(step_order), -1) + 1 FROM build_steps WHERE build_id = $1)
             WHERE NOT EXISTS (
                 SELECT 1 FROM build_steps WHERE build_id = $1 AND step_name = $2
             )"
        )
        .bind(build_id)
        .bind(step_name)
        .bind(step_type)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// 递归标记未命中的控制流分支子步骤为 skipped 并推送事件
    async fn mark_steps_skipped(&self, build_id: Uuid, steps: &[StepDef]) {
        for step in steps {
            let _ = self.ensure_build_step_row(build_id, step.name(), step.step_type()).await;
            let _ = self.update_step_status(build_id, step.name(), "skipped").await;
            self.event_bus.publish(PipelineEvent::StepSkipped {
                build_id,
                step_name: step.name().to_string(),
                step_order: 0,
            });
            match step {
                StepDef::If { then_steps, else_steps, .. } => {
                    Box::pin(self.mark_steps_skipped(build_id, then_steps)).await;
                    Box::pin(self.mark_steps_skipped(build_id, else_steps)).await;
                }
                StepDef::While { steps: inner, .. } => {
                    Box::pin(self.mark_steps_skipped(build_id, inner)).await;
                }
                _ => {}
            }
        }
    }

    /// 更新步骤状态
    async fn update_step_status(&self, build_id: Uuid, step_name: &str, status: &str) -> anyhow::Result<()> {
        let query = match status {
            "running" => "UPDATE build_steps SET status = $1, started_at = COALESCE(started_at, now()) WHERE build_id = $2 AND step_name = $3",
            "success" | "failed" | "cancelled" =>
                "UPDATE build_steps SET status = $1, finished_at = now() WHERE build_id = $2 AND step_name = $3",
            _ => "UPDATE build_steps SET status = $1 WHERE build_id = $2 AND step_name = $3",
        };

        sqlx::query(query)
            .bind(status)
            .bind(build_id)
            .bind(step_name)
            .execute(&self.db)
            .await?;

        Ok(())
    }

    /// 持久化步骤日志到数据库（追加模式，保留 while 多轮迭代日志）
    async fn persist_step_log(&self, build_id: Uuid, step_name: &str, log_output: &str) {
        let result = sqlx::query(
            "UPDATE build_steps SET log_output = COALESCE(log_output, '') || $1 WHERE build_id = $2 AND step_name = $3"
        )
        .bind(log_output)
        .bind(build_id)
        .bind(step_name)
        .execute(&self.db)
        .await;

        if let Err(e) = result {
            tracing::warn!(build_id = %build_id, step = step_name, "Failed to persist step log: {}", e);
        }
    }

    /// 发送构建完成通知
    async fn send_build_notification(
        &self,
        build_id: Uuid,
        pipeline_name: &str,
        status: BuildStatus,
        env: &HashMap<String, String>,
    ) {
        // 查找 pipeline 的 notification_url
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT p.notification_url FROM pipelines p JOIN builds b ON b.pipeline_id = p.id WHERE b.id = $1"
        )
        .bind(build_id)
        .fetch_optional(&self.db)
        .await
        .unwrap_or(None);

        let notification_url = match row {
            Some((url,)) if !url.is_empty() => url,
            _ => return,
        };

        let build_number = env.get("BUILD_NUMBER").cloned().unwrap_or_default();
        let branch = env.get("BRANCH").cloned().unwrap_or_default();
        let commit_sha = env.get("COMMIT_SHA").cloned().unwrap_or_default();

        let payload = serde_json::json!({
            "event": "build_finished",
            "build_id": build_id.to_string(),
            "build_number": build_number,
            "pipeline": pipeline_name,
            "status": status.as_str(),
            "commit_sha": commit_sha,
        });
        let raw_payload = payload.to_string();

        let status_label = match status {
            BuildStatus::Success => "成功",
            BuildStatus::Failed => "失败",
            BuildStatus::Cancelled => "已取消",
            other => other.as_str(),
        };
        let title = format!("[SunMao] 构建{}: {} #{}", status_label, pipeline_name, build_number);
        let short_sha: String = commit_sha.chars().take(8).collect();
        let message = format!(
            "**流水线**: {}\n**构建号**: #{}\n**分支**: {}\n**状态**: {}\n**Commit**: {}",
            pipeline_name,
            build_number,
            if branch.is_empty() { "-" } else { &branch },
            status.as_str(),
            if short_sha.is_empty() { "-" } else { &short_sha }
        );

        steps::notification::send_card_best_effort(
            &notification_url,
            NotificationChannel::Auto,
            &title,
            &message,
            Some(&raw_payload),
        )
        .await;
    }

    async fn resolve_build_project_id(&self, build_id: Uuid) -> anyhow::Result<Uuid> {
        let row: Option<(Uuid,)> = sqlx::query_as(
            "SELECT p.project_id FROM builds b \
             JOIN pipelines p ON p.id = b.pipeline_id \
             WHERE b.id = $1",
        )
        .bind(build_id)
        .fetch_optional(&self.db)
        .await
        .map_err(|e| anyhow::anyhow!("failed to resolve build project_id: {e}"))?;
        row.map(|(pid,)| pid)
            .ok_or_else(|| anyhow::anyhow!("build '{build_id}' not found"))
    }

    async fn record_credential_audit(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        cred_id: Uuid,
        cred_name: &str,
        scope: &str,
    ) {
        let detail = serde_json::json!({
            "build_id": build_id,
            "project_id": project_id,
            "credential_name": cred_name,
            "scope": scope,
        });
        let _ = sqlx::query(
            "INSERT INTO audit_logs (action, resource, resource_id, username, detail) \
             VALUES ('use_credential', 'credential', $1, 'runner', $2)",
        )
        .bind(cred_id.to_string())
        .bind(detail)
        .execute(&self.db)
        .await;
        let _ = sqlx::query("UPDATE credentials SET last_used_at = now() WHERE id = $1")
            .bind(cred_id)
            .execute(&self.db)
            .await;
    }

    /// 统一凭证解析入口：强制执行项目级/全局作用域隔离、AES-GCM 解密、显式 `secret_keys` 日志掩码注册与使用审计。
    async fn resolve_credential_by_name(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        cred_name: &str,
        masker: &SecretMasker,
    ) -> anyhow::Result<(Uuid, String, serde_json::Value)> {
        let name = cred_name.trim();
        let row: Option<(Uuid, String, serde_json::Value, Vec<String>, String)> = if let Some(pid) = project_id {
            sqlx::query_as(
                "SELECT id, cred_type, data, secret_keys, scope FROM credentials \
                 WHERE name = $1 AND ((scope = 'project' AND project_id = $2) OR scope = 'global') \
                 ORDER BY (scope = 'project') DESC LIMIT 1",
            )
            .bind(name)
            .bind(pid)
            .fetch_optional(&self.db)
            .await?
        } else {
            sqlx::query_as(
                "SELECT id, cred_type, data, secret_keys, scope FROM credentials \
                 WHERE name = $1 AND scope = 'global' LIMIT 1",
            )
            .bind(name)
            .fetch_optional(&self.db)
            .await?
        };

        let Some((id, cred_type, mut data, secret_keys, scope)) = row else {
            let exists_elsewhere: Option<(i64,)> =
                sqlx::query_as("SELECT 1::bigint FROM credentials WHERE name = $1 LIMIT 1")
                    .bind(name)
                    .fetch_optional(&self.db)
                    .await
                    .unwrap_or(None);
            if exists_elsewhere.is_some() {
                return Err(anyhow::anyhow!(
                    "Credential '{}' is scoped to another project and cannot be accessed here",
                    name
                ));
            }
            return Err(anyhow::anyhow!("Credential '{}' not found", name));
        };

        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|e| anyhow::anyhow!("Failed to decrypt credential '{}': {}", name, e))?;
        }
        masker.register_json_secrets_with_keys(&data, &secret_keys);
        self.record_credential_audit(build_id, project_id, id, name, &scope).await;
        Ok((id, cred_type, data))
    }

    async fn resolve_credential_by_id(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        cred_id: Uuid,
        masker: &SecretMasker,
    ) -> anyhow::Result<(String, String, serde_json::Value)> {
        let row: Option<(String, String, serde_json::Value, Vec<String>, String, Option<Uuid>)> = sqlx::query_as(
            "SELECT name, cred_type, data, secret_keys, scope, project_id FROM credentials WHERE id = $1",
        )
        .bind(cred_id)
        .fetch_optional(&self.db)
        .await?;

        let Some((name, cred_type, mut data, secret_keys, scope, cred_project_id)) = row else {
            return Err(anyhow::anyhow!("Credential '{}' not found", cred_id));
        };

        let allowed = scope == "global" || (project_id.is_some() && cred_project_id == project_id);
        if !allowed {
            return Err(anyhow::anyhow!(
                "Credential '{}' ({}) is scoped to another project and cannot be accessed here",
                name,
                cred_id
            ));
        }

        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|e| anyhow::anyhow!("Failed to decrypt credential '{}': {}", name, e))?;
        }
        masker.register_json_secrets_with_keys(&data, &secret_keys);
        self.record_credential_audit(build_id, project_id, cred_id, &name, &scope).await;
        Ok((name, cred_type, data))
    }

    /// 加载平台工具链基线（DB `platform_settings`）并与 `self.executor_config` 合并
    async fn load_effective_toolchain(&self) -> (ExecutorConfig, ToolchainBaseline) {
        let row: Option<(serde_json::Value,)> = sqlx::query_as(
            "SELECT value FROM platform_settings WHERE setting_key = 'toolchain_baseline'",
        )
        .fetch_optional(&self.db)
        .await
        .ok()
        .flatten();
        let baseline: ToolchainBaseline = row
            .and_then(|(v,)| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let effective = self.executor_config.apply_toolchain_baseline(&baseline);
        (effective, baseline)
    }

    async fn cleanup_build_remote_workspaces(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        build_success: bool,
        run_settings: &PipelineRunSettings,
    ) {
        let pvcs: Vec<(String, String)> = run_settings
            .cleanup_pvcs
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default();
        for (ns, pvc_name) in pvcs {
            if let Some(ref kube) = self.kube {
                let _ = kube.delete_pvc(&ns, &pvc_name).await;
            }
        }
        let s3_items: Vec<(crate::workspace::ObjectStoreWorkspaceConfig, String)> = run_settings
            .cleanup_s3_keys
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default();
        for (cfg, obj_key) in s3_items {
            if !build_success && cfg.retain_on_failure_hours > 0 {
                continue;
            }
            if let Ok(client) = self
                .build_s3_client_from_cfg(build_id, project_id, masker, &cfg)
                .await
            {
                let _ = client.delete_object(&obj_key).await;
            }
        }
    }

    async fn build_s3_client_from_cfg(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        cfg: &crate::workspace::ObjectStoreWorkspaceConfig,
    ) -> anyhow::Result<crate::workspace::S3Client> {
        let cid = cfg
            .credential_id
            .ok_or_else(|| anyhow::anyhow!("object_store workspace_config missing credential_id"))?;
        let (_name, _ctype, data) = self
            .resolve_credential_by_id(build_id, project_id, cid, masker)
            .await?;
        let access_key = data["access_key"]
            .as_str()
            .or_else(|| data["username"].as_str())
            .or_else(|| data["ACCESS_KEY"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("object_store credential missing access_key"))?
            .to_string();
        let secret_key = data["secret_key"]
            .as_str()
            .or_else(|| data["password"].as_str())
            .or_else(|| data["SECRET_KEY"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("object_store credential missing secret_key"))?
            .to_string();
        crate::workspace::S3Client::new(crate::workspace::S3ClientConfig {
            endpoint: cfg.endpoint.clone(),
            region: cfg.region.clone(),
            bucket: cfg.bucket.clone(),
            access_key,
            secret_key,
            force_path_style: cfg.force_path_style,
            tls_verify: cfg.tls_verify,
            ca_cert: (!cfg.ca_cert.trim().is_empty()).then(|| cfg.ca_cert.clone()),
        })
    }

    /// 加载容器集群的 `image_profile` 与关联制品仓库（按 tier 严格筛选，支持匿名仓并合并全局工具链基线）
    async fn load_env_image_context(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        tier: &str,
        env_name: Option<&str>,
        baseline: &ToolchainBaseline,
    ) -> anyhow::Result<EnvImageContext> {
        let env_row: Option<(Uuid, Option<Uuid>, serde_json::Value)> = if let Some(name) = env_name.map(str::trim).filter(|s| !s.is_empty()) {
            sqlx::query_as(
                "SELECT id, default_registry_id, image_profile FROM container_clusters WHERE name = $1 LIMIT 1",
            )
            .bind(name)
            .fetch_optional(&self.db)
            .await?
        } else if tier == "k8s" {
            sqlx::query_as(
                "SELECT id, default_registry_id, image_profile FROM container_clusters \
                 WHERE kind IN ('in_cluster_kubernetes', 'kubernetes') AND is_default = true AND enabled = true \
                   AND 'build_runner' = ANY(roles) \
                 ORDER BY (kind = 'in_cluster_kubernetes') DESC LIMIT 1",
            )
            .fetch_optional(&self.db)
            .await?
        } else {
            sqlx::query_as(
                "SELECT id, default_registry_id, image_profile FROM container_clusters \
                 WHERE kind = 'docker_host' AND is_default = true AND enabled = true \
                   AND 'build_runner' = ANY(roles) \
                 LIMIT 1",
            )
            .fetch_optional(&self.db)
            .await?
        };
        let (mut profile, has_explicit_pull_policy, cluster_id, default_reg_id) = match env_row {
            Some((id, def_reg, raw_prof)) => {
                let (p, exp) = image_profile_to_plan(&raw_prof);
                (p, exp, Some(id), def_reg)
            }
            None => (crate::clients::docker::ImageProfilePlan::default(), false, None, None),
        };
        profile.merge_global_baseline(
            &baseline.global_registry_mirrors,
            &baseline.global_image_aliases,
            &baseline.helm_images,
        );

        let mut registries = Vec::new();
        if let Some(cid) = cluster_id {
            let bound_rows: Vec<(Uuid, Option<String>, i32)> = sqlx::query_as(
                "SELECT registry_id, NULLIF(repo_prefix, ''), priority FROM container_cluster_registries WHERE cluster_id = $1 ORDER BY priority ASC, created_at ASC",
            )
            .bind(cid)
            .fetch_all(&self.db)
            .await?;

            let mut ordered_ids: Vec<(Uuid, Option<String>, i32, bool)> = Vec::new();
            for (rid, row_prefix, prio) in bound_rows {
                let is_def = default_reg_id == Some(rid);
                if !ordered_ids.iter().any(|(id, _, _, _)| *id == rid) {
                    ordered_ids.push((rid, row_prefix, prio, is_def));
                }
            }
            if let Some(def_id) = default_reg_id {
                if !ordered_ids.iter().any(|(id, _, _, _)| *id == def_id) {
                    ordered_ids.push((def_id, None, 100, true));
                }
            }

            for (rid, row_prefix, priority, is_default) in ordered_ids {
                let row: Option<(String, String, String, Option<Uuid>, bool, Option<String>, String, Option<Uuid>)> = sqlx::query_as(
                    "SELECT name, kind, endpoint, credential_id, tls_verify, ca_cert, scope, project_id \
                     FROM artifact_registries WHERE id = $1",
                )
                .bind(rid)
                .fetch_optional(&self.db)
                .await?;
                let Some((reg_name, reg_kind, endpoint, cred_id_opt, tls_verify, ca_cert, reg_scope, reg_proj_id)) = row else {
                    continue;
                };
                if reg_kind != "oci" {
                    continue;
                }
                if reg_scope != "global" && (project_id.is_none() || reg_proj_id != project_id) {
                    continue;
                }
                let registry = crate::clients::docker::normalize_registry_host_token(&endpoint);
                if registry.is_empty() {
                    continue;
                }
                let (username, password, cred_name) = if let Some(cred_id) = cred_id_opt {
                    let Ok((cname, _ctype, data)) = self
                        .resolve_credential_by_id(build_id, project_id, cred_id, masker)
                        .await
                    else {
                        continue;
                    };
                    let u = data["username"].as_str().unwrap_or("").trim().to_string();
                    let p = data["password"]
                        .as_str()
                        .or_else(|| data["token"].as_str())
                        .unwrap_or("")
                        .to_string();
                    (u, p, cname)
                } else {
                    (String::new(), String::new(), reg_name.clone())
                };
                let repo_prefix = row_prefix
                    .map(|s| s.trim_matches('/').to_string())
                    .filter(|s| !s.is_empty());
                registries.push(EnvRegistryCredentialRow {
                    registry_id: rid,
                    registry_name: reg_name,
                    credential_name: cred_name,
                    registry,
                    repo_prefix,
                    priority,
                    username,
                    password,
                    tls_verify,
                    ca_cert,
                    is_default,
                });
            }
        }

        Ok(EnvImageContext {
            profile,
            has_explicit_pull_policy,
            registries,
        })
    }

    async fn resolve_artifact_registry(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        registry_name: &str,
    ) -> anyhow::Result<ResolvedArtifactRegistry> {
        let name = registry_name.trim();
        let row: Option<(Uuid, String, String, String, Option<Uuid>, bool, Option<String>, String, Option<Uuid>)> =
            if let Some(pid) = project_id {
                sqlx::query_as(
                    "SELECT id, kind, endpoint, default_namespace, credential_id, tls_verify, ca_cert, scope, project_id \
                     FROM artifact_registries \
                     WHERE name = $1 AND ((scope = 'project' AND project_id = $2) OR scope = 'global') \
                     ORDER BY (scope = 'project') DESC LIMIT 1",
                )
                .bind(name)
                .bind(pid)
                .fetch_optional(&self.db)
                .await?
            } else {
                sqlx::query_as(
                    "SELECT id, kind, endpoint, default_namespace, credential_id, tls_verify, ca_cert, scope, project_id \
                     FROM artifact_registries \
                     WHERE name = $1 AND scope = 'global' LIMIT 1",
                )
                .bind(name)
                .fetch_optional(&self.db)
                .await?
            };
        let Some((_id, kind, endpoint, default_namespace, cred_id_opt, tls_verify, ca_cert, _scope, _pid)) = row else {
            anyhow::bail!("Artifact registry '{name}' not found or not accessible");
        };
        let auth = if let Some(cid) = cred_id_opt {
            let (_cname, _ctype, data) = self
                .resolve_credential_by_id(build_id, project_id, cid, masker)
                .await?;
            let user = data["username"].as_str().unwrap_or("").trim().to_string();
            let pass = data["password"]
                .as_str()
                .or_else(|| data["token"].as_str())
                .unwrap_or("")
                .to_string();
            if user.is_empty() || pass.is_empty() {
                None
            } else {
                let host = crate::clients::docker::normalize_registry_host_token(&endpoint);
                Some((host, user, pass))
            }
        } else {
            None
        };
        Ok(ResolvedArtifactRegistry {
            name: name.to_string(),
            kind,
            endpoint,
            default_namespace,
            tls_verify,
            ca_cert,
            auth,
        })
    }

    async fn load_env_bound_registries(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        env_name: Option<&str>,
    ) -> anyhow::Result<Vec<(String, Option<String>, String, String, bool)>> {
        let (_, baseline) = self.load_effective_toolchain().await;
        let ctx = self
            .load_env_image_context(build_id, project_id, masker, "k8s", env_name, &baseline)
            .await?;
        Ok(ctx.legacy_tuples())
    }

    /// 解析单个步骤镜像的有效引用（支持显式 artifact_registry > 显式 credential > 环境绑定仓库）
    async fn resolve_step_image(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        env_ctx: &EnvImageContext,
        raw_image: &str,
        explicit_registry: Option<&ResolvedArtifactRegistry>,
        explicit_cred: Option<&str>,
        step_pull_policy: Option<&str>,
    ) -> anyhow::Result<StepImageResolution> {
        let loaded_explicit = if let Some(reg_res) = explicit_registry {
            let host = Some(crate::clients::docker::normalize_registry_host_token(&reg_res.endpoint));
            let (u, p) = reg_res
                .auth
                .as_ref()
                .map(|(_, u, p)| (u.clone(), p.clone()))
                .unwrap_or_default();
            Some((reg_res.name.clone(), host, u, p))
        } else if let Some(cred_name) = explicit_cred.map(str::trim).filter(|s| !s.is_empty()) {
            self.load_registry_login_with_host(build_id, project_id, masker, cred_name)
                .await?
                .map(|(host, username, password)| (cred_name.to_string(), host, username, password))
        } else {
            None
        };
        let explicit_arg = loaded_explicit
            .as_ref()
            .map(|(cname, host, _, _)| (cname.as_str(), host.as_deref()));
        let plans = env_ctx.binding_plans();
        let resolved = crate::clients::docker::resolve_image(
            raw_image,
            explicit_arg,
            step_pull_policy,
            &env_ctx.profile,
            &plans,
        )
        .map_err(|err| anyhow::anyhow!(err))?;

        let auth = match &resolved.auth {
            crate::clients::docker::ResolvedAuth::StepExplicit { registry_host, .. } => loaded_explicit
                .filter(|(_, _, u, p)| !u.is_empty() && !p.is_empty())
                .map(|(_, _, username, password)| (registry_host.clone(), username, password)),
            crate::clients::docker::ResolvedAuth::EnvBinding {
                credential_id,
                is_anonymous: false,
                ..
            } => env_ctx
                .registries
                .iter()
                .find(|r| r.registry_id.to_string() == *credential_id)
                .filter(|r| !r.username.is_empty() && !r.password.is_empty())
                .map(|r| (r.registry.clone(), r.username.clone(), r.password.clone())),
            crate::clients::docker::ResolvedAuth::EnvBinding { is_anonymous: true, .. }
            | crate::clients::docker::ResolvedAuth::Anonymous
            | crate::clients::docker::ResolvedAuth::LocalOnly => None,
        };

        Ok(StepImageResolution { resolved, auth })
    }

    async fn pull_image_on_docker_runtime(
        &self,
        choice: &crate::clients::docker::RuntimeChoice,
        auth_ctx: Option<&crate::clients::docker::DockerAuthContext>,
        image: &str,
        registry_auth: Option<&(String, String, String)>,
        log: &mut LogCapture,
    ) -> anyhow::Result<()> {
        let docker_host = match choice {
            crate::clients::docker::RuntimeChoice::RemoteDocker { docker_host, .. } => Some(docker_host.as_str()),
            _ => None,
        };
        let adapter = match choice {
            crate::clients::docker::RuntimeChoice::RemoteDocker { runtime_adapter, .. } => *runtime_adapter,
            _ => crate::clients::docker::RuntimeAdapter::DockerSocket,
        };
        let auth_ref = registry_auth.map(|(h, u, p)| (h.as_str(), u.as_str(), p.as_str()));
        crate::clients::docker::pull_image_on_target(docker_host, auth_ctx, adapter, image, auth_ref)
            .await
            .map_err(|err| anyhow::anyhow!(err))?;
        log.append(&format!("[image] pulled {image}\n"));
        Ok(())
    }

    async fn ensure_docker_image_ready(
        &self,
        choice: &crate::clients::docker::RuntimeChoice,
        auth_ctx: Option<&crate::clients::docker::DockerAuthContext>,
        resolution: &StepImageResolution,
        log: &mut LogCapture,
    ) -> anyhow::Result<String> {
        let docker_host = match choice {
            crate::clients::docker::RuntimeChoice::RemoteDocker { docker_host, .. } => Some(docker_host.as_str()),
            _ => None,
        };
        let adapter = match choice {
            crate::clients::docker::RuntimeChoice::RemoteDocker { runtime_adapter, .. } => *runtime_adapter,
            _ => crate::clients::docker::RuntimeAdapter::DockerSocket,
        };
        let effective = &resolution.resolved.effective_image;
        match resolution.resolved.effective_pull_policy {
            crate::clients::docker::ImagePullPolicy::Always => {
                self.pull_image_on_docker_runtime(choice, auth_ctx, effective, resolution.auth.as_ref(), log)
                    .await?;
                Ok(effective.clone())
            }
            crate::clients::docker::ImagePullPolicy::IfNotPresent => {
                let groups = vec![resolution.resolved.local_candidates.clone()];
                let hits = crate::clients::docker::inspect_local_images(
                    docker_host,
                    auth_ctx,
                    adapter,
                    &groups,
                )
                .await
                .unwrap_or_else(|err| {
                    log.append(&format!("[image] local inspect skipped ({err}), falling back to pull\n"));
                    vec![None]
                });
                if let Some(Some(hit)) = hits.into_iter().next() {
                    log.append(&format!("[image] local cache hit: {hit}\n"));
                    return Ok(hit);
                }
                self.pull_image_on_docker_runtime(choice, auth_ctx, effective, resolution.auth.as_ref(), log)
                    .await?;
                Ok(effective.clone())
            }
            crate::clients::docker::ImagePullPolicy::Never => {
                let groups = vec![resolution.resolved.local_candidates.clone()];
                let hits = crate::clients::docker::inspect_local_images(
                    docker_host,
                    auth_ctx,
                    adapter,
                    &groups,
                )
                .await
                .map_err(|err| anyhow::anyhow!("离线本地镜像检查失败: {err}"))?;
                if let Some(Some(hit)) = hits.into_iter().next() {
                    log.append(&format!("[image] offline cache hit: {hit}\n"));
                    return Ok(hit);
                }
                Err(anyhow::anyhow!(
                    "离线策略（pull_policy=never）下宿主机缺少本地镜像 '{}'（已检查候选: {}），请先执行预检确认或手工导入",
                    resolution.resolved.original_image,
                    resolution.resolved.local_candidates.join(", ")
                ))
            }
        }
    }

    async fn collect_merged_registry_entries_with_reg(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        explicit_reg: Option<&ResolvedArtifactRegistry>,
        explicit_cred: Option<&str>,
        env_name: Option<&str>,
        destination: &str,
        include_env_bindings: bool,
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        let mut entries: Vec<(String, String, String)> = Vec::new();
        let mut seen_hosts: std::collections::HashSet<String> = std::collections::HashSet::new();

        if let Some(reg_res) = explicit_reg {
            if let Some((host, username, password)) = &reg_res.auth {
                let key = host.to_ascii_lowercase();
                if seen_hosts.insert(key) {
                    entries.push((host.clone(), username.clone(), password.clone()));
                }
            }
        } else if let Some(cred_name) = explicit_cred.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((host, username, password)) = self
                .load_registry_login_with_host(build_id, project_id, masker, cred_name)
                .await?
            {
                let reg = host
                    .or_else(|| crate::clients::docker::registry_of_image(destination).map(str::to_string))
                    .unwrap_or_else(|| "index.docker.io".to_string());
                let key = reg.to_ascii_lowercase();
                if seen_hosts.insert(key) {
                    entries.push((reg, username, password));
                }
            }
        }

        if include_env_bindings {
            let bindings = self
                .load_env_bound_registries(build_id, project_id, masker, env_name)
                .await?;
            for (reg, _prefix, username, password, _is_def) in bindings {
                let key = reg.to_ascii_lowercase();
                if seen_hosts.insert(key) {
                    entries.push((reg, username, password));
                }
            }
        }

        Ok(entries)
    }

    async fn create_ephemeral_registry_secret_with_reg(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        kube: &KubeClient,
        namespace: &str,
        explicit_reg: Option<&ResolvedArtifactRegistry>,
        explicit_cred: Option<&str>,
        env_name: Option<&str>,
        destination: &str,
        include_env_bindings: bool,
    ) -> anyhow::Result<Option<String>> {
        let entries = self
            .collect_merged_registry_entries_with_reg(
                build_id,
                project_id,
                masker,
                explicit_reg,
                explicit_cred,
                env_name,
                destination,
                include_env_bindings,
            )
            .await?;
        if entries.is_empty() {
            return Ok(None);
        }

        let docker_config = steps::kaniko_build::generate_multi_registry_docker_config(&entries);
        let build_short = &build_id.simple().to_string()[..8];
        let rand_short = &Uuid::new_v4().simple().to_string()[..8];
        let secret_name = format!("sunmao-shell-reg-{build_short}-{rand_short}");

        kube.create_docker_registry_secret_for_build(
            namespace,
            &secret_name,
            Some(build_id),
            &docker_config,
        )
        .await?;
        Ok(Some(secret_name))
    }

    async fn create_merged_registry_secret_with_reg(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        kube: &KubeClient,
        namespace: &str,
        explicit_reg: Option<&ResolvedArtifactRegistry>,
        explicit_cred: Option<&str>,
        env_name: Option<&str>,
        destination: &str,
        include_env_bindings: bool,
    ) -> anyhow::Result<Option<String>> {
        let entries = self
            .collect_merged_registry_entries_with_reg(
                build_id,
                project_id,
                masker,
                explicit_reg,
                explicit_cred,
                env_name,
                destination,
                include_env_bindings,
            )
            .await?;
        if entries.is_empty() {
            return Ok(None);
        }

        let docker_config = steps::kaniko_build::generate_multi_registry_docker_config(&entries);
        let suffix = explicit_reg
            .map(|r| r.name.as_str())
            .or_else(|| explicit_cred.filter(|s| !s.trim().is_empty()))
            .or(env_name)
            .unwrap_or("default")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect::<String>();
        let trimmed_suffix = suffix.trim_matches('-');
        let secret_name = if trimmed_suffix.is_empty() {
            format!("sunmao-reg-{}", &build_id.simple().to_string()[..8])
        } else {
            format!("sunmao-reg-{}", &trimmed_suffix[..trimmed_suffix.len().min(48)])
        };

        kube.create_docker_registry_secret_for_build(
            namespace,
            &secret_name,
            Some(build_id),
            &docker_config,
        )
        .await?;
        Ok(Some(secret_name))
    }

    async fn run_control_steps(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        steps: &[StepDef],
        env: &HashMap<String, String>,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        run_settings: &PipelineRunSettings,
    ) -> anyhow::Result<()> {
        let expanded = dsl::expand::expand_for_each(steps.to_vec(), env)
            .map_err(|err| anyhow::anyhow!("control flow expansion failed: {err}"))?;
        for (idx, step) in expanded.iter().enumerate() {
            if let Some(rx) = cancel_rx {
                if *rx.borrow() {
                    return Err(anyhow::anyhow!("build cancelled during control flow step"));
                }
            }
            match Box::pin(self.check_when(build_id, step, idx as i16, env)).await {
                WhenResult::Run => {}
                WhenResult::Skip => continue,
                WhenResult::Error(e) => {
                    let _ = self.ensure_build_step_row(build_id, step.name(), step.step_type()).await;
                    let _ = self.update_step_status(build_id, step.name(), "failed").await;
                    return Err(anyhow::anyhow!("when condition error in '{}': {}", step.name(), e));
                }
            }
            let res = Box::pin(self.execute_single_step(
                build_id,
                project_id,
                masker,
                step,
                idx as i16,
                env,
                branch,
                cancel_rx,
                run_settings,
            ))
            .await;
            if let Err(e) = res {
                if !step.continue_on_error() {
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    async fn load_execution_environments(
        &self,
    ) -> anyhow::Result<Vec<crate::clients::docker::ExecutionEnvironment>> {
        #[derive(sqlx::FromRow)]
        struct ClusterEnvRow {
            name: String,
            kind: String,
            docker_host: Option<String>,
            auth_mode: String,
            runtime_adapter: String,
            recommended_adapter: Option<String>,
            credential_id: Option<String>,
            ssh_host_id: Option<String>,
            k8s_namespace: Option<String>,
            roles: Vec<String>,
            allowed_namespaces: Vec<String>,
            workspace_mode: String,
            enabled: bool,
            is_default: bool,
            sh_addr: Option<String>,
            sh_port: Option<i32>,
            sh_user: Option<String>,
            sh_cred_id: Option<String>,
        }

        let rows: Vec<ClusterEnvRow> = sqlx::query_as(
            "SELECT cc.name, cc.kind, cc.docker_host, cc.auth_mode, cc.runtime_adapter, \
                    cc.last_test_details->>'recommended_adapter' AS recommended_adapter, \
                    cc.credential_id::text, cc.ssh_host_id::text, cc.k8s_namespace, \
                    cc.roles, cc.allowed_namespaces, cc.workspace_mode, cc.enabled, cc.is_default, \
                    sh.address AS sh_addr, sh.port AS sh_port, sh.username AS sh_user, \
                    sh.credential_id::text AS sh_cred_id \
             FROM container_clusters cc \
             LEFT JOIN ssh_hosts sh ON sh.id = cc.ssh_host_id",
        )
        .fetch_all(&self.db)
        .await
        .map_err(|err| anyhow::anyhow!("failed to load container clusters: {err}"))?;

        rows.into_iter()
            .map(|row| {
                let kind = crate::clients::docker::parse_kind(&row.kind)
                    .map_err(|err| anyhow::anyhow!(err))?;
                let auth_mode_parsed = crate::clients::docker::parse_auth_mode(&row.auth_mode)
                    .map_err(|err| anyhow::anyhow!(err))?;
                let runtime_adapter =
                    crate::clients::docker::parse_runtime_adapter(&row.runtime_adapter)
                        .unwrap_or_default();
                let recommended_adapter = row
                    .recommended_adapter
                    .as_deref()
                    .and_then(|r| crate::clients::docker::parse_runtime_adapter(r).ok())
                    .filter(|a| *a != crate::clients::docker::RuntimeAdapter::Auto);

                let (eff_host, eff_cred) = if auth_mode_parsed == crate::clients::docker::DockerAuthMode::SshHost {
                    let addr = row.sh_addr.ok_or_else(|| {
                        anyhow::anyhow!("cluster '{}' ssh_host_id missing host row", row.name)
                    })?;
                    let user = row.sh_user.unwrap_or_else(|| "root".to_string());
                    let port = row.sh_port.unwrap_or(22);
                    (Some(format!("ssh://{user}@{addr}:{port}")), row.sh_cred_id)
                } else {
                    (row.docker_host, row.credential_id)
                };

                Ok(crate::clients::docker::ExecutionEnvironment {
                    name: row.name,
                    kind,
                    docker_host: eff_host,
                    auth_mode: auth_mode_parsed,
                    runtime_adapter,
                    recommended_adapter,
                    credential_id: eff_cred,
                    ssh_host_id: row.ssh_host_id,
                    k8s_namespace: row.k8s_namespace,
                    roles: row.roles,
                    allowed_namespaces: row.allowed_namespaces,
                    workspace_mode: row.workspace_mode,
                    enabled: row.enabled,
                    is_default: row.is_default,
                })
            })
            .collect()
    }

    async fn prepare_docker_runtime(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        registered: &[crate::clients::docker::ExecutionEnvironment],
        choice: &mut crate::clients::docker::RuntimeChoice,
        log: &mut LogCapture,
    ) -> anyhow::Result<Option<crate::clients::docker::DockerAuthContext>> {
        let auth_ctx = self
            .load_docker_auth_context(build_id, project_id, masker, choice)
            .await?;

        if let crate::clients::docker::RuntimeChoice::RemoteDocker {
            name,
            docker_host,
            auth_mode,
            runtime_adapter,
            ..
        } = choice
        {
            if auth_mode.is_ssh() {
                let needs_cold_probe = registered
                    .iter()
                    .find(|env| env.name == *name)
                    .is_some_and(|env| {
                        env.runtime_adapter == crate::clients::docker::RuntimeAdapter::Auto
                            && env.recommended_adapter.is_none()
                    });
                if needs_cold_probe {
                    let probe = crate::clients::docker::probe_remote_ssh_runtime(
                        docker_host,
                        auth_ctx.as_ref(),
                        crate::clients::docker::RuntimeAdapter::Auto,
                    )
                    .await;
                    let detected_runtime = probe.diagnostics.detected_runtime.clone();
                    let details_json = serde_json::to_value(&probe.diagnostics).ok();
                    let _ = sqlx::query(
                        "UPDATE container_clusters \
                         SET last_tested_at = now(), last_test_ok = $2, last_test_message = $3, \
                             detected_runtime = COALESCE($4, detected_runtime), last_test_details = $5, updated_at = now() \
                         WHERE name = $1",
                    )
                    .bind(name.as_str())
                    .bind(probe.ok)
                    .bind(&probe.message)
                    .bind(&detected_runtime)
                    .bind(&details_json)
                    .execute(&self.db)
                    .await;
                    if let Some(rec) = probe
                        .diagnostics
                        .effective_adapter
                        .as_deref()
                        .or(probe.diagnostics.recommended_adapter.as_deref())
                        .and_then(|s| crate::clients::docker::parse_runtime_adapter(s).ok())
                        .filter(|a| *a != crate::clients::docker::RuntimeAdapter::Auto)
                    {
                        *runtime_adapter = rec;
                        log.append(&format!(
                            "[runtime] auto-probed adapter={} for cluster '{}'\n",
                            rec.as_str(),
                            name
                        ));
                    } else if !probe.ok {
                        log.append(&format!("[runtime] preflight note: {}\n", probe.message));
                    }
                }
                log.append(&format!(
                    "[runtime] cluster={} adapter={} target={}\n",
                    name,
                    runtime_adapter.as_str(),
                    crate::clients::docker::redact_docker_host(docker_host)
                ));
            }
        }

        Ok(auth_ctx)
    }

    /// 根据 RuntimeChoice 加载容器执行环境的临时认证上下文（LocalConfig 隔离 DOCKER_CONFIG，或 mTLS / SSH）
    async fn load_docker_auth_context(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        choice: &crate::clients::docker::RuntimeChoice,
    ) -> anyhow::Result<Option<crate::clients::docker::DockerAuthContext>> {
        let (auth_mode, credential_id) = match choice {
            crate::clients::docker::RuntimeChoice::LocalDocker => {
                return Ok(Some(crate::clients::docker::DockerAuthContext::from_material(
                    crate::clients::docker::DockerAuthMaterial::LocalConfig,
                )?));
            }
            crate::clients::docker::RuntimeChoice::RemoteDocker {
                auth_mode,
                credential_id,
                ..
            } => (auth_mode, credential_id),
            _ => return Ok(None),
        };
        if matches!(
            auth_mode,
            crate::clients::docker::DockerAuthMode::None | crate::clients::docker::DockerAuthMode::Local
        ) {
            return Ok(Some(crate::clients::docker::DockerAuthContext::from_material(
                crate::clients::docker::DockerAuthMaterial::LocalConfig,
            )?));
        }
        let cid_str = credential_id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("remote docker auth requires credential_id"))?;
        let cid = Uuid::parse_str(cid_str)
            .map_err(|e| anyhow::anyhow!("invalid credential_id '{cid_str}': {e}"))?;
        let (_name, _cred_type, data) = self
            .resolve_credential_by_id(build_id, project_id, cid, masker)
            .await?;
        let material = match auth_mode {
            crate::clients::docker::DockerAuthMode::Tls => {
                let ca_cert = data["ca_cert"].as_str().unwrap_or_default().to_string();
                let client_cert = data["client_cert"].as_str().unwrap_or_default().to_string();
                let client_key = data["client_key"]
                    .as_str()
                    .or_else(|| data["client_private_key"].as_str())
                    .unwrap_or_default()
                    .to_string();
                if ca_cert.trim().is_empty()
                    || client_cert.trim().is_empty()
                    || client_key.trim().is_empty()
                {
                    return Err(anyhow::anyhow!(
                        "docker_tls credential '{cid}' must contain ca_cert, client_cert and client_key"
                    ));
                }
                crate::clients::docker::DockerAuthMaterial::Tls {
                    ca_cert,
                    client_cert,
                    client_key,
                }
            }
            crate::clients::docker::DockerAuthMode::Ssh | crate::clients::docker::DockerAuthMode::SshHost => {
                let private_key = data["private_key"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("ssh_key credential '{cid}' missing private_key"))?
                    .to_string();
                let passphrase = data["passphrase"].as_str().map(str::to_string);
                crate::clients::docker::DockerAuthMaterial::Ssh {
                    private_key,
                    passphrase,
                }
            }
            crate::clients::docker::DockerAuthMode::None | crate::clients::docker::DockerAuthMode::Local => {
                return Ok(None)
            }
        };
        Ok(Some(crate::clients::docker::DockerAuthContext::from_material(
            material,
        )?))
    }

    /// 按 credential_id 加载 kubeconfig 并创建外部 KubeClient
    async fn load_kube_client_by_credential_id(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        cid_str: &str,
    ) -> anyhow::Result<KubeClient> {
        let cid = Uuid::parse_str(cid_str)
            .map_err(|e| anyhow::anyhow!("invalid kubeconfig credential_id '{cid_str}': {e}"))?;
        let (_name, _cred_type, data) = self
            .resolve_credential_by_id(build_id, project_id, cid, masker)
            .await?;
        let content = data["content"]
            .as_str()
            .or_else(|| data["kubeconfig"].as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing content in kubeconfig credential '{cid}'"))?;
        KubeClient::from_kubeconfig_yaml(content).await
    }

    /// 从 DB 查找 ssh_key 凭证并解密取出私钥
    async fn load_ssh_private_key(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        cred_name: &str,
    ) -> anyhow::Result<String> {
        let (_id, _cred_type, data) = self
            .resolve_credential_by_name(build_id, project_id, cred_name, masker)
            .await?;

        let private_key = data["private_key"].as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing private_key in SSH credential '{}'", cred_name))?;
        Ok(private_key.to_string())
    }

    async fn load_project_repo_url(&self, build_id: Uuid) -> anyhow::Result<Option<String>> {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT p.repo_url FROM builds b \
             JOIN pipelines pl ON pl.id = b.pipeline_id \
             JOIN projects p ON p.id = pl.project_id \
             WHERE b.id = $1",
        )
        .bind(build_id)
        .fetch_optional(&self.db)
        .await
        .map_err(|err| anyhow::anyhow!("failed to load project repo: {err}"))?;
        Ok(row.map(|(url,)| url).filter(|url| !url.trim().is_empty()))
    }

    async fn load_project_git_provider_tls(
        &self,
        build_id: Uuid,
    ) -> anyhow::Result<Option<(Option<String>, bool)>> {
        let row: Option<(Option<String>, bool)> = sqlx::query_as(
            "SELECT gp.ca_cert, gp.tls_verify FROM builds b \
             JOIN pipelines pl ON pl.id = b.pipeline_id \
             JOIN projects p ON p.id = pl.project_id \
             JOIN git_providers gp ON gp.id = p.git_provider_id \
             WHERE b.id = $1",
        )
        .bind(build_id)
        .fetch_optional(&self.db)
        .await?;
        Ok(row)
    }

    async fn load_project_git_credential(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
    ) -> anyhow::Result<Option<steps::git_clone::GitCredential>> {
        let row: Option<(Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "SELECT p.credential_id, gp.credential_id FROM builds b \
             JOIN pipelines pl ON pl.id = b.pipeline_id \
             JOIN projects p ON p.id = pl.project_id \
             LEFT JOIN git_providers gp ON gp.id = p.git_provider_id \
             WHERE b.id = $1",
        )
        .bind(build_id)
        .fetch_optional(&self.db)
        .await
        .map_err(|err| anyhow::anyhow!("failed to load project git credential: {err}"))?;

        let Some(cred_id) = row.and_then(|(pc, gpc)| pc.or(gpc)) else {
            return Ok(None);
        };
        let (_name, cred_type, data) = self
            .resolve_credential_by_id(build_id, project_id, cred_id, masker)
            .await?;
        let username = git_username(&cred_type, &data);
        let token = data["token"]
            .as_str()
            .or_else(|| data["password"].as_str())
            .map(|s| s.to_string());
        let private_key = data["private_key"].as_str().map(|s| s.to_string());
        if token.is_none() && private_key.is_none() {
            return Ok(None);
        }
        Ok(Some(steps::git_clone::GitCredential {
            username,
            token,
            private_key,
            ..Default::default()
        }))
    }

    /// 从 DB 查找 git 凭证并解密，构造 GitCredential
    ///
    /// 兼容多种字段命名：HTTPS 用 `token`/`password`（+ 可选 `username`），
    /// SSH 用 `private_key`。加密字段在此解密。
    async fn load_git_credential(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        cred_name: &str,
    ) -> anyhow::Result<steps::git_clone::GitCredential> {
        let (_id, cred_type, data) = self
            .resolve_credential_by_name(build_id, project_id, cred_name, masker)
            .await?;

        let username = git_username(&cred_type, &data);
        let token = data["token"]
            .as_str()
            .or_else(|| data["password"].as_str())
            .map(|s| s.to_string());
        let private_key = data["private_key"].as_str().map(|s| s.to_string());

        if token.is_none() && private_key.is_none() {
            return Err(anyhow::anyhow!(
                "Git credential '{}' has neither token/password nor private_key",
                cred_name
            ));
        }
        Ok(steps::git_clone::GitCredential {
            username,
            token,
            private_key,
            ..Default::default()
        })
    }

    /// 从 DB 加载平台托管的 Helm Chart 模板文件集（支持按 `version` 查询 `helm_chart_versions`）
    async fn load_helm_chart_files(
        &self,
        chart_name: &str,
        version: Option<&str>,
    ) -> anyhow::Result<(std::collections::BTreeMap<String, String>, Option<String>)> {
        if let Some(ver) = version.map(str::trim).filter(|s| !s.is_empty()) {
            let ver_row: Option<(serde_json::Value,)> = sqlx::query_as(
                "SELECT hcv.files FROM helm_chart_versions hcv \
                 JOIN helm_charts hc ON hc.id = hcv.chart_id \
                 WHERE hc.name = $1 AND hcv.version = $2",
            )
            .bind(chart_name)
            .bind(ver)
            .fetch_optional(&self.db)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to load platform helm chart '{chart_name}@{ver}': {e}"))?;
            let Some((files_json,)) = ver_row else {
                anyhow::bail!("Platform Helm chart '{chart_name}' version '{ver}' not found");
            };
            let files = serde_json::from_value(files_json)
                .map_err(|e| anyhow::anyhow!("Invalid files JSON in helm chart '{chart_name}@{ver}': {e}"))?;
            return Ok((files, Some(ver.to_string())));
        }

        let row: Option<(String, serde_json::Value)> =
            sqlx::query_as("SELECT version, files FROM helm_charts WHERE name = $1")
                .bind(chart_name)
                .fetch_optional(&self.db)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load platform helm chart '{}': {}", chart_name, e))?;
        let Some((active_ver, files_json)) = row else {
            return Err(anyhow::anyhow!(
                "Platform Helm chart template '{}' not found",
                chart_name
            ));
        };
        let files: std::collections::BTreeMap<String, String> = serde_json::from_value(files_json)
            .map_err(|e| anyhow::anyhow!("Invalid files JSON in helm chart '{}': {}", chart_name, e))?;
        Ok((files, Some(active_ver)))
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_target_k8s_client(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        target_cluster: Option<&str>,
        kubeconfig_cred: Option<&str>,
        build_cluster: Option<&str>,
        target_namespace: Option<&str>,
        log: &mut LogCapture,
    ) -> anyhow::Result<(Option<KubeClient>, Option<String>)> {
        if let Some(tc_name) = target_cluster.map(str::trim).filter(|s| !s.is_empty()) {
            let row: Option<(String, Option<Uuid>, Vec<String>, Vec<String>, Option<String>, bool, String, Option<Uuid>)> = sqlx::query_as(
                "SELECT kind, credential_id, roles, allowed_namespaces, k8s_namespace, enabled, scope, project_id \
                 FROM container_clusters WHERE name = $1 LIMIT 1",
            )
            .bind(tc_name)
            .fetch_optional(&self.db)
            .await?;
            let Some((kind, cred_id, roles, allowed_ns, default_ns, enabled, scope, c_pid)) = row else {
                anyhow::bail!("target_cluster '{tc_name}' not found");
            };
            if !enabled {
                anyhow::bail!("target_cluster '{tc_name}' is disabled");
            }
            if scope != "global" && (project_id.is_none() || c_pid != project_id) {
                anyhow::bail!("target_cluster '{tc_name}' is scoped to another project");
            }
            if !matches!(kind.as_str(), "in_cluster_kubernetes" | "kubernetes") {
                anyhow::bail!("target_cluster '{tc_name}' must be a Kubernetes cluster (got '{kind}')");
            }
            if !roles.iter().any(|r| r == "deploy_target") {
                anyhow::bail!("container cluster '{tc_name}' does not have 'deploy_target' role");
            }
            if let Some(ns) = target_namespace.map(str::trim).filter(|s| !s.is_empty()) {
                if !allowed_ns.is_empty() && !allowed_ns.iter().any(|a| a == ns) {
                    anyhow::bail!(
                        "namespace '{ns}' is not in allowed_namespaces {:?} of cluster '{tc_name}'",
                        allowed_ns
                    );
                }
            }
            log.append(&format!("[deploy] target_cluster: {tc_name} ({kind})\n"));
            if kind == "in_cluster_kubernetes" {
                return Ok((None, default_ns));
            }
            let cid = cred_id
                .ok_or_else(|| anyhow::anyhow!("target_cluster '{tc_name}' missing kubeconfig credential"))?;
            let client = self
                .load_kube_client_by_credential_id(build_id, project_id, masker, &cid.to_string())
                .await?;
            return Ok((Some(client), default_ns));
        }

        if let Some(cred_name) = kubeconfig_cred.map(str::trim).filter(|s| !s.is_empty()) {
            let kc_yaml = self
                .load_kubeconfig_credential(build_id, project_id, masker, cred_name)
                .await?;
            log.append(&format!("[deploy] Using kubeconfig credential '{cred_name}'\n"));
            return Ok((Some(KubeClient::from_kubeconfig_yaml(&kc_yaml).await?), None));
        }

        if let Some(bc_name) = build_cluster.map(str::trim).filter(|s| !s.is_empty()) {
            let row: Option<(String, Option<Uuid>, Vec<String>, Vec<String>, Option<String>, bool)> = sqlx::query_as(
                "SELECT kind, credential_id, roles, allowed_namespaces, k8s_namespace, enabled \
                 FROM container_clusters WHERE name = $1 LIMIT 1",
            )
            .bind(bc_name)
            .fetch_optional(&self.db)
            .await?;
            if let Some((kind, cred_id, roles, allowed_ns, default_ns, enabled)) = row {
                if enabled
                    && matches!(kind.as_str(), "in_cluster_kubernetes" | "kubernetes")
                    && roles.iter().any(|r| r == "deploy_target")
                {
                    if let Some(ns) = target_namespace.map(str::trim).filter(|s| !s.is_empty()) {
                        if !allowed_ns.is_empty() && !allowed_ns.iter().any(|a| a == ns) {
                            anyhow::bail!(
                                "namespace '{ns}' is not in allowed_namespaces {:?} of cluster '{bc_name}'",
                                allowed_ns
                            );
                        }
                    }
                    if kind == "in_cluster_kubernetes" {
                        return Ok((None, default_ns));
                    }
                    if let Some(cid) = cred_id {
                        let client = self
                            .load_kube_client_by_credential_id(build_id, project_id, masker, &cid.to_string())
                            .await?;
                        return Ok((Some(client), default_ns));
                    }
                }
            }
        }

        Ok((None, None))
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_target_kubeconfig_yaml(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        target_cluster: Option<&str>,
        kubeconfig_cred: Option<&str>,
        build_cluster: Option<&str>,
        target_namespace: Option<&str>,
        log: &mut LogCapture,
    ) -> anyhow::Result<Option<String>> {
        if let Some(tc_name) = target_cluster.map(str::trim).filter(|s| !s.is_empty()) {
            let row: Option<(String, Option<Uuid>, Vec<String>, Vec<String>, bool, String, Option<Uuid>)> = sqlx::query_as(
                "SELECT kind, credential_id, roles, allowed_namespaces, enabled, scope, project_id \
                 FROM container_clusters WHERE name = $1 LIMIT 1",
            )
            .bind(tc_name)
            .fetch_optional(&self.db)
            .await?;
            let Some((kind, cred_id, roles, allowed_ns, enabled, scope, c_pid)) = row else {
                anyhow::bail!("target_cluster '{tc_name}' not found");
            };
            if !enabled {
                anyhow::bail!("target_cluster '{tc_name}' is disabled");
            }
            if scope != "global" && (project_id.is_none() || c_pid != project_id) {
                anyhow::bail!("target_cluster '{tc_name}' is scoped to another project");
            }
            if !matches!(kind.as_str(), "in_cluster_kubernetes" | "kubernetes") {
                anyhow::bail!("target_cluster '{tc_name}' must be a Kubernetes cluster (got '{kind}')");
            }
            if !roles.iter().any(|r| r == "deploy_target") {
                anyhow::bail!("container cluster '{tc_name}' does not have 'deploy_target' role");
            }
            if let Some(ns) = target_namespace.map(str::trim).filter(|s| !s.is_empty()) {
                if !allowed_ns.is_empty() && !allowed_ns.iter().any(|a| a == ns) {
                    anyhow::bail!(
                        "namespace '{ns}' is not in allowed_namespaces {:?} of cluster '{tc_name}'",
                        allowed_ns
                    );
                }
            }
            log.append(&format!("[helm_deploy] target_cluster: {tc_name} ({kind})\n"));
            if kind == "in_cluster_kubernetes" {
                return Ok(None);
            }
            let cid = cred_id
                .ok_or_else(|| anyhow::anyhow!("target_cluster '{tc_name}' missing kubeconfig credential"))?;
            let (_name, _ctype, data) = self
                .resolve_credential_by_id(build_id, project_id, cid, masker)
                .await?;
            let content = data["content"]
                .as_str()
                .or_else(|| data["kubeconfig"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("target_cluster '{tc_name}' kubeconfig credential missing content"))?;
            return Ok(Some(content.to_string()));
        }

        if let Some(cred_name) = kubeconfig_cred.map(str::trim).filter(|s| !s.is_empty()) {
            return Ok(Some(
                self.load_kubeconfig_credential(build_id, project_id, masker, cred_name)
                    .await?,
            ));
        }

        if let Some(bc_name) = build_cluster.map(str::trim).filter(|s| !s.is_empty()) {
            let row: Option<(String, Option<Uuid>, Vec<String>, Vec<String>, bool)> = sqlx::query_as(
                "SELECT kind, credential_id, roles, allowed_namespaces, enabled \
                 FROM container_clusters WHERE name = $1 LIMIT 1",
            )
            .bind(bc_name)
            .fetch_optional(&self.db)
            .await?;
            if let Some((kind, cred_id, roles, allowed_ns, enabled)) = row {
                if enabled
                    && matches!(kind.as_str(), "in_cluster_kubernetes" | "kubernetes")
                    && roles.iter().any(|r| r == "deploy_target")
                {
                    if let Some(ns) = target_namespace.map(str::trim).filter(|s| !s.is_empty()) {
                        if !allowed_ns.is_empty() && !allowed_ns.iter().any(|a| a == ns) {
                            anyhow::bail!(
                                "namespace '{ns}' is not in allowed_namespaces {:?} of cluster '{bc_name}'",
                                allowed_ns
                            );
                        }
                    }
                    if kind == "kubernetes" {
                        if let Some(cid) = cred_id {
                            let (_name, _ctype, data) = self
                                .resolve_credential_by_id(build_id, project_id, cid, masker)
                                .await?;
                            if let Some(content) = data["content"]
                                .as_str()
                                .or_else(|| data["kubeconfig"].as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                return Ok(Some(content.to_string()));
                            }
                        }
                    }
                }
            }
        }

        Ok(None)
    }

    fn resolve_target_docker_cluster(
        &self,
        cluster_name: &str,
        registered: &[crate::clients::docker::ExecutionEnvironment],
    ) -> anyhow::Result<crate::clients::docker::RuntimeChoice> {
        let name = cluster_name.trim();
        let Some(env) = registered.iter().find(|e| e.name == name) else {
            anyhow::bail!("target_cluster '{name}' not found");
        };
        if !env.enabled {
            anyhow::bail!("target_cluster '{name}' is disabled");
        }
        if env.kind != crate::clients::docker::EnvKind::DockerHost {
            anyhow::bail!("target_cluster '{name}' must be a docker_host cluster for container_deploy");
        }
        if !env.has_role("deploy_target") {
            anyhow::bail!("container cluster '{name}' does not have 'deploy_target' role");
        }
        if env.auth_mode == crate::clients::docker::DockerAuthMode::Local {
            return Ok(crate::clients::docker::RuntimeChoice::LocalDocker);
        }
        let docker_host = env
            .docker_host
            .clone()
            .filter(|h| !h.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("docker_host cluster '{name}' missing endpoint"))?;
        let runtime_adapter = crate::clients::docker::RuntimeAdapter::resolve_effective(
            env.runtime_adapter,
            env.recommended_adapter,
            env.auth_mode,
        );
        Ok(crate::clients::docker::RuntimeChoice::RemoteDocker {
            name: env.name.clone(),
            docker_host,
            auth_mode: env.auth_mode,
            runtime_adapter,
            credential_id: env.credential_id.clone(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_build_workspace_mount(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        kube: &KubeClient,
        namespace: &str,
        cluster_name: Option<&str>,
        work_dir: &str,
        is_external_k8s: bool,
        run_settings: &PipelineRunSettings,
        log: &mut LogCapture,
    ) -> anyhow::Result<Option<crate::workspace::KubeWorkspaceMount>> {
        let ws_row: Option<(String, serde_json::Value)> = if let Some(cname) = cluster_name.map(str::trim).filter(|s| !s.is_empty()) {
            sqlx::query_as("SELECT workspace_mode, workspace_config FROM container_clusters WHERE name = $1 LIMIT 1")
                .bind(cname)
                .fetch_optional(&self.db)
                .await?
        } else {
            sqlx::query_as(
                "SELECT workspace_mode, workspace_config FROM container_clusters \
                 WHERE kind IN ('in_cluster_kubernetes', 'kubernetes') AND is_default = true AND enabled = true \
                 ORDER BY (kind = 'in_cluster_kubernetes') DESC LIMIT 1",
            )
            .fetch_optional(&self.db)
            .await?
        };

        let mode = match ws_row {
            Some((m, cfg)) => crate::workspace::parse_workspace_mode(&m, &cfg)
                .map_err(|e| anyhow::anyhow!(e))?,
            None => crate::workspace::WorkspaceMode::LocalHostPath,
        };

        match mode {
            crate::workspace::WorkspaceMode::LocalHostPath => {
                if is_external_k8s {
                    anyhow::bail!(
                        "External Kubernetes cluster '{}' cannot mount local workspace hostPath; configure object_store or kube_pvc workspace_mode or disable workspace:true",
                        cluster_name.unwrap_or("kubernetes")
                    );
                }
                Ok(Some(crate::workspace::KubeWorkspaceMount::HostPath {
                    host_path: work_dir.to_string(),
                    node_name: pod_node_name(),
                }))
            }
            crate::workspace::WorkspaceMode::ObjectStore(cfg) => {
                let s3 = self
                    .build_s3_client_from_cfg(build_id, project_id, masker, &cfg)
                    .await?;
                let obj_key = crate::workspace::build_workspace_object_key(&cfg.prefix, build_id);
                let tar_bytes = tokio::task::spawn_blocking({
                    let path = std::path::PathBuf::from(work_dir);
                    move || crate::workspace::pack_directory_tar(&path)
                })
                .await
                .map_err(|e| anyhow::anyhow!("workspace tar join failed: {e}"))??;
                s3.put_object(&obj_key, tar_bytes).await?;
                if let Ok(mut list) = run_settings.cleanup_s3_keys.lock() {
                    list.push((cfg.clone(), obj_key.clone()));
                }
                let presigned = s3.presigned_get_url(&obj_key, 900)?;
                let rand_s = &Uuid::new_v4().simple().to_string()[..6];
                let sync_sec = format!("sunmao-ws-sync-{}-{rand_s}", &build_id.simple().to_string()[..8]);
                log.append(&format!(
                    "[workspace] uploaded build workspace to object_store ({}/{})\n",
                    cfg.bucket, obj_key
                ));
                Ok(Some(crate::workspace::KubeWorkspaceMount::ObjectStoreInit {
                    presigned_url: presigned,
                    sync_image: if cfg.sync_image.trim().is_empty() {
                        run_settings.executor_config.default_shell_image.clone()
                    } else {
                        cfg.sync_image.clone()
                    },
                    tls_verify: cfg.tls_verify,
                    ca_cert: (!cfg.ca_cert.trim().is_empty()).then(|| cfg.ca_cert.clone()),
                    secret_name: sync_sec,
                }))
            }
            crate::workspace::WorkspaceMode::KubePvc(cfg) => {
                if cfg.pvc_mode == "shared_static" {
                    let claim = cfg.existing_pvc_name.trim();
                    if claim.is_empty() {
                        anyhow::bail!("kube_pvc shared_static mode requires existing_pvc_name");
                    }
                    let prefix = cfg.sub_path_prefix.trim().trim_matches('/');
                    let sub_path = if prefix.is_empty() {
                        build_id.to_string()
                    } else {
                        format!("{prefix}/{build_id}")
                    };
                    log.append(&format!(
                        "[workspace] mounting shared PVC '{}' (subPath={})\n",
                        claim, sub_path
                    ));
                    Ok(Some(crate::workspace::KubeWorkspaceMount::Pvc {
                        claim_name: claim.to_string(),
                        sub_path: Some(sub_path),
                    }))
                } else {
                    let claim = format!("sunmao-ws-{}", &build_id.simple().to_string()[..8]);
                    let sc = (!cfg.storage_class.trim().is_empty()).then(|| cfg.storage_class.as_str());
                    kube.create_rwx_pvc(
                        namespace,
                        build_id,
                        &claim,
                        sc,
                        &cfg.access_mode,
                        &cfg.size,
                    )
                    .await?;
                    if let Ok(mut list) = run_settings.cleanup_pvcs.lock() {
                        if !list.iter().any(|(ns, p)| ns == namespace && p == &claim) {
                            list.push((namespace.to_string(), claim.clone()));
                        }
                    }
                    log.append(&format!(
                        "[workspace] using dynamic RWX PVC '{}/{}'\n",
                        namespace, claim
                    ));
                    Ok(Some(crate::workspace::KubeWorkspaceMount::Pvc {
                        claim_name: claim,
                        sub_path: None,
                    }))
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_ssh_deploy_targets(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        host_group: Option<&str>,
        host_names: &[String],
        bare_cred: Option<&str>,
        bare_user: Option<&str>,
        bare_hosts: &[String],
        env: &HashMap<String, String>,
    ) -> anyhow::Result<Vec<steps::ssh_deploy::SshTargetHost>> {
        let mut targets = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        if let Some(group_name) = host_group.map(str::trim).filter(|s| !s.is_empty()) {
            let grp: Option<(Uuid, String, Option<Uuid>)> = sqlx::query_as(
                "SELECT id, scope, project_id FROM ssh_host_groups WHERE name = $1 \
                 AND ((scope = 'project' AND $2::uuid IS NOT NULL AND project_id = $2) OR scope = 'global') \
                 ORDER BY (scope = 'project') DESC LIMIT 1",
            )
            .bind(group_name)
            .bind(project_id)
            .fetch_optional(&self.db)
            .await?;
            let Some((gid, _scope, _pid)) = grp else {
                anyhow::bail!("SSH host group '{group_name}' not found or not accessible");
            };
            let rows: Vec<(Uuid, String, String, i32, String, Uuid)> = sqlx::query_as(
                "SELECT h.id, h.name, h.address, h.port, h.username, h.credential_id \
                 FROM ssh_host_group_members m \
                 JOIN ssh_hosts h ON h.id = m.host_id \
                 WHERE m.group_id = $1 \
                 ORDER BY m.sort_order ASC, h.name ASC",
            )
            .bind(gid)
            .fetch_all(&self.db)
            .await?;
            for (hid, hname, addr, port, user, cid) in rows {
                if !seen_ids.insert(hid) {
                    continue;
                }
                let (_cname, _ctype, data) = self
                    .resolve_credential_by_id(build_id, project_id, cid, masker)
                    .await?;
                let pk = data["private_key"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("SSH host '{hname}' credential missing private_key"))?
                    .to_string();
                targets.push(steps::ssh_deploy::SshTargetHost {
                    display_name: hname,
                    address: addr,
                    port: u16::try_from(port).unwrap_or(22),
                    user,
                    private_key: pk,
                });
            }
        }

        for hname in host_names {
            let trimmed = hname.trim();
            if trimmed.is_empty() {
                continue;
            }
            let row: Option<(Uuid, String, String, i32, String, Uuid)> = sqlx::query_as(
                "SELECT id, name, address, port, username, credential_id FROM ssh_hosts \
                 WHERE name = $1 AND ((scope = 'project' AND $2::uuid IS NOT NULL AND project_id = $2) OR scope = 'global') \
                 ORDER BY (scope = 'project') DESC LIMIT 1",
            )
            .bind(trimmed)
            .bind(project_id)
            .fetch_optional(&self.db)
            .await?;
            let Some((hid, name, addr, port, user, cid)) = row else {
                anyhow::bail!("SSH host '{trimmed}' not found or not accessible");
            };
            if !seen_ids.insert(hid) {
                continue;
            }
            let (_cname, _ctype, data) = self
                .resolve_credential_by_id(build_id, project_id, cid, masker)
                .await?;
            let pk = data["private_key"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("SSH host '{name}' credential missing private_key"))?
                .to_string();
            targets.push(steps::ssh_deploy::SshTargetHost {
                display_name: name,
                address: addr,
                port: u16::try_from(port).unwrap_or(22),
                user,
                private_key: pk,
            });
        }

        if targets.is_empty() && !bare_hosts.is_empty() {
            let cred_name = bare_cred
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("ssh_deploy bare hosts mode requires credential"))?;
            let user_name = bare_user
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("ssh_deploy bare hosts mode requires user"))?;
            let pk = self
                .load_ssh_private_key(build_id, project_id, masker, cred_name)
                .await?;
            for raw_h in bare_hosts {
                let expanded = substitute_env(raw_h, env);
                for part in expanded.split(',') {
                    let p = part.trim();
                    if !p.is_empty() {
                        targets.push(steps::ssh_deploy::SshTargetHost {
                            display_name: p.to_string(),
                            address: p.to_string(),
                            port: 22,
                            user: user_name.to_string(),
                            private_key: pk.clone(),
                        });
                    }
                }
            }
        }

        if targets.is_empty() {
            anyhow::bail!("ssh_deploy resolved 0 target hosts");
        }
        Ok(targets)
    }

    /// 从 DB 加载并解密 kubeconfig 凭证
    async fn load_kubeconfig_credential(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        cred_name: &str,
    ) -> anyhow::Result<String> {
        let (_id, _cred_type, data) = self
            .resolve_credential_by_name(build_id, project_id, cred_name, masker)
            .await?;
        let content = data["content"]
            .as_str()
            .or_else(|| data["kubeconfig"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                anyhow::anyhow!("Kubeconfig credential '{}' missing 'content' field", cred_name)
            })?;
        Ok(content.to_string())
    }

    /// 加载 OCI / HTTP Helm 仓库认证（含可选 registry host）
    async fn load_registry_login_with_host(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        cred_name: &str,
    ) -> anyhow::Result<Option<(Option<String>, String, String)>> {
        if cred_name.trim().is_empty() {
            return Ok(None);
        }
        let (_id, _cred_type, data) = self
            .resolve_credential_by_name(build_id, project_id, cred_name, masker)
            .await?;
        let host = data["registry"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let username = data["username"].as_str().unwrap_or("").to_string();
        let password = data["password"]
            .as_str()
            .or_else(|| data["token"].as_str())
            .unwrap_or("")
            .to_string();
        if username.is_empty() || password.is_empty() {
            return Err(anyhow::anyhow!(
                "Registry credential '{}' missing username or password/token",
                cred_name
            ));
        }
        Ok(Some((host, username, password)))
    }

    /// 解析 `cred:<凭证名>.<字段名>`，支持 string/bool/number 字段值；否则原样返回。
    async fn resolve_secret_value(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        raw: &str,
    ) -> anyhow::Result<String> {
        let Some(rest) = raw.trim().strip_prefix("cred:") else {
            return Ok(raw.to_string());
        };
        let (cred_name, field) = rest.split_once('.').ok_or_else(|| {
            anyhow::anyhow!(
                "Invalid cred reference '{}', expected format 'cred:<credential_name>.<field>'",
                raw
            )
        })?;
        let (_id, _cred_type, data) = self
            .resolve_credential_by_name(build_id, project_id, cred_name.trim(), masker)
            .await?;
        let val = data
            .get(field.trim())
            .and_then(json_scalar_to_string)
            .ok_or_else(|| {
                anyhow::anyhow!("Field '{}' not found in credential '{}'", field, cred_name)
            })?;
        masker.register(&val);
        Ok(val)
    }

    /// 将构建全局 `env` 拆分为非敏感 `plain_env` 与解析后的 `secret_env`（任何 `cred:` 引用绝不留存进 `plain_env`）
    async fn extract_env_creds(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        env: &HashMap<String, String>,
    ) -> anyhow::Result<(HashMap<String, String>, BTreeMap<String, String>)> {
        let mut plain = HashMap::new();
        let mut secrets = BTreeMap::new();
        for (k, v) in env {
            if v.trim().starts_with("cred:") {
                let resolved = self.resolve_secret_value(build_id, project_id, masker, v).await?;
                secrets.insert(k.clone(), resolved);
            } else {
                plain.insert(k.clone(), v.clone());
            }
        }
        Ok((plain, secrets))
    }

    /// 先执行 `${VAR}` 替换（若替换结果变成 `cred:<name>.<field>`），再自动从凭证库解出真实密文并注册脱敏。
    async fn resolve_template_and_creds(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        env: &HashMap<String, String>,
        raw: &str,
    ) -> anyhow::Result<(String, bool)> {
        let substituted = substitute_env(raw, env);
        if substituted.trim().starts_with("cred:") {
            let secret = self
                .resolve_secret_value(build_id, project_id, masker, &substituted)
                .await?;
            Ok((secret, true))
        } else {
            Ok((substituted, false))
        }
    }

    /// 为 Shell 步骤安全解析：全局/步骤 `env` 里的 `cred:` 引用 + `shell.credentials` 声明式绑定
    async fn resolve_shell_env_and_credentials(
        &self,
        build_id: Uuid,
        project_id: Option<Uuid>,
        masker: &SecretMasker,
        global_env: &HashMap<String, String>,
        step_env: Option<&HashMap<String, String>>,
        bindings: &[sunmao_shared::pipeline::ShellCredentialBinding],
    ) -> anyhow::Result<(HashMap<String, String>, ResolvedShellInjections)> {
        let (mut plain_global, mut secret_env) = self
            .extract_env_creds(build_id, project_id, masker, global_env)
            .await?;
        let mut plain_env = BTreeMap::new();

        if let Some(s_env) = step_env {
            for (k, v) in s_env {
                let sub = substitute_env(v, &plain_global);
                if sub.trim().starts_with("cred:") {
                    let resolved = self
                        .resolve_secret_value(build_id, project_id, masker, &sub)
                        .await?;
                    plain_env.remove(k);
                    plain_global.remove(k);
                    secret_env.insert(k.clone(), resolved);
                } else if v.trim().starts_with("cred:") {
                    let resolved = self
                        .resolve_secret_value(build_id, project_id, masker, v)
                        .await?;
                    plain_env.remove(k);
                    plain_global.remove(k);
                    secret_env.insert(k.clone(), resolved);
                } else {
                    secret_env.remove(k);
                    plain_env.insert(k.clone(), sub.clone());
                    plain_global.insert(k.clone(), sub);
                }
            }
        }

        let mut mounted_files = Vec::new();
        for (idx, binding) in bindings.iter().enumerate() {
            let cred_name = substitute_env(&binding.credential, &plain_global);
            let cred_name = cred_name.trim();
            if cred_name.is_empty() {
                continue;
            }
            let (_id, _ctype, data) = self
                .resolve_credential_by_name(build_id, project_id, cred_name, masker)
                .await?;
            let Some(obj) = data.as_object() else {
                anyhow::bail!("Credential '{}' payload must be a JSON object", cred_name);
            };

            let is_file_mode = binding.file_env.is_some() || binding.mount_path.is_some();
            if is_file_mode {
                let field_key = if let Some(ref f) = binding.field {
                    f.trim().to_string()
                } else if obj.contains_key("content") {
                    "content".to_string()
                } else if obj.contains_key("private_key") {
                    "private_key".to_string()
                } else {
                    obj.keys()
                        .find(|k| !sunmao_shared::credential_types::INTERNAL_CREDENTIAL_DATA_KEYS.contains(&k.as_str()) && k.as_str() != "filename")
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("Credential '{}' has no readable file field", cred_name))?
                };
                let content_str = obj
                    .get(&field_key)
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("Field '{}' not found or not text in credential '{}'", field_key, cred_name))?;
                masker.register(content_str);

                let default_filename = obj
                    .get("filename")
                    .and_then(|v| v.as_str())
                    .map(sanitize_cred_filename)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| sanitize_cred_filename(&format!("{}_{}", cred_name, field_key)));
                let mount_path = binding
                    .mount_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("/var/run/sunmao-creds/{default_filename}"));
                let secret_key = format!("f{}_{}", idx, default_filename);

                mounted_files.push(steps::shell::ShellMountedFile {
                    key: secret_key,
                    mount_path,
                    content: content_str.as_bytes().to_vec(),
                    env_var: binding
                        .file_env
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                });
            } else if let Some(ref map) = binding.env {
                for (target_env, field_name) in map {
                    let val = obj
                        .get(field_name.trim())
                        .and_then(json_scalar_to_string)
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "Field '{}' not found in credential '{}'",
                                field_name,
                                cred_name
                            )
                        })?;
                    masker.register(&val);
                    secret_env.insert(target_env.clone(), val);
                }
            } else {
                let prefix = binding.env_prefix.as_deref().unwrap_or("");
                for (k, v) in obj {
                    if sunmao_shared::credential_types::INTERNAL_CREDENTIAL_DATA_KEYS.contains(&k.as_str()) {
                        continue;
                    }
                    if let Some(val) = json_scalar_to_string(v) {
                        let env_key = format!("{}{}", prefix, sanitize_env_key(k));
                        masker.register(&val);
                        secret_env.insert(env_key, val);
                    }
                }
            }
        }

        Ok((
            plain_global,
            ResolvedShellInjections {
                plain_env,
                secret_env,
                mounted_files,
            },
        ))
    }
}

#[derive(Debug, Default)]
struct ResolvedShellInjections {
    plain_env: BTreeMap<String, String>,
    secret_env: BTreeMap<String, String>,
    mounted_files: Vec<steps::shell::ShellMountedFile>,
}

impl ResolvedShellInjections {
    fn combined_container_env(&self) -> BTreeMap<String, String> {
        let mut out = self.plain_env.clone();
        for (k, v) in &self.secret_env {
            out.insert(k.clone(), v.clone());
        }
        for mf in &self.mounted_files {
            if let Some(ref ev) = mf.env_var {
                out.insert(ev.clone(), mf.mount_path.clone());
            }
        }
        out
    }
}

struct ShellTempGuard {
    dir: std::path::PathBuf,
    env_file: Option<String>,
    file_mounts: Vec<crate::clients::docker::ShellMountSpec>,
    file_env_paths: Vec<(String, String)>,
}

impl Drop for ShellTempGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
fn set_mode(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn set_mode(_path: &std::path::Path, _mode: u32) {}

fn prepare_host_shell_files(
    mounted_files: &[steps::shell::ShellMountedFile],
) -> anyhow::Result<Option<ShellTempGuard>> {
    if mounted_files.is_empty() {
        return Ok(None);
    }
    let dir = std::env::temp_dir().join(format!("sunmao-host-sec-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir)?;
    set_mode(&dir, 0o700);
    let mut guard = ShellTempGuard {
        dir: dir.clone(),
        env_file: None,
        file_mounts: Vec::new(),
        file_env_paths: Vec::new(),
    };
    for mf in mounted_files {
        let host_path = dir.join(&mf.key);
        std::fs::write(&host_path, &mf.content)?;
        set_mode(&host_path, 0o400);
        if let Some(ref ev) = mf.env_var {
            guard
                .file_env_paths
                .push((ev.clone(), host_path.to_string_lossy().to_string()));
        }
    }
    Ok(Some(guard))
}

fn prepare_docker_env_file_only(
    inj: &ResolvedShellInjections,
) -> anyhow::Result<Option<ShellTempGuard>> {
    let combined = inj.combined_container_env();
    if combined.is_empty() && inj.mounted_files.is_empty() {
        return Ok(None);
    }
    let dir = std::env::temp_dir().join(format!("sunmao-docker-sec-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir)?;
    set_mode(&dir, 0o700);
    let mut guard = ShellTempGuard {
        dir: dir.clone(),
        env_file: None,
        file_mounts: Vec::new(),
        file_env_paths: Vec::new(),
    };
    if !combined.is_empty() {
        let env_path = dir.join(".env");
        let mut content = String::new();
        for (k, v) in &combined {
            if v.contains('\n') || v.contains('\r') {
                anyhow::bail!("环境变量 '{k}' 包含换行符，无法写入 Docker env-file；请改用文件挂载模式");
            }
            content.push_str(&format!("{k}={v}\n"));
        }
        std::fs::write(&env_path, content)?;
        set_mode(&env_path, 0o600);
        guard.env_file = Some(env_path.to_string_lossy().to_string());
    }
    for mf in &inj.mounted_files {
        let host_path = dir.join(&mf.key);
        std::fs::write(&host_path, &mf.content)?;
        set_mode(&host_path, 0o400);
        guard.file_mounts.push(crate::clients::docker::ShellMountSpec {
            host_path: host_path.to_string_lossy().to_string(),
            container_path: mf.mount_path.clone(),
        });
    }
    Ok(Some(guard))
}

async fn execute_local_docker_shell_with_secrets(
    choice: &crate::clients::docker::RuntimeChoice,
    auth: Option<&crate::clients::docker::DockerAuthContext>,
    ready_image: &str,
    script: &str,
    workspace_host_path: Option<&str>,
    inj: &ResolvedShellInjections,
    label: &str,
    log: &mut LogCapture,
) -> anyhow::Result<Option<steps::kaniko_build::CommitInfo>> {
    let _guard = prepare_docker_env_file_only(inj)?;
    let env_file_path = _guard.as_ref().and_then(|g| g.env_file.as_deref());
    let file_mounts: &[crate::clients::docker::ShellMountSpec] =
        _guard.as_ref().map_or(&[], |g| g.file_mounts.as_slice());
    let plan = crate::clients::docker::plan_shell_run_with_secrets(
        choice,
        ready_image,
        script,
        workspace_host_path,
        env_file_path,
        file_mounts,
    )
    .map_err(|err| anyhow::anyhow!(err))?;
    finish_shell_output(
        crate::clients::docker::run_planned(&plan, auth, log).await?,
        label,
        log,
    )
}

fn json_scalar_to_string(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn sanitize_env_key(raw: &str) -> String {
    raw.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

fn sanitize_cred_filename(raw: &str) -> String {
    let base = raw.trim().rsplit(['/', '\\']).next().unwrap_or(raw.trim());
    let sanitized: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        "secret.txt".to_string()
    } else {
        sanitized
    }
}

/// 将平台托管的 Helm Chart 模板安全物化到工作区 `.sunmao-charts/<name>`
fn materialize_helm_chart(
    work_dir: &str,
    chart_name: &str,
    files: &std::collections::BTreeMap<String, String>,
) -> anyhow::Result<String> {
    let safe_name: String = chart_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' })
        .collect();
    if safe_name.is_empty() || safe_name == "." || safe_name == ".." {
        anyhow::bail!("Invalid platform chart name '{}'", chart_name);
    }
    let rel_root = format!(".sunmao-charts/{safe_name}");
    let abs_root = std::path::Path::new(work_dir).join(&rel_root);
    if abs_root.exists() {
        let _ = std::fs::remove_dir_all(&abs_root);
    }
    std::fs::create_dir_all(&abs_root)?;

    for (rel_path, content) in files {
        let p = rel_path.trim();
        if p.is_empty()
            || p.starts_with('/')
            || p.starts_with('\\')
            || p.contains('\\')
            || p.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
        {
            anyhow::bail!("Unsafe file path '{}' in platform helm chart '{}'", p, chart_name);
        }
        let target = abs_root.join(p);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, content)?;
    }
    Ok(rel_root)
}

fn pod_node_name() -> Option<String> {
    std::env::var("SUNMAO_NODE_NAME")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn git_username(cred_type: &str, data: &serde_json::Value) -> Option<String> {
    let trimmed = data
        .get("username")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(value) = trimmed {
        return Some(value.to_string());
    }
    if cred_type == "git_token" {
        return match data.get("provider").and_then(|v| v.as_str()).map(str::trim) {
            Some("github") => Some("x-access-token".to_string()),
            Some("gitee") | Some("gitlab") => Some("oauth2".to_string()),
            _ => None,
        };
    }
    None
}

/// 判断 Helm `chart` 是否为代码仓本地路径（无 `repo_url` 且非 `oci://` / `http(s)://` / `platform://`）。
///
/// 本地路径必须挂载 `/workspace`，避免用户漏勾 `workspace: true` 时 Helm 将 `deploy/helm/app`
/// 误识别为远程仓库名并报 `repo deploy not found`。
pub fn is_local_chart_path(chart: Option<&str>, repo_url: Option<&str>) -> bool {
    if repo_url.map(str::trim).is_some_and(|s| !s.is_empty()) {
        return false;
    }
    let Some(raw) = chart.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    !(raw.starts_with("oci://")
        || raw.starts_with("http://")
        || raw.starts_with("https://")
        || raw.starts_with("platform://"))
}

/// 根据目标镜像引用按 `(registry_host, repo_prefix)` 最长前缀匹配执行环境绑定的仓库；
/// 若没有任何精确 host+prefix 命中，则回退到标记为默认仓库的条目。
#[cfg(test)]
fn match_registry_binding_for_image(
    image: &str,
    bindings: &[(String, Option<String>, String, String, bool)],
) -> Option<(String, String, String)> {
    let trimmed = image.trim();
    let (img_host, img_path) = match crate::clients::docker::registry_of_image(trimmed) {
        Some(h) => {
            let rest = trimmed
                .strip_prefix(h)
                .unwrap_or("")
                .trim_start_matches('/');
            (h.to_ascii_lowercase(), rest.to_string())
        }
        None => ("index.docker.io".to_string(), trimmed.to_string()),
    };
    let img_repo = img_path
        .split('@')
        .next()
        .unwrap_or(&img_path)
        .split(':')
        .next()
        .unwrap_or(&img_path)
        .trim_matches('/')
        .to_ascii_lowercase();

    let mut best: Option<(usize, &(String, Option<String>, String, String, bool))> = None;
    for b in bindings {
        let b_host = b.0.trim().to_ascii_lowercase();
        let host_eq = b_host == img_host
            || (matches!(b_host.as_str(), "docker.io" | "index.docker.io" | "registry-1.docker.io")
                && matches!(img_host.as_str(), "docker.io" | "index.docker.io" | "registry-1.docker.io"));
        if !host_eq {
            continue;
        }
        let score = match b.1.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(prefix) => {
                let p = prefix.trim_matches('/').to_ascii_lowercase();
                if img_repo == p || img_repo.starts_with(&format!("{p}/")) {
                    100 + p.len()
                } else {
                    continue;
                }
            }
            None => 1,
        };
        if best.map(|(s, _)| score > s).unwrap_or(true) {
            best = Some((score, b));
        }
    }

    if let Some((_, b)) = best {
        return Some((b.0.clone(), b.2.clone(), b.3.clone()));
    }
    bindings
        .iter()
        .find(|b| b.4)
        .map(|b| (b.0.clone(), b.2.clone(), b.3.clone()))
}

struct ResolvedArtifactRegistry {
    name: String,
    kind: String,
    endpoint: String,
    default_namespace: String,
    tls_verify: bool,
    ca_cert: Option<String>,
    auth: Option<(String, String, String)>,
}

struct EnvRegistryCredentialRow {
    registry_id: Uuid,
    registry_name: String,
    credential_name: String,
    registry: String,
    repo_prefix: Option<String>,
    priority: i32,
    username: String,
    password: String,
    tls_verify: bool,
    ca_cert: Option<String>,
    is_default: bool,
}

#[derive(Default)]
struct EnvImageContext {
    profile: crate::clients::docker::ImageProfilePlan,
    has_explicit_pull_policy: bool,
    registries: Vec<EnvRegistryCredentialRow>,
}

impl EnvImageContext {
    fn binding_plans(&self) -> Vec<crate::clients::docker::RegistryBindingPlan> {
        self.registries
            .iter()
            .map(|r| crate::clients::docker::RegistryBindingPlan {
                credential_id: r.registry_id.to_string(),
                credential_name: r.credential_name.clone(),
                registry_host: r.registry.clone(),
                repo_prefix: r.repo_prefix.clone().unwrap_or_default(),
                priority: r.priority,
                is_default: r.is_default,
                is_anonymous: r.username.is_empty() || r.password.is_empty(),
            })
            .collect()
    }

    fn legacy_tuples(&self) -> Vec<(String, Option<String>, String, String, bool)> {
        self.registries
            .iter()
            .filter(|r| !r.username.is_empty() && !r.password.is_empty())
            .map(|r| {
                (
                    r.registry.clone(),
                    r.repo_prefix.clone(),
                    r.username.clone(),
                    r.password.clone(),
                    r.is_default,
                )
            })
            .collect()
    }
}

struct StepImageResolution {
    resolved: crate::clients::docker::ResolvedImage,
    auth: Option<(String, String, String)>,
}

fn chosen_env_name<'a>(
    choice: &'a crate::clients::docker::RuntimeChoice,
    requested: Option<&'a str>,
) -> Option<&'a str> {
    match choice {
        crate::clients::docker::RuntimeChoice::RemoteDocker { name, .. } => Some(name.as_str()),
        crate::clients::docker::RuntimeChoice::Kubernetes {
            name: Some(name), ..
        } => Some(name.as_str()),
        _ => requested,
    }
}

/// 从 `container_clusters.image_profile` JSONB 转换规划期 `ImageProfilePlan`
pub(crate) fn image_profile_to_plan(
    val: &serde_json::Value,
) -> (crate::clients::docker::ImageProfilePlan, bool) {
    let has_explicit_pull_policy = val
        .get("pull_policy")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    let dto: sunmao_shared::dto::ImageProfile =
        serde_json::from_value(val.clone()).unwrap_or_default();
    let image_auth_policy =
        crate::clients::docker::parse_image_auth_policy(&dto.image_auth_policy).unwrap_or_default();
    let pull_policy =
        crate::clients::docker::parse_image_pull_policy(&dto.pull_policy).unwrap_or_default();
    let opt_trim = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let plan = crate::clients::docker::ImageProfilePlan {
        image_auth_policy,
        pull_policy,
        git_clone_image: opt_trim(dto.git_clone_image),
        kaniko_image: opt_trim(dto.kaniko_image),
        helm_image: opt_trim(dto.helm_image),
        helm_images: dto.helm_images,
        default_build_image: opt_trim(dto.default_build_image),
        default_runtime_image: opt_trim(dto.default_runtime_image),
        image_aliases: dto.image_aliases,
        registry_mirrors: dto.registry_mirrors,
        required_images: dto.required_images,
    };
    (plan, has_explicit_pull_policy)
}

#[cfg(test)]
mod host_shell_tests {
    #[test]
    fn local_chart_path_detection_handles_all_chart_sources() {
        assert!(super::is_local_chart_path(Some("deploy/helm/dbhub"), None));
        assert!(super::is_local_chart_path(Some("./chart"), Some("")));
        assert!(!super::is_local_chart_path(Some("oci://swr.example/org/app"), None));
        assert!(!super::is_local_chart_path(Some("https://charts.example/app-1.0.tgz"), None));
        assert!(!super::is_local_chart_path(Some("platform://my-chart"), None));
        assert!(!super::is_local_chart_path(Some("nginx"), Some("https://charts.bitnami.com/bitnami")));
        assert!(!super::is_local_chart_path(None, None));
        assert!(!super::is_local_chart_path(Some("   "), None));
    }
    #[tokio::test]
    async fn host_shell_runs_on_this_machine() {
        let shell = super::host_shell_program();
        let output = tokio::process::Command::new(&shell)
            .args(["-c", "echo sunmao-host-shell"])
            .output()
            .await
            .expect("spawn host shell");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("sunmao-host-shell"));
    }

    #[tokio::test]
    async fn print_if_and_while_run_in_the_engine() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://127.0.0.1/sunmao")
            .expect("lazy pool");
        let runner = super::PipelineRunner::new(pool, crate::event::EventBus::new(8));
        let build_id = uuid::Uuid::new_v4();
        let mut env = std::collections::HashMap::new();
        env.insert("IMAGE".into(), "registry.example/go:1".into());
        env.insert("SKIP".into(), "false".into());

        let print = sunmao_shared::pipeline::StepDef::Print {
            name: "start".into(),
            message: "go sample ${IMAGE}".into(),
            when: None,
            continue_on_error: false,
            workspace: false,
            parallel_group: None,
            retries: 0,
            retry_delay_secs: None,
        };
        let masker = crate::log_capture::SecretMasker::new();
        let mut log = crate::log_capture::LogCapture::with_masker(build_id, "start".into(), runner.event_bus.clone(), masker.clone());
        let default_settings = super::PipelineRunSettings::default();
        runner
            .execute_step(build_id, None, &masker, &print, &env, &mut log, "main", None, &default_settings)
            .await
            .expect("print");
        assert!(log.full_log().contains("go sample registry.example/go:1"));

        let gate = sunmao_shared::pipeline::StepDef::If {
            name: "build-gate".into(),
            condition: r#"${SKIP} != "true""#.into(),
            then_steps: vec![],
            else_steps: vec![],
            common: Default::default(),
        };
        let mut if_log = crate::log_capture::LogCapture::with_masker(build_id, "build-gate".into(), runner.event_bus.clone(), masker.clone());
        runner
            .execute_step(build_id, None, &masker, &gate, &env, &mut if_log, "main", None, &default_settings)
            .await
            .expect("if then");
        assert!(if_log.full_log().contains("-> then"), "{}", if_log.full_log());

        env.insert("SKIP".into(), "true".into());
        let mut else_log = crate::log_capture::LogCapture::with_masker(build_id, "build-gate".into(), runner.event_bus.clone(), masker.clone());
        runner
            .execute_step(build_id, None, &masker, &gate, &env, &mut else_log, "main", None, &default_settings)
            .await
            .expect("if else");
        assert!(else_log.full_log().contains("-> else"), "{}", else_log.full_log());

        let cycle = sunmao_shared::pipeline::StepDef::While {
            name: "wait-index".into(),
            condition: r#"${loop_index} != "1""#.into(),
            steps: vec![],
            common: Default::default(),
        };
        let mut while_log = crate::log_capture::LogCapture::with_masker(build_id, "wait-index".into(), runner.event_bus.clone(), masker.clone());
        runner
            .execute_step(build_id, None, &masker, &cycle, &env, &mut while_log, "main", None, &default_settings)
            .await
            .expect("while");
        let text = while_log.full_log();
        assert!(text.contains("iteration 0"), "{text}");
        assert!(text.contains("stopped at loop_index=1"), "{text}");
        assert!(!text.contains("iteration 1"), "{text}");
    }

    #[tokio::test]
    async fn execute_step_with_retries_records_attempts_and_respects_cancel() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://127.0.0.1/sunmao")
            .expect("lazy pool");
        let runner = super::PipelineRunner::new(pool, crate::event::EventBus::new(8));
        let build_id = uuid::Uuid::new_v4();
        let env = std::collections::HashMap::new();
        let masker = crate::log_capture::SecretMasker::new();

        // retries = 2 -> total 3 attempts (1 + 2 retries), with 1s delay
        // Contains " and " + unmatched "((" so minijinja fails evaluation deterministically.
        let failing_if = sunmao_shared::pipeline::StepDef::If {
            name: "flaky-gate".into(),
            condition: "A and ((".into(),
            then_steps: vec![],
            else_steps: vec![],
            common: sunmao_shared::pipeline::StepCommon {
                retries: 2,
                retry_delay_secs: Some(1),
                ..Default::default()
            },
        };
        let mut log = crate::log_capture::LogCapture::with_masker(
            build_id,
            "flaky-gate".into(),
            runner.event_bus.clone(),
            masker.clone(),
        );
        let default_settings = super::PipelineRunSettings::default();
        let (res, attempts) = runner
            .execute_step_with_retries(build_id, None, &masker, &failing_if, &env, &mut log, "main", None, &default_settings)
            .await;
        assert!(res.is_err());
        assert_eq!(attempts, 3);
        let text = log.full_log();
        assert!(text.contains("Attempt 1/3 failed"), "{text}");
        assert!(text.contains("Attempt 2/3 failed"), "{text}");
        assert!(text.contains("重试 #2/3"), "{text}");
        assert!(text.contains("重试 #3/3"), "{text}");

        // sleep_or_cancel aborts immediately when cancel signal fires
        let (tx, rx) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            let _ = tx.send(true);
        });
        let started = std::time::Instant::now();
        let completed = super::PipelineRunner::sleep_or_cancel(60, Some(&rx)).await;
        assert!(!completed);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn test_match_registry_binding_longest_prefix_and_default_fallback() {
        let bindings = vec![
            ("harbor.internal".to_string(), None, "generic".to_string(), "p0".to_string(), false),
            ("harbor.internal".to_string(), Some("team-a".to_string()), "u-a".to_string(), "p1".to_string(), false),
            ("harbor.internal".to_string(), Some("team-a/prod".to_string()), "u-prod".to_string(), "p2".to_string(), false),
            ("default.reg.io".to_string(), None, "u-def".to_string(), "pdef".to_string(), true),
        ];
        // 最长前缀匹配 team-a/prod
        let m1 = super::match_registry_binding_for_image("harbor.internal/team-a/prod/api:v2", &bindings).unwrap();
        assert_eq!(m1.1, "u-prod");
        // 次长前缀匹配 team-a
        let m2 = super::match_registry_binding_for_image("harbor.internal/team-a/dev/api:v2", &bindings).unwrap();
        assert_eq!(m2.1, "u-a");
        // host matches entry with no prefix
        let m3 = super::match_registry_binding_for_image("harbor.internal/other/app:latest", &bindings).unwrap();
        assert_eq!(m3.1, "generic");
        // 未命中 host 时回退默认仓库
        let m4 = super::match_registry_binding_for_image("other.reg.io/foo/bar:1", &bindings).unwrap();
        assert_eq!(m4.0, "default.reg.io");
        assert_eq!(m4.1, "u-def");
    }

    #[test]
    fn test_image_profile_to_plan_parses_slots_and_explicit_pull() {
        let empty = serde_json::json!({});
        let (plan_empty, explicit_empty) = super::image_profile_to_plan(&empty);
        assert!(!explicit_empty);
        assert_eq!(plan_empty.pull_policy, crate::clients::docker::ImagePullPolicy::IfNotPresent);
        assert_eq!(plan_empty.image_auth_policy, crate::clients::docker::ImageAuthPolicy::AutoByDomain);

        let full = serde_json::json!({
            "image_auth_policy": "explicit",
            "pull_policy": "never",
            "kaniko_image": "harbor.corp/ci/kaniko:v1.23.2-debug",
            "helm_image": "harbor.corp/ci/helm:3.16.4",
            "default_runtime_image": "harbor.corp/base/alpine:3.20",
            "registry_mirrors": {
                "docker.io": "harbor.corp/dockerhub-cache"
            }
        });
        let (plan_full, explicit_full) = super::image_profile_to_plan(&full);
        assert!(explicit_full);
        assert_eq!(plan_full.image_auth_policy, crate::clients::docker::ImageAuthPolicy::Explicit);
        assert_eq!(plan_full.pull_policy, crate::clients::docker::ImagePullPolicy::Never);
        assert_eq!(plan_full.kaniko_image.as_deref(), Some("harbor.corp/ci/kaniko:v1.23.2-debug"));
        assert_eq!(plan_full.helm_image.as_deref(), Some("harbor.corp/ci/helm:3.16.4"));
        assert_eq!(plan_full.default_runtime_image.as_deref(), Some("harbor.corp/base/alpine:3.20"));
        assert_eq!(
            plan_full.registry_mirrors.get("docker.io").map(String::as_str),
            Some("harbor.corp/dockerhub-cache")
        );
    }

    #[test]
    fn test_local_config_auth_context_isolates_and_cleans_up() {
        let dir_path = {
            let ctx = crate::clients::docker::DockerAuthContext::from_material(
                crate::clients::docker::DockerAuthMaterial::LocalConfig,
            )
            .expect("local config auth context");
            let mut cmd = tokio::process::Command::new("echo");
            ctx.apply_to_command(&mut cmd);
            let envs: Vec<_> = cmd.as_std().get_envs().collect();
            let docker_cfg = envs
                .iter()
                .find(|(k, _)| *k == "DOCKER_CONFIG")
                .and_then(|(_, v)| v.map(|p| std::path::PathBuf::from(p)))
                .expect("DOCKER_CONFIG env var should be set");
            assert!(docker_cfg.exists());
            docker_cfg
        };
        assert!(!dir_path.exists(), "temp DOCKER_CONFIG dir should be removed on Drop");
    }

    #[test]
    fn test_evaluate_host_shell_image_warn_and_strict() {
        assert_eq!(super::evaluate_host_shell_image(None, false), Ok(None));
        assert_eq!(super::evaluate_host_shell_image(Some("   "), true), Ok(None));

        let warn = super::evaluate_host_shell_image(Some("golang:1.22"), false)
            .expect("non-strict should warn and allow")
            .expect("warning line");
        assert!(warn.contains("WARNING: Host runtime ignores explicit image 'golang:1.22'"));

        let err = super::evaluate_host_shell_image(Some("golang:1.22"), true)
            .expect_err("strict should reject");
        assert!(err.contains("strict_image_runtime"));
        assert!(err.contains("golang:1.22"));
    }

    #[test]
    fn test_shell_image_and_registry_credential_env_substitution() {
        let mut env = std::collections::HashMap::new();
        env.insert("REG".to_string(), "harbor.corp".to_string());
        env.insert("TAG".to_string(), "1.22-alpine".to_string());
        env.insert("CRED_ENV".to_string(), "prod".to_string());
        assert_eq!(
            super::substitute_env("${REG}/base/golang:${TAG}", &env),
            "harbor.corp/base/golang:1.22-alpine"
        );
        assert_eq!(
            super::substitute_env("reg-${CRED_ENV}", &env),
            "reg-prod"
        );
    }

    #[test]
    fn test_resolve_shell_raw_image_four_level_priority_and_profile_rewrite() {
        // 1. step.image wins over all lower tiers
        assert_eq!(
            super::resolve_shell_raw_image(
                Some("  golang:1.22 "),
                Some("node:22-alpine"),
                Some("python:3.12"),
                Some("busybox:1.36"),
                "ubuntu:24.04",
            ),
            ("golang:1.22".to_string(), "step.image")
        );
        // 2. pipeline.default_image wins over env defaults
        assert_eq!(
            super::resolve_shell_raw_image(
                Some("   "),
                Some("node:22-alpine"),
                Some("python:3.12"),
                Some("busybox:1.36"),
                "ubuntu:24.04",
            ),
            ("node:22-alpine".to_string(), "pipeline.default_image")
        );
        // 3. env.default_runtime_image wins over env.default_build_image
        assert_eq!(
            super::resolve_shell_raw_image(
                None,
                None,
                Some("python:3.12"),
                Some("busybox:1.36"),
                "ubuntu:24.04",
            ),
            ("python:3.12".to_string(), "env.default_runtime_image")
        );
        // 4. env.default_build_image wins over executor default
        assert_eq!(
            super::resolve_shell_raw_image(
                None,
                None,
                None,
                Some("busybox:1.36"),
                "ubuntu:24.04",
            ),
            ("busybox:1.36".to_string(), "env.default_build_image")
        );
        // 5. executor.default_shell_image wins over hardcoded fallback
        assert_eq!(
            super::resolve_shell_raw_image(None, None, None, None, "ubuntu:24.04"),
            ("ubuntu:24.04".to_string(), "executor.default_shell_image")
        );
        // 6. blank executor default falls back to alpine:3.19
        assert_eq!(
            super::resolve_shell_raw_image(None, None, None, None, "  "),
            ("alpine:3.19".to_string(), "executor.default_shell_image")
        );

        // Integration check with alias + mirror rewrite
        let (raw, src) = super::resolve_shell_raw_image(
            None,
            Some("node-lts"),
            Some("ignored-env-default:1.0"),
            None,
            "alpine:3.19",
        );
        assert_eq!(src, "pipeline.default_image");
        let mut profile = crate::clients::docker::ImageProfilePlan::default();
        profile
            .image_aliases
            .insert("node-lts".to_string(), "docker.io/library/node:22-alpine".to_string());
        profile
            .registry_mirrors
            .insert("docker.io".to_string(), "harbor.corp/cache".to_string());
        let resolved = crate::clients::docker::resolve_image(&raw, None, None, &profile, &[])
            .expect("alias + mirror rewrite");
        assert_eq!(
            resolved.effective_image,
            "harbor.corp/cache/library/node:22-alpine"
        );
    }

    #[test]
    fn test_git_username_and_sanitize_helpers() {
        assert_eq!(
            super::git_username("git_token", &serde_json::json!({ "provider": "github" })),
            Some("x-access-token".to_string())
        );
        assert_eq!(
            super::git_username("git_token", &serde_json::json!({ "provider": "gitlab" })),
            Some("oauth2".to_string())
        );
        assert_eq!(
            super::git_username("git_token", &serde_json::json!({ "provider": "generic" })),
            None
        );
        assert_eq!(
            super::git_username("git_token", &serde_json::json!({ "provider": "generic", "username": "ci" })),
            Some("ci".to_string())
        );
        assert_eq!(super::sanitize_env_key("oss-ak.id"), "OSS_AK_ID");
        assert_eq!(super::sanitize_cred_filename("../../evil.pem"), "evil.pem");
    }
}
