//! Pipeline 执行器
//!
//! 按顺序执行 Pipeline 中的步骤，更新数据库状态，发布事件。

use crate::clients::kubernetes::KubeClient;
use crate::dsl;
use crate::dsl::expr::{substitute_env, WhenResult};
use crate::event::{EventBus, PipelineEvent};
use crate::log_capture::LogCapture;
use crate::steps;
use sqlx::PgPool;
use std::collections::HashMap;
use sunmao_shared::config::ExecutorConfig;
use sunmao_shared::models::BuildStatus;
use sunmao_shared::pipeline::{PipelineDef, StepDef};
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
        env: HashMap<String, String>,
        cancel_rx: Option<watch::Receiver<bool>>,
    ) -> anyhow::Result<RunOutcome> {
        info!(build_id = %build_id, pipeline = %pipeline_def.name, start_index, "Starting pipeline execution");

        // 发布构建开始事件（状态已由 worker 通过乐观锁更新为 running）
        self.event_bus.publish(PipelineEvent::BuildStarted { build_id });

        let mut success = true;

        // 先把 for_each 展开为普通步骤列表（runner 不感知循环）
        let expanded_steps = dsl::expand::expand_for_each(pipeline_def.steps.clone(), &env)
            .map_err(|e| anyhow::anyhow!("for_each expansion failed: {}", e))?;

        // 按 parallel_group 分组执行步骤
        let mut i = start_index;
        let mut env = env;
        while i < expanded_steps.len() {
            // 检查取消信号
            if let Some(rx) = &cancel_rx {
                if *rx.borrow() {
                    info!(build_id = %build_id, "Build cancelled before step {}", expanded_steps[i].name());
                    self.update_build_status(build_id, BuildStatus::Cancelled).await?;
                    self.event_bus.publish(PipelineEvent::BuildFinished { build_id, success: false });
                    return Ok(RunOutcome::Completed(false));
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
                match self.check_when(build_id, step, idx as i16, &env).await {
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
                if let StepDef::ManualApproval { name, prompt, .. } = step {
                    if self.approval_done(build_id, name).await {
                        // 已审批通过（恢复路径），跳过 continue
                        continue;
                    }
                    self.suspend_for_approval(build_id, name, idx as i16, &env, prompt.clone()).await?;
                    info!(build_id = %build_id, step = %name, "Suspended for manual approval");
                    return Ok(RunOutcome::Suspended { next_step: idx });
                }

                let step_result = self.execute_single_step(build_id, step, idx as i16, &env, branch, cancel_rx.as_ref(), pipeline_def.environment.as_deref()).await;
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
                    match self.check_when(build_id, step, *idx as i16, &env).await {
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
                    let cancel_clone = cancel_rx.clone();
                    let pipeline_environment = pipeline_def.environment.clone();

                    set.spawn(async move {
                        let runner = PipelineRunner { db, event_bus, kube, executor_config };
                        let mut log_capture = LogCapture::new(build_id, step_name.clone(), runner.event_bus.clone());
                        let result = runner.execute_step(build_id, &step_clone, &env_clone, &mut log_capture, &branch_str, cancel_clone.as_ref(), pipeline_environment.as_deref()).await;
                        log_capture.flush();
                        // 持久化日志
                        let _ = sqlx::query("UPDATE build_steps SET log_output = $1 WHERE build_id = $2 AND step_name = $3")
                            .bind(log_capture.full_log()).bind(build_id).bind(&step_name)
                            .execute(&runner.db).await;
                        (step_name, step_order, result)
                    });
                }

                // 收集结果
                let mut group_success = true;
                while let Some(join_result) = set.join_next().await {
                    match join_result {
                        Ok((step_name, _step_order, Ok(commit_info))) => {
                            if let Some(info) = commit_info {
                                env.insert("COMMIT_SHA".to_string(), info.sha.clone());
                                env.insert("COMMIT_SHA_SHORT".to_string(), info.sha.chars().take(8).collect());
                                let _ = sqlx::query("UPDATE builds SET commit_sha = $1, commit_msg = $2 WHERE id = $3")
                                    .bind(&info.sha).bind(&info.message).bind(build_id)
                                    .execute(&self.db).await;
                            }
                            self.update_step_status(build_id, &step_name, "success").await?;
                            self.event_bus.publish(PipelineEvent::StepFinished { build_id, step_name, success: true });
                        }
                        Ok((step_name, _step_order, Err(e))) => {
                            error!(build_id = %build_id, step = %step_name, error = %e, "Parallel step failed");
                            let metadata = serde_json::json!({ "error": e.to_string() });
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

        // 更新构建最终状态
        let final_status = if success { BuildStatus::Success } else { BuildStatus::Failed };
        self.update_build_status(build_id, final_status).await?;
        self.event_bus.publish(PipelineEvent::BuildFinished { build_id, success });

        // 发送构建通知（如果配置了 notification_url）
        self.send_build_notification(build_id, &pipeline_def.name, final_status, &env).await;

        info!(build_id = %build_id, status = %final_status, "Pipeline execution finished");
        Ok(RunOutcome::Completed(success))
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
    ) -> anyhow::Result<()> {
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
            "UPDATE build_steps SET status = 'waiting', started_at = COALESCE(started_at, now()) WHERE build_id = $1 AND step_name = $2"
        )
        .bind(build_id)
        .bind(step_name)
        .execute(&self.db)
        .await?;
        self.event_bus.publish(PipelineEvent::StepWaiting {
            build_id,
            step_name: step_name.to_string(),
            step_order,
            prompt,
        });
        Ok(())
    }

    /// 执行单个步骤（包含状态更新、日志、错误处理）
    async fn execute_single_step(
        &self,
        build_id: Uuid,
        step: &StepDef,
        step_order: i16,
        env: &HashMap<String, String>,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        pipeline_environment: Option<&str>,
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

        let mut log_capture = LogCapture::new(build_id, step_name.clone(), self.event_bus.clone());
        if let Some(loop_idx) = env.get("loop_index") {
            log_capture.append(&format!("── 迭代 #{} (loop_index={}) ──\n", loop_idx, loop_idx));
        }
        let result = self.execute_step(build_id, step, env, &mut log_capture, branch, cancel_rx, pipeline_environment).await;
        log_capture.flush();
        self.persist_step_log(build_id, &step_name, log_capture.full_log()).await;

        match result {
            Ok(commit_info) => {
                info!(build_id = %build_id, step = %step_name, "Step completed successfully");
                self.update_step_status(build_id, &step_name, "success").await?;
                self.event_bus.publish(PipelineEvent::StepFinished {
                    build_id,
                    step_name,
                    success: true,
                });
                Ok(commit_info)
            }
            Err(e) => {
                error!(build_id = %build_id, step = %step_name, error = %e, "Step failed");
                let metadata = serde_json::json!({ "error": e.to_string() });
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

    /// 执行单个步骤（底层）
    async fn execute_step(
        &self,
        build_id: Uuid,
        step: &StepDef,
        env: &HashMap<String, String>,
        log: &mut LogCapture,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        pipeline_environment: Option<&str>,
    ) -> anyhow::Result<Option<steps::kaniko_build::CommitInfo>> {
        match step {
            StepDef::GitClone { name: _, url, branch: step_branch, credential, .. } => {
                let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);
                // url 也走变量替换，支持 ${REPO_URL} 等
                let mut url = substitute_env(url, env);
                // YAML 中未指定 branch 时 fallback 到构建记录的分支
                let effective_branch = step_branch.clone().unwrap_or_else(|| branch.to_string());
                let effective_branch = substitute_env(&effective_branch, env);
                // 加载并解密私有仓库凭证（如声明）
                let cred = match credential {
                    Some(c) if !c.trim().is_empty() => {
                        Some(self.load_git_credential(&substitute_env(c, env)).await?)
                    }
                    _ => self.load_project_git_credential(build_id).await?,
                };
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
            StepDef::KanikoBuild { name: _, dockerfile, context, destination, credential, resources, timeout_secs, workspace, .. } => {
                let dockerfile = substitute_env(dockerfile, env);
                let context = substitute_env(context, env);
                let destination = substitute_env(destination, env);
                let credential = substitute_env(credential, env);
                let registered = self.load_execution_environments().await?;
                let requested = pipeline_environment.map(str::trim).filter(|value| !value.is_empty());
                let capabilities = crate::clients::docker::DeploymentCapabilities {
                    kubernetes: self.kube.is_some(),
                    local_docker: crate::clients::docker::local_docker_available().await,
                };
                let choice = crate::clients::docker::select_runtime(requested, &registered, capabilities)
                    .map_err(|err| anyhow::anyhow!(err))?;
                if matches!(
                    choice,
                    crate::clients::docker::RuntimeChoice::LocalDocker
                        | crate::clients::docker::RuntimeChoice::RemoteDocker { .. }
                ) {
                    log.append(&format!("[docker] build {destination}\n"));
                    let auth_ctx = self.load_docker_auth_context(&choice).await?;
                    let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);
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
                        &destination,
                    )
                    .map_err(|err| anyhow::anyhow!(err))?;
                    let built = crate::clients::docker::run_planned(&build, auth_ctx.as_ref(), log).await?;
                    finish_shell_output(built, "docker build", log)?;
                    if let Some(registry) = crate::clients::docker::registry_of_image(&destination) {
                        if let Some((username, password)) = self.load_registry_login(&credential).await? {
                            let login = crate::clients::docker::plan_docker_login(&choice, registry, &username)
                                .map_err(|err| anyhow::anyhow!(err))?;
                            let logged = crate::clients::docker::run_with_secret_stdin(&login, auth_ctx.as_ref(), &password, log).await?;
                            finish_shell_output(logged, "docker login", log)?;
                        }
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
                        "[kaniko] execution environment: external kubernetes {}\n",
                        env_name.as_deref().unwrap_or(cid)
                    ));
                    ext_kube = self.load_kube_client_by_credential_id(cid).await?;
                    &ext_kube
                } else {
                    self.kube.as_ref().ok_or_else(|| {
                        anyhow::anyhow!("Kubernetes client not available for Kaniko build")
                    })?
                };

                // Look up credential and create K8s secret
                let swr_secret = match self.lookup_and_create_swr_secret(kube, &credential).await {
                    Ok(secret_name) => Some(secret_name),
                    Err(e) => {
                        let fallback = self.executor_config.image_pull_secret.trim();
                        if !fallback.is_empty() {
                            log.append(&format!("[kaniko] using fallback registry secret: {}\n", fallback));
                            Some(fallback.to_string())
                        } else {
                            tracing::warn!("Failed to create SWR secret: {}, proceeding without auth", e);
                            None
                        }
                    }
                };

                // Extract git repo from context if it's a git URL
                let git_repo = if context.starts_with("git://")
                    || (context.starts_with("https://") && context.ends_with(".git"))
                    || (context.starts_with("http://") && context.ends_with(".git"))
                {
                    Some(context.clone())
                } else {
                    None
                };

                let workspace_host_path = if *workspace && git_repo.is_none() {
                    if ext_cred_id.is_some() {
                        return Err(anyhow::anyhow!(
                            "External Kubernetes environment '{}' cannot mount local workspace hostPath; disable workspace:true or use a git URL context",
                            env_name.as_deref().unwrap_or("kubernetes")
                        ));
                    }
                    Some(format!("{}/{}", self.executor_config.work_dir, build_id))
                } else {
                    None
                };
                let node_name = if workspace_host_path.is_some() {
                    pod_node_name()
                } else {
                    None
                };

                let params = steps::kaniko_build::KanikoBuildParams {
                    build_id,
                    dockerfile: dockerfile.clone(),
                    context: context.clone(),
                    destination: destination.clone(),
                    kaniko_image: self.executor_config.kaniko_image.clone(),
                    namespace: ext_namespace.unwrap_or_else(|| self.executor_config.build_namespace.clone()),
                    cpu: resources.as_ref().map(|r| r.cpu.clone()).unwrap_or_else(|| "2".to_string()),
                    memory: resources.as_ref().map(|r| r.memory.clone()).unwrap_or_else(|| "4Gi".to_string()),
                    requests_cpu: resources.as_ref().and_then(|r| r.requests_cpu.clone()),
                    requests_memory: resources.as_ref().and_then(|r| r.requests_memory.clone()),
                    timeout_secs: timeout_secs.unwrap_or(600),
                    branch: branch.to_string(),
                    swr_secret_name: swr_secret,
                    git_repo,
                    git_image: Some(self.executor_config.git_image.clone()),
                    workspace_host_path,
                    node_name,
                };

                let kaniko_result = steps::kaniko_build::execute(kube, &params, log).await;
                let named_cluster = requested.is_some() || ext_cred_id.is_some();
                if kaniko_result.is_ok() || !capabilities.local_docker || named_cluster {
                    return kaniko_result;
                }
                log.append("[docker] kubernetes build failed, falling back to local docker\n");
                    let fallback = crate::clients::docker::RuntimeChoice::LocalDocker;
                    let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);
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
                        &destination,
                    )
                    .map_err(|err| anyhow::anyhow!(err))?;
                    let built = crate::clients::docker::run_planned(&build, None, log).await?;
                    finish_shell_output(built, "docker build", log)?;
                    if let Some(registry) = crate::clients::docker::registry_of_image(&destination) {
                        if let Some((username, password)) = self.load_registry_login(&credential).await? {
                            let login = crate::clients::docker::plan_docker_login(&fallback, registry, &username)
                                .map_err(|err| anyhow::anyhow!(err))?;
                            let logged = crate::clients::docker::run_with_secret_stdin(&login, None, &password, log).await?;
                            finish_shell_output(logged, "docker login", log)?;
                        }
                    }
                    let pushed = crate::clients::docker::run_planned(&push, None, log).await?;
                    return finish_shell_output(pushed, "docker push", log);
            }
            StepDef::RenderTemplate { name: _, template, output, vars, .. } => {
                let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);
                let template = substitute_env(template, env);
                let output = substitute_env(output, env);
                steps::render_template::execute(
                    &work_dir,
                    &template,
                    &output,
                    vars.as_ref(),
                    env,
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
                self.run_control_steps(build_id, chosen, env, branch, cancel_rx, pipeline_environment).await?;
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
                    self.run_control_steps(build_id, steps, &loop_env, branch, cancel_rx, pipeline_environment).await?;
                    index += 1;
                }
                Ok(None)
            }
            StepDef::ContainerDeploy { name, image, container_name, .. } => {
                let image = substitute_env(image, env);
                let container_name = container_name
                    .clone()
                    .map(|value| substitute_env(&value, env))
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| format!("sunmao-{name}"));
                let registered = self.load_execution_environments().await?;
                let requested = pipeline_environment.map(str::trim).filter(|value| !value.is_empty());
                let capabilities = crate::clients::docker::DeploymentCapabilities {
                    kubernetes: false,
                    local_docker: true,
                };
                let choice = crate::clients::docker::select_runtime(requested, &registered, capabilities)
                    .map_err(|err| anyhow::anyhow!(err))?;
                let plan = crate::clients::docker::plan_container_run(&choice, &image, &container_name)
                    .map_err(|err| anyhow::anyhow!(err))?;
                let auth_ctx = self.load_docker_auth_context(&choice).await?;
                log.append(&format!("[container_deploy] starting {container_name} from {image}\n"));
                let output = crate::clients::docker::run_planned(&plan, auth_ctx.as_ref(), log).await?;
                return finish_shell_output(output, "container", log);
            }
            StepDef::Deploy { name: _, namespace, deployment, image_overrides, .. } => {
                let kube = self.kube.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Kubernetes client not available for deploy")
                })?;

                let namespace = substitute_env(namespace, env);
                let deployment = substitute_env(deployment, env);
                let image_overrides: Vec<_> = image_overrides.iter().map(|io| {
                    sunmao_shared::pipeline::ImageOverride {
                        container: io.container.clone(),
                        image: substitute_env(&io.image, env),
                    }
                }).collect();

                steps::deploy::execute(kube, &namespace, &deployment, &image_overrides, self.executor_config.deploy_timeout_secs, log).await?;
                Ok(None)
            }
            StepDef::HealthCheck {
                name: _,
                namespace,
                deployment,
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

                // 仅在需要检查 Deployment 时解析 kube 客户端（优先 kubeconfig_credential，支持跨命名空间/跨集群）
                let custom_kube = if deployment.is_some() {
                    match kubeconfig_credential
                        .as_deref()
                        .map(|s| substitute_env(s, env))
                        .filter(|s| !s.trim().is_empty())
                    {
                        Some(cred_name) => {
                            let kc_yaml = self.load_kubeconfig_credential(&cred_name).await?;
                            log.append(&format!(
                                "[health_check] Using kubeconfig credential '{}'\n",
                                cred_name
                            ));
                            Some(KubeClient::from_kubeconfig_yaml(&kc_yaml).await?)
                        }
                        None => None,
                    }
                } else {
                    None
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
            StepDef::Notification { name: _, url, payload, .. } => {
                let url = substitute_env(url, env);
                let payload = payload.as_ref().map(|p| substitute_env(p, env));
                steps::notification::execute(&url, payload.as_deref(), log).await?;
                Ok(None)
            }
            StepDef::HttpRequest { name: _, url, method, headers, body, expect_status, .. } => {
                let url = substitute_env(url, env);
                let body = body.as_ref().map(|b| substitute_env(b, env));
                let headers_sub: Option<HashMap<String, String>> = headers.as_ref().map(|h| {
                    h.iter().map(|(k, v)| (k.clone(), substitute_env(v, env))).collect()
                });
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
            StepDef::Shell { name: _, script, image, kubeconfig_credential, resources, timeout_secs, workspace, .. } => {
                let script = substitute_env(script, env);
                let image = image.clone().unwrap_or_else(|| "alpine:3.19".to_string());
                let kubeconfig = match kubeconfig_credential
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty())
                {
                    Some(cred_name) => Some(self.load_kubeconfig_credential(&cred_name).await?),
                    None => None,
                };
                let workspace_host_path = if *workspace {
                    Some(format!("{}/{}", self.executor_config.work_dir, build_id))
                } else {
                    None
                };
                let registered = self.load_execution_environments().await?;
                let requested = pipeline_environment.map(str::trim).filter(|name| !name.is_empty());
                let capabilities = crate::clients::docker::DeploymentCapabilities {
                    kubernetes: self.kube.is_some(),
                    local_docker: crate::clients::docker::local_docker_available().await,
                };
                let choice = crate::clients::docker::select_runtime(requested, &registered, capabilities)
                    .map_err(|err| anyhow::anyhow!(err))?;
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
                        let plan = crate::clients::docker::plan_shell_run(
                            &choice,
                            &image,
                            &script,
                            workspace_host_path.as_deref(),
                        )
                        .map_err(|err| anyhow::anyhow!(err))?;
                        return finish_shell_output(
                            crate::clients::docker::run_planned(&plan, None, log).await?,
                            "local docker",
                            log,
                        );
                    }
                    crate::clients::docker::RuntimeChoice::RemoteDocker { name, .. } => {
                        log.append(&format!("[shell] execution environment: remote docker {name}\n"));
                        let auth_ctx = self.load_docker_auth_context(&choice).await?;
                        let plan = crate::clients::docker::plan_shell_run(
                            &choice,
                            &image,
                            &script,
                            workspace_host_path.as_deref(),
                        )
                        .map_err(|err| anyhow::anyhow!(err))?;
                        return finish_shell_output(
                            crate::clients::docker::run_planned(&plan, auth_ctx.as_ref(), log).await?,
                            name,
                            log,
                        );
                    }
                    crate::clients::docker::RuntimeChoice::Host => {
                        let shell = host_shell_program();
                        log.append(&format!(
                            "[shell] execution environment: host ({})\n",
                            shell.display()
                        ));
                        let mut cmd = tokio::process::Command::new(&shell);
                        cmd.args(["-c", &script]);
                        if let Some(dir) = workspace_host_path.as_deref() {
                            cmd.current_dir(dir);
                        }
                        let output = cmd.output().await.map_err(|err| {
                            anyhow::anyhow!("Failed to execute host shell: {err}")
                        })?;
                        return finish_shell_output(output, "host", log);
                    }
                };
                if ext_cred_id.is_some() && workspace_host_path.is_some() {
                    return Err(anyhow::anyhow!(
                        "External Kubernetes environment '{}' cannot mount local workspace hostPath; disable workspace:true",
                        env_name.as_deref().unwrap_or("kubernetes")
                    ));
                }
                let ext_kube;
                let kube = if let Some(ref cid) = ext_cred_id {
                    ext_kube = self.load_kube_client_by_credential_id(cid).await?;
                    &ext_kube
                } else {
                    self.kube.as_ref().ok_or_else(|| {
                        anyhow::anyhow!("Kubernetes was selected, but the client is not available")
                    })?
                };
                let params = steps::shell::ShellParams {
                    build_id,
                    script: script.clone(),
                    image: image.clone(),
                    namespace: ext_namespace.unwrap_or_else(|| self.executor_config.build_namespace.clone()),
                    cpu: resources.as_ref().map(|r| r.cpu.clone()).unwrap_or_else(|| "1".to_string()),
                    memory: resources.as_ref().map(|r| r.memory.clone()).unwrap_or_else(|| "2Gi".to_string()),
                    requests_cpu: resources.as_ref().and_then(|r| r.requests_cpu.clone()),
                    requests_memory: resources.as_ref().and_then(|r| r.requests_memory.clone()),
                    timeout_secs: timeout_secs.unwrap_or(600),
                    workspace_host_path: workspace_host_path.clone(),
                    kubeconfig,
                    image_pull_secret: {
                        let name = self.executor_config.image_pull_secret.trim();
                        if name.is_empty() { None } else { Some(name.to_string()) }
                    },
                    node_name: if workspace_host_path.is_some() { pod_node_name() } else { None },
                };
                let kube_result = steps::shell::execute(kube, &params, log).await;
                let named_cluster = requested.is_some() || ext_cred_id.is_some();
                if kube_result.is_err() && capabilities.local_docker && !named_cluster {
                    log.append("[shell] kubernetes failed, falling back to local docker\n");
                    let fallback = crate::clients::docker::RuntimeChoice::LocalDocker;
                    let plan = crate::clients::docker::plan_shell_run(
                        &fallback,
                        &image,
                        &script,
                        workspace_host_path.as_deref(),
                    )
                    .map_err(|err| anyhow::anyhow!(err))?;
                    let output = crate::clients::docker::run_planned(&plan, None, log).await?;
                    return finish_shell_output(output, "local docker", log);
                }
                kube_result?;
                Ok(None)
            }
            StepDef::SshDeploy { name: _, credential, user, hosts, strategy, artifact, hooks, health_check, on_failure, rollback, .. } => {
                let credential = substitute_env(credential, env);
                let private_key = self.load_ssh_private_key(&credential).await?;
                let user = substitute_env(user, env);
                let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);
                let params = steps::ssh_deploy::SshDeployParams {
                    private_key,
                    user,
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
                chart,
                chart_template,
                repo_url,
                version,
                helm_version,
                helm_image,
                values_files,
                values_inline,
                set,
                set_secrets,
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
                let repo_url = repo_url.as_deref().map(|s| substitute_env(s, env));
                let version = version.as_deref().map(|s| substitute_env(s, env));
                let helm_version = helm_version.as_deref().map(|s| substitute_env(s, env));
                let helm_image_override = helm_image.as_deref().map(|s| substitute_env(s, env));
                let resolved_helm_image = self.executor_config.resolve_helm_image(
                    helm_image_override.as_deref(),
                    helm_version.as_deref(),
                );
                let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);

                // 解析 Chart 来源：平台托管模板（chart_template 或 chart="platform://<name>"）或代码仓/Repo/OCI
                let raw_chart = chart.as_deref().map(|s| substitute_env(s, env));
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
                let effective_chart = if let Some(tpl_name) = platform_chart_name {
                    let files = self.load_helm_chart_files(&tpl_name).await?;
                    let rel_dir = materialize_helm_chart(&work_dir, &tpl_name, &files)?;
                    log.append(&format!(
                        "[helm_deploy] Materialized platform chart '{}' ({} files) to workspace/{}\n",
                        tpl_name,
                        files.len(),
                        rel_dir
                    ));
                    needs_workspace = true;
                    Some(rel_dir)
                } else {
                    if is_local_chart_path(raw_chart.as_deref(), repo_url.as_deref()) {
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

                let mut sub_set_secrets = std::collections::BTreeMap::new();
                for (k, v) in set_secrets {
                    let key = substitute_env(k, env);
                    let raw_val = substitute_env(v, env);
                    let resolved_val = self.resolve_secret_value(&raw_val).await?;
                    sub_set_secrets.insert(key, resolved_val);
                }

                let kubeconfig = match kubeconfig_credential
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty())
                {
                    Some(cred_name) => Some(self.load_kubeconfig_credential(&cred_name).await?),
                    None => None,
                };

                let registry_auth = match registry_credential
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty())
                {
                    Some(cred_name) => self.load_registry_login_with_host(&cred_name).await?,
                    None => None,
                };

                let service_account = service_account
                    .as_deref()
                    .map(|s| substitute_env(s, env))
                    .filter(|s| !s.trim().is_empty());

                let sub_extra_args: Vec<String> = extra_args
                    .iter()
                    .map(|a| substitute_env(a, env))
                    .collect();

                let workspace_host_path = if needs_workspace {
                    Some(work_dir.clone())
                } else {
                    None
                };

                let params = steps::helm_deploy::HelmDeployParams {
                    build_id,
                    action: *action,
                    release,
                    namespace,
                    chart: effective_chart,
                    repo_url,
                    version,
                    helm_image: resolved_helm_image,
                    values_files: sub_values_files,
                    values_inline: sub_values_inline,
                    set: sub_set,
                    set_secrets: sub_set_secrets,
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
                    build_namespace: self.executor_config.build_namespace.clone(),
                    workspace_host_path: workspace_host_path.clone(),
                    image_pull_secret: {
                        let name = self.executor_config.image_pull_secret.trim();
                        if name.is_empty() {
                            None
                        } else {
                            Some(name.to_string())
                        }
                    },
                    node_name: if workspace_host_path.is_some() {
                        pod_node_name()
                    } else {
                        None
                    },
                };

                let registered = self.load_execution_environments().await?;
                let requested = pipeline_environment
                    .map(str::trim)
                    .filter(|name| !name.is_empty());
                let capabilities = crate::clients::docker::DeploymentCapabilities {
                    kubernetes: self.kube.is_some(),
                    local_docker: crate::clients::docker::local_docker_available().await,
                };
                let choice =
                    crate::clients::docker::select_runtime(requested, &registered, capabilities)
                        .map_err(|err| anyhow::anyhow!(err))?;

                match &choice {
                    crate::clients::docker::RuntimeChoice::Kubernetes {
                        name,
                        credential_id,
                        ..
                    } => {
                        if credential_id.is_some() && params.workspace_host_path.is_some() {
                            return Err(anyhow::anyhow!(
                                "External Kubernetes environment '{}' cannot mount local workspace hostPath for helm_deploy",
                                name.as_deref().unwrap_or("kubernetes")
                            ));
                        }
                        let ext_kube;
                        let kube = if let Some(ref cid) = credential_id {
                            log.append(&format!(
                                "[helm_deploy] execution environment: external kubernetes {}\n",
                                name.as_deref().unwrap_or(cid)
                            ));
                            ext_kube = self.load_kube_client_by_credential_id(cid).await?;
                            &ext_kube
                        } else {
                            log.append("[helm_deploy] execution environment: temporary kubernetes pod\n");
                            self.kube.as_ref().ok_or_else(|| {
                                anyhow::anyhow!("Kubernetes client not available for helm_deploy")
                            })?
                        };
                        steps::helm_deploy::execute_in_kubernetes(kube, &params, log).await?;
                    }
                    crate::clients::docker::RuntimeChoice::LocalDocker
                    | crate::clients::docker::RuntimeChoice::RemoteDocker { .. } => {
                        let auth_ctx = self.load_docker_auth_context(&choice).await?;
                        log.append("[helm_deploy] execution environment: temporary docker container\n");
                        steps::helm_deploy::execute_in_docker(&choice, auth_ctx.as_ref(), &params, log).await?;
                    }
                    crate::clients::docker::RuntimeChoice::Host => {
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
        let commit_sha = env.get("COMMIT_SHA").cloned().unwrap_or_default();

        let payload = serde_json::json!({
            "event": "build_finished",
            "build_id": build_id.to_string(),
            "build_number": build_number,
            "pipeline": pipeline_name,
            "status": status.as_str(),
            "commit_sha": commit_sha,
        });

        let client = reqwest::Client::new();
        match client.post(&notification_url).json(&payload).send().await {
            Ok(resp) => {
                tracing::info!(build_id = %build_id, url = %notification_url, status_code = %resp.status(), "Build notification sent");
            }
            Err(e) => {
                tracing::warn!(build_id = %build_id, url = %notification_url, "Failed to send build notification: {}", e);
            }
        }
    }

    /// 从 DB 查找凭证并在 K8s 中创建 docker-registry Secret
    async fn lookup_and_create_swr_secret(
        &self,
        kube: &KubeClient,
        cred_name: &str,
    ) -> anyhow::Result<String> {
        let row: (serde_json::Value,) = sqlx::query_as(
            "SELECT data FROM credentials WHERE name = $1"
        )
        .bind(cred_name)
        .fetch_one(&self.db)
        .await
        .map_err(|e| anyhow::anyhow!("Credential '{}' not found: {}", cred_name, e))?;

        let mut data = row.0;

        // 解密敏感字段（如果配置了加密密钥）
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|e| anyhow::anyhow!("Failed to decrypt credential '{}': {}", cred_name, e))?;
        }

        let registry = data["registry"].as_str().unwrap_or("swr.cn-east-2.myhuaweicloud.com");
        let username = data["username"].as_str().ok_or_else(|| anyhow::anyhow!("Missing username in credential"))?;
        let password = data["password"].as_str().ok_or_else(|| anyhow::anyhow!("Missing password in credential"))?;

        let docker_config = steps::kaniko_build::generate_swr_docker_config(registry, username, password);
        let secret_name = format!("swr-{}", cred_name.replace('_', "-"));

        kube.create_docker_registry_secret(
            &self.executor_config.build_namespace,
            &secret_name,
            &docker_config,
        ).await?;

        info!(cred_name, secret_name, "SWR secret created/updated in K8s");
        Ok(secret_name)
    }

    async fn load_registry_login(&self, cred_name: &str) -> anyhow::Result<Option<(String, String)>> {
        if cred_name.trim().is_empty() {
            return Ok(None);
        }
        let row: Option<(serde_json::Value,)> = sqlx::query_as(
            "SELECT data FROM credentials WHERE name = $1",
        )
        .bind(cred_name)
        .fetch_optional(&self.db)
        .await
        .map_err(|err| anyhow::anyhow!("registry credential '{cred_name}' lookup failed: {err}"))?;
        let Some((mut data,)) = row else {
            return Ok(None);
        };
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|err| anyhow::anyhow!("failed to decrypt registry credential: {err}"))?;
        }
        let username = data["username"].as_str().unwrap_or("").to_string();
        let password = data["password"]
            .as_str()
            .or_else(|| data["token"].as_str())
            .unwrap_or("")
            .to_string();
        if username.is_empty() || password.is_empty() {
            return Ok(None);
        }
        Ok(Some((username, password)))
    }

    async fn run_control_steps(
        &self,
        build_id: Uuid,
        steps: &[StepDef],
        env: &HashMap<String, String>,
        branch: &str,
        cancel_rx: Option<&watch::Receiver<bool>>,
        pipeline_environment: Option<&str>,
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
                step,
                idx as i16,
                env,
                branch,
                cancel_rx,
                pipeline_environment,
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
        let rows: Vec<(String, String, Option<String>, String, Option<String>, Option<String>, bool, bool)> =
            sqlx::query_as(
                "SELECT name, kind, docker_host, auth_mode, credential_id::text, k8s_namespace, enabled, is_default \
                 FROM execution_environments",
            )
            .fetch_all(&self.db)
            .await
            .map_err(|err| anyhow::anyhow!("failed to load execution environments: {err}"))?;

        rows.into_iter()
            .map(
                |(name, kind, docker_host, auth_mode, credential_id, k8s_namespace, enabled, is_default)| {
                    let kind = crate::clients::docker::parse_kind(&kind)
                        .map_err(|err| anyhow::anyhow!(err))?;
                    let auth_mode = crate::clients::docker::parse_auth_mode(&auth_mode)
                        .map_err(|err| anyhow::anyhow!(err))?;
                    Ok(crate::clients::docker::ExecutionEnvironment {
                        name,
                        kind,
                        docker_host,
                        auth_mode,
                        credential_id,
                        k8s_namespace,
                        enabled,
                        is_default,
                    })
                },
            )
            .collect()
    }

    /// 根据 RuntimeChoice 加载远程 Docker 的临时认证上下文（mTLS 或 SSH）
    async fn load_docker_auth_context(
        &self,
        choice: &crate::clients::docker::RuntimeChoice,
    ) -> anyhow::Result<Option<crate::clients::docker::DockerAuthContext>> {
        let crate::clients::docker::RuntimeChoice::RemoteDocker {
            auth_mode,
            credential_id,
            ..
        } = choice
        else {
            return Ok(None);
        };
        if matches!(auth_mode, crate::clients::docker::DockerAuthMode::None) {
            return Ok(None);
        }
        let cid_str = credential_id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("remote docker auth requires credential_id"))?;
        let cid = Uuid::parse_str(cid_str)
            .map_err(|e| anyhow::anyhow!("invalid credential_id '{cid_str}': {e}"))?;
        let row: (serde_json::Value,) =
            sqlx::query_as("SELECT data FROM credentials WHERE id = $1")
                .bind(cid)
                .fetch_one(&self.db)
                .await
                .map_err(|e| anyhow::anyhow!("Docker credential '{cid}' not found: {e}"))?;
        let mut data = row.0;
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|e| anyhow::anyhow!("Failed to decrypt Docker credential '{cid}': {e}"))?;
        }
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
            crate::clients::docker::DockerAuthMode::Ssh => {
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
            crate::clients::docker::DockerAuthMode::None => return Ok(None),
        };
        Ok(Some(crate::clients::docker::DockerAuthContext::from_material(
            material,
        )?))
    }

    /// 按 credential_id 加载 kubeconfig 并创建外部 KubeClient
    async fn load_kube_client_by_credential_id(&self, cid_str: &str) -> anyhow::Result<KubeClient> {
        let cid = Uuid::parse_str(cid_str)
            .map_err(|e| anyhow::anyhow!("invalid kubeconfig credential_id '{cid_str}': {e}"))?;
        let row: (serde_json::Value,) =
            sqlx::query_as("SELECT data FROM credentials WHERE id = $1")
                .bind(cid)
                .fetch_one(&self.db)
                .await
                .map_err(|e| anyhow::anyhow!("Kubeconfig credential '{cid}' not found: {e}"))?;
        let mut data = row.0;
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key).map_err(|e| {
                anyhow::anyhow!("Failed to decrypt kubeconfig credential '{cid}': {e}")
            })?;
        }
        let content = data["content"]
            .as_str()
            .or_else(|| data["kubeconfig"].as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing content in kubeconfig credential '{cid}'"))?;
        KubeClient::from_kubeconfig_yaml(content).await
    }

    /// 从 DB 查找 ssh_key 凭证并解密取出私钥
    async fn load_ssh_private_key(&self, cred_name: &str) -> anyhow::Result<String> {
        let row: (serde_json::Value,) = sqlx::query_as(
            "SELECT data FROM credentials WHERE name = $1"
        )
        .bind(cred_name)
        .fetch_one(&self.db)
        .await
        .map_err(|e| anyhow::anyhow!("SSH credential '{}' not found: {}", cred_name, e))?;

        let mut data = row.0;
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|e| anyhow::anyhow!("Failed to decrypt SSH credential '{}': {}", cred_name, e))?;
        }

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

    async fn load_project_git_credential(
        &self,
        build_id: Uuid,
    ) -> anyhow::Result<Option<steps::git_clone::GitCredential>> {
        let row: Option<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT c.cred_type, c.data FROM builds b \
             JOIN pipelines pl ON pl.id = b.pipeline_id \
             JOIN projects p ON p.id = pl.project_id \
             JOIN credentials c ON c.id = p.credential_id \
             WHERE b.id = $1",
        )
        .bind(build_id)
        .fetch_optional(&self.db)
        .await
        .map_err(|err| anyhow::anyhow!("failed to load project git credential: {err}"))?;

        let Some((cred_type, mut data)) = row else {
            return Ok(None);
        };
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|err| anyhow::anyhow!("failed to decrypt project git credential: {err}"))?;
        }
        let username = git_username(&cred_type, data["username"].as_str());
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
        }))
    }

    /// 从 DB 查找 git 凭证并解密，构造 GitCredential
    ///
    /// 兼容多种字段命名：HTTPS 用 `token`/`password`（+ 可选 `username`），
    /// SSH 用 `private_key`。加密字段在此解密。
    async fn load_git_credential(
        &self,
        cred_name: &str,
    ) -> anyhow::Result<steps::git_clone::GitCredential> {
        let row: (String, serde_json::Value) = sqlx::query_as(
            "SELECT cred_type, data FROM credentials WHERE name = $1"
        )
        .bind(cred_name)
        .fetch_one(&self.db)
        .await
        .map_err(|e| anyhow::anyhow!("Git credential '{}' not found: {}", cred_name, e))?;

        let (cred_type, mut data) = row;
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|e| anyhow::anyhow!("Failed to decrypt git credential '{}': {}", cred_name, e))?;
        }

        let username = git_username(&cred_type, data["username"].as_str());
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
        Ok(steps::git_clone::GitCredential { username, token, private_key })
    }

    /// 从 DB 加载平台托管的 Helm Chart 模板文件集
    async fn load_helm_chart_files(
        &self,
        chart_name: &str,
    ) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
        let row: Option<(serde_json::Value,)> =
            sqlx::query_as("SELECT files FROM helm_charts WHERE name = $1")
                .bind(chart_name)
                .fetch_optional(&self.db)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load platform helm chart '{}': {}", chart_name, e))?;
        let Some((files_json,)) = row else {
            return Err(anyhow::anyhow!(
                "Platform Helm chart template '{}' not found",
                chart_name
            ));
        };
        let files: std::collections::BTreeMap<String, String> = serde_json::from_value(files_json)
            .map_err(|e| anyhow::anyhow!("Invalid files JSON in helm chart '{}': {}", chart_name, e))?;
        Ok(files)
    }

    /// 从 DB 加载并解密 kubeconfig 凭证
    async fn load_kubeconfig_credential(&self, cred_name: &str) -> anyhow::Result<String> {
        let row: (serde_json::Value,) =
            sqlx::query_as("SELECT data FROM credentials WHERE name = $1")
                .bind(cred_name)
                .fetch_one(&self.db)
                .await
                .map_err(|e| anyhow::anyhow!("Kubeconfig credential '{}' not found: {}", cred_name, e))?;
        let mut data = row.0;
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key).map_err(|e| {
                anyhow::anyhow!("Failed to decrypt kubeconfig credential '{}': {}", cred_name, e)
            })?;
        }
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
        cred_name: &str,
    ) -> anyhow::Result<Option<(Option<String>, String, String)>> {
        if cred_name.trim().is_empty() {
            return Ok(None);
        }
        let row: Option<(serde_json::Value,)> =
            sqlx::query_as("SELECT data FROM credentials WHERE name = $1")
                .bind(cred_name)
                .fetch_optional(&self.db)
                .await
                .map_err(|err| anyhow::anyhow!("registry credential '{cred_name}' lookup failed: {err}"))?;
        let Some((mut data,)) = row else {
            return Err(anyhow::anyhow!("Registry credential '{}' not found", cred_name));
        };
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|err| anyhow::anyhow!("failed to decrypt registry credential: {err}"))?;
        }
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

    /// 解析 `set_secrets` 中的值：支持 `cred:<凭证名>.<字段名>` 引用 DB 加密凭证，否则原样返回
    async fn resolve_secret_value(&self, raw: &str) -> anyhow::Result<String> {
        let Some(rest) = raw.trim().strip_prefix("cred:") else {
            return Ok(raw.to_string());
        };
        let (cred_name, field) = rest.split_once('.').ok_or_else(|| {
            anyhow::anyhow!(
                "Invalid cred reference '{}', expected format 'cred:<credential_name>.<field>'",
                raw
            )
        })?;
        let row: (serde_json::Value,) =
            sqlx::query_as("SELECT data FROM credentials WHERE name = $1")
                .bind(cred_name.trim())
                .fetch_one(&self.db)
                .await
                .map_err(|e| anyhow::anyhow!("Credential '{}' not found: {}", cred_name, e))?;
        let mut data = row.0;
        if let Some(key) = sunmao_shared::crypto::load_encryption_key() {
            sunmao_shared::crypto::decrypt_sensitive_fields(&mut data, &key)
                .map_err(|e| anyhow::anyhow!("Failed to decrypt credential '{}': {}", cred_name, e))?;
        }
        let val = data
            .get(field.trim())
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                anyhow::anyhow!("Field '{}' not found in credential '{}'", field, cred_name)
            })?;
        Ok(val.to_string())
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

