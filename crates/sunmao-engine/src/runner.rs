//! Pipeline 执行器
//!
//! 按顺序执行 Pipeline 中的步骤，更新数据库状态，发布事件。

use crate::clients::kubernetes::KubeClient;
use crate::event::{EventBus, PipelineEvent};
use crate::log_capture::LogCapture;
use crate::steps;
use sqlx::PgPool;
use sunmao_shared::config::ExecutorConfig;
use sunmao_shared::models::BuildStatus;
use sunmao_shared::pipeline::{PipelineDef, StepDef};
use tracing::{error, info};
use uuid::Uuid;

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
    pub async fn run(&self, build_id: Uuid, pipeline_def: &PipelineDef) -> anyhow::Result<()> {
        info!(build_id = %build_id, pipeline = %pipeline_def.name, "Starting pipeline execution");

        // 更新构建状态为 running
        self.update_build_status(build_id, BuildStatus::Running).await?;
        self.event_bus.publish(PipelineEvent::BuildStarted { build_id });

        let mut success = true;

        // 顺序执行步骤
        for (i, step) in pipeline_def.steps.iter().enumerate() {
            let step_name = step.name().to_string();
            let step_order = i as i16;

            info!(build_id = %build_id, step = %step_name, "Executing step");

            // 更新步骤状态
            self.update_step_status(build_id, &step_name, "running").await?;
            self.event_bus.publish(PipelineEvent::StepStarted {
                build_id,
                step_name: step_name.clone(),
                step_order,
            });

            // 创建日志采集器
            let mut log_capture = LogCapture::new(build_id, step_name.clone(), self.event_bus.clone());

            // 执行步骤
            let result = self.execute_step(build_id, step, &mut log_capture).await;

            // 刷出剩余日志
            log_capture.flush();

            match result {
                Ok(()) => {
                    info!(build_id = %build_id, step = %step_name, "Step completed successfully");
                    self.update_step_status(build_id, &step_name, "success").await?;
                    self.event_bus.publish(PipelineEvent::StepFinished {
                        build_id,
                        step_name,
                        success: true,
                    });
                }
                Err(e) => {
                    error!(build_id = %build_id, step = %step_name, error = %e, "Step failed");
                    log_capture.append(&format!("\n[ERROR] {}\n", e));
                    log_capture.flush();
                    self.update_step_status(build_id, &step_name, "failed").await?;
                    self.event_bus.publish(PipelineEvent::StepFinished {
                        build_id,
                        step_name,
                        success: false,
                    });
                    success = false;
                    break;
                }
            }
        }

        // 更新构建最终状态
        let final_status = if success { BuildStatus::Success } else { BuildStatus::Failed };
        self.update_build_status(build_id, final_status).await?;
        self.event_bus.publish(PipelineEvent::BuildFinished { build_id, success });

        info!(build_id = %build_id, status = %final_status, "Pipeline execution finished");
        Ok(())
    }

    /// 执行单个步骤
    async fn execute_step(
        &self,
        build_id: Uuid,
        step: &StepDef,
        log: &mut LogCapture,
    ) -> anyhow::Result<()> {
        match step {
            StepDef::GitClone { name: _, url, branch, .. } => {
                let work_dir = format!("{}/{}", self.executor_config.work_dir, build_id);
                steps::git_clone::execute(url, branch.as_deref(), &work_dir, log).await
            }
            StepDef::KanikoBuild { name: _, dockerfile, context, destination, resources, timeout_secs, .. } => {
                let kube = self.kube.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Kubernetes client not available for Kaniko build")
                })?;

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
                    branch: String::from("master"),
                    swr_secret_name: Some("swr-auth".to_string()),
                };

                steps::kaniko_build::execute(kube, &params, log).await
            }
            StepDef::Deploy { name: _, namespace, deployment, image_overrides } => {
                let kube = self.kube.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Kubernetes client not available for deploy")
                })?;

                steps::deploy::execute(kube, namespace, deployment, image_overrides, log).await
            }
            StepDef::HealthCheck { name: _, namespace, deployment, http_url, timeout_secs, poll_interval_secs } => {
                let kube = self.kube.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("Kubernetes client not available for health check")
                })?;

                steps::health_check::execute(
                    kube,
                    namespace,
                    deployment,
                    http_url.as_deref(),
                    timeout_secs.unwrap_or(120),
                    poll_interval_secs.unwrap_or(5),
                    log,
                ).await
            }
        }
    }

    /// 更新构建状态
    async fn update_build_status(&self, build_id: Uuid, status: BuildStatus) -> anyhow::Result<()> {
        let now_clause = match status {
            BuildStatus::Running => ", started_at = now()",
            BuildStatus::Success | BuildStatus::Failed | BuildStatus::Cancelled => ", finished_at = now()",
            _ => "",
        };

        let query = format!(
            "UPDATE builds SET status = $1{} WHERE id = $2",
            now_clause
        );

        sqlx::query(&query)
            .bind(status.as_str())
            .bind(build_id)
            .execute(&self.db)
            .await?;

        Ok(())
    }

    /// 更新步骤状态
    async fn update_step_status(&self, build_id: Uuid, step_name: &str, status: &str) -> anyhow::Result<()> {
        let now_clause = match status {
            "running" => ", started_at = now()",
            "success" | "failed" | "cancelled" => ", finished_at = now()",
            _ => "",
        };

        let query = format!(
            "UPDATE build_steps SET status = $1{} WHERE build_id = $2 AND step_name = $3",
            now_clause
        );

        sqlx::query(&query)
            .bind(status)
            .bind(build_id)
            .bind(step_name)
            .execute(&self.db)
            .await?;

        Ok(())
    }
}
