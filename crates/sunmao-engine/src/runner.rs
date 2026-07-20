//! Pipeline 执行器
//!
//! 按顺序执行 Pipeline 中的步骤，更新数据库状态，发布事件。

use crate::clients::kubernetes::KubeClient;
use crate::event::{EventBus, PipelineEvent};
use crate::log_capture::LogCapture;
use crate::steps;
use regex::Regex;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::LazyLock;
use sunmao_shared::config::ExecutorConfig;
use sunmao_shared::models::BuildStatus;
use sunmao_shared::pipeline::{PipelineDef, StepDef};
use tokio::sync::watch;
use tracing::{error, info};
use uuid::Uuid;

/// 环境变量替换正则：匹配 ${VAR_NAME}
static ENV_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}").unwrap()
});

/// 替换字符串中的环境变量 ${VAR}，未定义的变量保留原样
fn substitute_env(s: &str, env: &HashMap<String, String>) -> String {
    ENV_PATTERN.replace_all(s, |caps: &regex::Captures| {
        let key = &caps[1];
        env.get(key).cloned().unwrap_or_else(|| caps[0].to_string())
    }).to_string()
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

    /// 执行一个构建
    ///
    /// 按顺序执行所有步骤，任一步骤失败则终止。
    /// 支持通过 cancel_rx 接收取消信号。
    pub async fn run(
        &self,
        build_id: Uuid,
        pipeline_def: &PipelineDef,
        branch: &str,
        cancel_rx: Option<watch::Receiver<bool>>,
    ) -> anyhow::Result<()> {
        info!(build_id = %build_id, pipeline = %pipeline_def.name, "Starting pipeline execution");

        // 发布构建开始事件（状态已由 worker 通过乐观锁更新为 running）
        self.event_bus.publish(PipelineEvent::BuildStarted { build_id });

        let mut success = true;
        // 全局环境变量（跨步骤持久，支持动态注入 COMMIT_SHA 等）
        let mut env = pipeline_def.env.clone().unwrap_or_default();

        // 注入内置变量
        env.insert("TIMESTAMP".to_string(), chrono::Utc::now().format("%Y%m%d%H%M%S").to_string());
        if let Ok((build_number,)) = sqlx::query_as::<_, (i32,)>(
            "SELECT number FROM builds WHERE id = $1"
        ).bind(build_id).fetch_one(&self.db).await {
            env.insert("BUILD_NUMBER".to_string(), build_number.to_string());
        }

        // 按 parallel_group 分组执行步骤
        let mut i = 0;
        while i < pipeline_def.steps.len() {
            // 检查取消信号
            if let Some(rx) = &cancel_rx {
                if *rx.borrow() {
                    info!(build_id = %build_id, "Build cancelled before step {}", pipeline_def.steps[i].name());
                    self.update_build_status(build_id, BuildStatus::Cancelled).await?;
                    self.event_bus.publish(PipelineEvent::BuildFinished { build_id, success: false });
                    return Ok(());
                }
            }

            let step = &pipeline_def.steps[i];
            let group = step.parallel_group();

            // 收集同一并行组的连续步骤
            let mut group_steps = vec![(i, step)];
            if let Some(group_name) = group {
                let mut j = i + 1;
                while j < pipeline_def.steps.len() {
                    if pipeline_def.steps[j].parallel_group() == Some(group_name) {
                        group_steps.push((j, &pipeline_def.steps[j]));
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
                let step_result = self.execute_single_step(build_id, step, idx as i16, &env, branch).await;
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
                        success = false;
                        break;
                    }
                }
            } else {
                // 并行执行同组步骤
                info!(build_id = %build_id, group = ?group, count = group_steps.len(), "Executing parallel group");
                let mut set = tokio::task::JoinSet::new();

                for (idx, step) in &group_steps {
                    let step_name = step.name().to_string();
                    let step_order = *idx as i16;
                    self.update_step_status(build_id, &step_name, "running").await?;
                    self.event_bus.publish(PipelineEvent::StepStarted {
                        build_id,
                        step_name: step_name.clone(),
                        step_order,
                    });
                }

                // 并行执行每个步骤
                for (idx, step) in &group_steps {
                    let step_name = step.name().to_string();
                    let step_order = *idx as i16;
                    let db = self.db.clone();
                    let event_bus = self.event_bus.clone();
                    let kube = self.kube.clone();
                    let executor_config = self.executor_config.clone();
                    let env_clone = env.clone();
                    let branch_str = branch.to_string();
                    let step_clone = (*step).clone();

                    set.spawn(async move {
                        let runner = PipelineRunner { db, event_bus, kube, executor_config };
                        let mut log_capture = LogCapture::new(build_id, step_name.clone(), runner.event_bus.clone());
                        let result = runner.execute_step(build_id, &step_clone, &env_clone, &mut log_capture, &branch_str).await;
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
                            self.event_bus.publish(PipelineEvent::StepFinished { build_id, step_name, success: false });
                            group_success = false;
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
    ) -> anyhow::Result<Option<steps::kaniko_build::CommitInfo>> {
        let step_name = step.name().to_string();
        info!(build_id = %build_id, step = %step_name, "Executing step");

        self.update_step_status(build_id, &step_name, "running").await?;
        self.event_bus.publish(PipelineEvent::StepStarted {
            build_id,
            step_name: step_name.clone(),
            step_order,
        });

        let mut log_capture = LogCapture::new(build_id, step_name.clone(), self.event_bus.clone());
        let result = self.execute_step(build_id, step, env, &mut log_capture, branch).await;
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
    ) -> anyhow::Result<Option<steps::kaniko_build::CommitInfo>> {
        match step {
            StepDef::GitClone { name: _, url, branch: step_branch, .. } => {
                let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);
                // YAML 中未指定 branch 时 fallback 到构建记录的分支
                let effective_branch = step_branch.clone().unwrap_or_else(|| branch.to_string());
                steps::git_clone::execute(url, Some(&effective_branch), &work_dir, log).await?;
                Ok(None)
            }
            StepDef::KanikoBuild { name: _, dockerfile, context, destination, credential, resources, timeout_secs, .. } => {
                let kube = self.kube.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Kubernetes client not available for Kaniko build")
                })?;

                // Substitute environment variables
                let dockerfile = substitute_env(dockerfile, env);
                let context = substitute_env(context, env);
                let destination = substitute_env(destination, env);
                let credential = substitute_env(credential, env);

                // Look up credential and create K8s secret
                let swr_secret = match self.lookup_and_create_swr_secret(kube, &credential).await {
                    Ok(secret_name) => Some(secret_name),
                    Err(e) => {
                        tracing::warn!("Failed to create SWR secret: {}, proceeding without auth", e);
                        None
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

                let params = steps::kaniko_build::KanikoBuildParams {
                    build_id,
                    dockerfile: dockerfile.clone(),
                    context: context.clone(),
                    destination: destination.clone(),
                    kaniko_image: self.executor_config.kaniko_image.clone(),
                    namespace: self.executor_config.build_namespace.clone(),
                    cpu: resources.as_ref().map(|r| r.cpu.clone()).unwrap_or_else(|| "2".to_string()),
                    memory: resources.as_ref().map(|r| r.memory.clone()).unwrap_or_else(|| "4Gi".to_string()),
                    timeout_secs: timeout_secs.unwrap_or(600),
                    branch: branch.to_string(),
                    swr_secret_name: swr_secret,
                    git_repo,
                    git_image: Some(self.executor_config.git_image.clone()),
                };

                steps::kaniko_build::execute(kube, &params, log).await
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
            StepDef::HealthCheck { name: _, namespace, deployment, http_url, timeout_secs, poll_interval_secs, .. } => {
                let kube = self.kube.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Kubernetes client not available for health check")
                })?;

                let namespace = substitute_env(namespace, env);
                let deployment = substitute_env(deployment, env);
                let http_url = http_url.as_ref().map(|u| substitute_env(u, env));

                steps::health_check::execute(
                    kube,
                    &namespace,
                    &deployment,
                    http_url.as_deref(),
                    timeout_secs.unwrap_or(120),
                    poll_interval_secs.unwrap_or(5),
                    log,
                ).await?;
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

    /// 更新步骤状态
    async fn update_step_status(&self, build_id: Uuid, step_name: &str, status: &str) -> anyhow::Result<()> {
        let query = match status {
            "running" => "UPDATE build_steps SET status = $1, started_at = now() WHERE build_id = $2 AND step_name = $3",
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

    /// 持久化步骤日志到数据库
    async fn persist_step_log(&self, build_id: Uuid, step_name: &str, log_output: &str) {
        let result = sqlx::query(
            "UPDATE build_steps SET log_output = $1 WHERE build_id = $2 AND step_name = $3"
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
}