fn git_username(cred_type: &str, username: Option<&str>) -> Option<String> {
    let trimmed = username.map(str::trim).filter(|value| !value.is_empty());
    if let Some(value) = trimmed {
        return Some(value.to_string());
    }
    match cred_type {
        "github_token" => Some("x-access-token".to_string()),
        "gitee_token" => Some("oauth2".to_string()),
        _ => None,
    }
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
        };
        let mut log = crate::log_capture::LogCapture::new(build_id, "start".into(), runner.event_bus.clone());
        runner
            .execute_step(build_id, &print, &env, &mut log, "main", None, None)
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
        let mut if_log = crate::log_capture::LogCapture::new(build_id, "build-gate".into(), runner.event_bus.clone());
        runner
            .execute_step(build_id, &gate, &env, &mut if_log, "main", None, None)
            .await
            .expect("if then");
        assert!(if_log.full_log().contains("-> then"), "{}", if_log.full_log());

        env.insert("SKIP".into(), "true".into());
        let mut else_log = crate::log_capture::LogCapture::new(build_id, "build-gate".into(), runner.event_bus.clone());
        runner
            .execute_step(build_id, &gate, &env, &mut else_log, "main", None, None)
            .await
            .expect("if else");
        assert!(else_log.full_log().contains("-> else"), "{}", else_log.full_log());

        let cycle = sunmao_shared::pipeline::StepDef::While {
            name: "wait-index".into(),
            condition: r#"${loop_index} != "1""#.into(),
            steps: vec![],
            common: Default::default(),
        };
        let mut while_log = crate::log_capture::LogCapture::new(build_id, "wait-index".into(), runner.event_bus.clone());
        runner
            .execute_step(build_id, &cycle, &env, &mut while_log, "main", None, None)
            .await
            .expect("while");
        let text = while_log.full_log();
        assert!(text.contains("iteration 0"), "{text}");
        assert!(text.contains("stopped at loop_index=1"), "{text}");
        assert!(!text.contains("iteration 1"), "{text}");
    }
}
