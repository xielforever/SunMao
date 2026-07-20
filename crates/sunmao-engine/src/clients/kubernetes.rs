//! Kubernetes 客户端封装
//!
//! 基于 kube-rs，提供 Pod 创建/等待/日志获取/删除等高层操作。

use k8s_openapi::api::core::v1::{Pod, PodSpec, Container, ResourceRequirements};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::{Api, DeleteParams, LogParams, PostParams, WatchEvent, WatchParams};
use kube::Client;
use std::collections::BTreeMap;
use tracing::{debug, info};

/// Kubernetes 操作客户端
#[derive(Clone)]
pub struct KubeClient {
    client: Client,
}

impl KubeClient {
    /// 从集群内环境创建客户端（ServiceAccount）
    pub async fn new() -> anyhow::Result<Self> {
        let client = Client::try_default().await?;
        Ok(Self { client })
    }

    /// 从已有 kube Client 创建
    pub fn from_client(client: Client) -> Self {
        Self { client }
    }

    /// 获取内部 kube Client
    pub fn inner(&self) -> &Client {
        &self.client
    }

    /// 创建 Pod
    pub async fn create_pod(&self, namespace: &str, pod: &Pod) -> anyhow::Result<Pod> {
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let created = pods.create(&PostParams::default(), pod).await?;
        info!(namespace, name = ?created.metadata.name, "Pod created");
        Ok(created)
    }

    /// 删除 Pod
    pub async fn delete_pod(&self, namespace: &str, name: &str) -> anyhow::Result<()> {
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        match pods.delete(name, &DeleteParams::default()).await {
            Ok(_) => {
                debug!(namespace, name, "Pod deleted");
            }
            Err(kube::Error::Api(e)) if e.code == 404 => {
                debug!(namespace, name, "Pod already gone");
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    /// 等待 Pod 完成（Succeeded 或 Failed）
    ///
    /// 返回 Pod 最终状态。超时返回错误。
    pub async fn wait_pod_completion(
        &self,
        namespace: &str,
        name: &str,
        timeout_secs: u64,
    ) -> anyhow::Result<PodPhase> {
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);

        let wp = WatchParams::default()
            .fields(&format!("metadata.name={}", name))
            .timeout(timeout_secs as u32);

        let mut stream = pods.watch(&wp, "0").await?.boxed();

        use futures_util::StreamExt;
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(timeout_secs);

        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(anyhow::anyhow!("Timeout waiting for pod {}/{} to complete", namespace, name));
            }

            let event = tokio::time::timeout(remaining, stream.next()).await;

            match event {
                Ok(Some(Ok(WatchEvent::Modified(pod)))) | Ok(Some(Ok(WatchEvent::Added(pod)))) => {
                    if let Some(status) = &pod.status {
                        if let Some(phase) = &status.phase {
                            match phase.as_str() {
                                "Succeeded" => return Ok(PodPhase::Succeeded),
                                "Failed" => {
                                    let reason = status.reason.clone().unwrap_or_default();
                                    let message = status.message.clone().unwrap_or_default();
                                    return Ok(PodPhase::Failed { reason, message });
                                }
                                _ => {
                                    debug!(namespace, name, phase, "Pod still running");
                                }
                            }
                        }
                    }
                }
                Ok(Some(Ok(WatchEvent::Deleted(_)))) => {
                    return Err(anyhow::anyhow!("Pod {}/{} was deleted unexpectedly", namespace, name));
                }
                Ok(Some(Ok(WatchEvent::Error(e)))) => {
                    return Err(anyhow::anyhow!("Watch error for pod {}/{}: {:?}", namespace, name, e));
                }
                Ok(Some(Ok(WatchEvent::Bookmark(_)))) => {
                    // Bookmark events are just for bookkeeping, ignore
                }
                Ok(Some(Err(e))) => {
                    return Err(anyhow::anyhow!("Watch stream error: {}", e));
                }
                Ok(None) => {
                    // stream ended, check pod status directly
                    break;
                }
                Err(_) => {
                    return Err(anyhow::anyhow!("Timeout waiting for pod {}/{} to complete", namespace, name));
                }
            }
        }

        // Fallback: get pod status directly
        let pod = pods.get(name).await?;
        match pod.status.and_then(|s| s.phase) {
            Some(phase) if phase == "Succeeded" => Ok(PodPhase::Succeeded),
            Some(phase) if phase == "Failed" => Ok(PodPhase::Failed {
                reason: String::new(),
                message: String::new(),
            }),
            _ => Err(anyhow::anyhow!("Pod {}/{} did not complete in time", namespace, name)),
        }
    }

    /// 获取 Pod 日志
    pub async fn get_pod_logs(&self, namespace: &str, name: &str) -> anyhow::Result<String> {
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let lp = LogParams { follow: false, ..Default::default() };
        let logs = pods.logs(name, &lp).await?;
        Ok(logs)
    }

    /// 创建 Secret（docker-registry 类型）
    pub async fn create_docker_registry_secret(
        &self,
        namespace: &str,
        name: &str,
        docker_config_json: &str,
    ) -> anyhow::Result<()> {
        use k8s_openapi::api::core::v1::Secret;
        use k8s_openapi::ByteString;

        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), namespace);

        let secret = Secret {
            metadata: ObjectMeta {
                name: Some(name.to_string()),
                namespace: Some(namespace.to_string()),
                ..Default::default()
            },
            type_: Some("kubernetes.io/dockerconfigjson".to_string()),
            data: Some(BTreeMap::from([(
                ".dockerconfigjson".to_string(),
                ByteString(docker_config_json.as_bytes().to_vec()),
            )])),
            ..Default::default()
        };

        // 使用 server-side apply 语义：先尝试创建，已存在则替换
        match secrets.create(&PostParams::default(), &secret).await {
            Ok(_) => {
                info!(namespace, name, "Docker registry secret created");
            }
            Err(kube::Error::Api(e)) if e.code == 409 => {
                // 已存在，删除后重建
                secrets.delete(name, &DeleteParams::default()).await?;
                secrets.create(&PostParams::default(), &secret).await?;
                info!(namespace, name, "Docker registry secret replaced");
            }
            Err(e) => return Err(e.into()),
        }

        Ok(())
    }

    /// Patch Deployment 的容器镜像
    pub async fn patch_deployment_image(
        &self,
        namespace: &str,
        deployment_name: &str,
        container_name: &str,
        image: &str,
    ) -> anyhow::Result<()> {
        use k8s_openapi::api::apps::v1::Deployment;
        use kube::api::Patch;

        let deployments: Api<Deployment> = Api::namespaced(self.client.clone(), namespace);

        // JSON patch: 找到容器索引并更新镜像
        // 使用 strategic merge patch 更简单：直接 patch spec
        let patch = serde_json::json!({
            "spec": {
                "template": {
                    "spec": {
                        "containers": [{
                            "name": container_name,
                            "image": image
                        }]
                    }
                }
            }
        });

        deployments
            .patch(deployment_name, &kube::api::PatchParams::default(), &Patch::Strategic(&patch))
            .await?;

        info!(namespace, deployment_name, container_name, image, "Deployment image patched");
        Ok(())
    }

    /// 等待 Deployment rollout 完成
    pub async fn wait_deployment_ready(
        &self,
        namespace: &str,
        deployment_name: &str,
        timeout_secs: u64,
    ) -> anyhow::Result<()> {
        use k8s_openapi::api::apps::v1::Deployment;

        let deployments: Api<Deployment> = Api::namespaced(self.client.clone(), namespace);
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(timeout_secs);
        let poll_interval = tokio::time::Duration::from_secs(5);

        loop {
            if tokio::time::Instant::now() > deadline {
                return Err(anyhow::anyhow!(
                    "Timeout waiting for deployment {}/{} to be ready",
                    namespace, deployment_name
                ));
            }

            let deploy = deployments.get(deployment_name).await?;
            let spec_replicas = deploy.spec.as_ref().and_then(|s| s.replicas).unwrap_or(1);
            let available = deploy.status.as_ref().and_then(|s| s.available_replicas).unwrap_or(0);
            let updated = deploy.status.as_ref().and_then(|s| s.updated_replicas).unwrap_or(0);

            if available >= spec_replicas && updated >= spec_replicas {
                info!(namespace, deployment_name, "Deployment rollout complete");
                return Ok(());
            }

            debug!(
                namespace, deployment_name,
                available, updated, desired = spec_replicas,
                "Waiting for deployment rollout"
            );

            tokio::time::sleep(poll_interval).await;
        }
    }
}

/// Pod 最终阶段
#[derive(Debug)]
pub enum PodPhase {
    Succeeded,
    Failed { reason: String, message: String },
}

/// 构建 Kaniko Pod 定义
pub fn build_kaniko_pod(
    name: &str,
    namespace: &str,
    kaniko_image: &str,
    args: Vec<String>,
    cpu: &str,
    memory: &str,
    image_pull_secret: Option<&str>,
) -> Pod {
    let mut resources_map = BTreeMap::new();
    resources_map.insert("cpu".to_string(), Quantity(cpu.to_string()));
    resources_map.insert("memory".to_string(), Quantity(memory.to_string()));

    let mut limits = BTreeMap::new();
    limits.insert("cpu".to_string(), Quantity(cpu.to_string()));
    limits.insert("memory".to_string(), Quantity(memory.to_string()));

    let container = Container {
        name: "kaniko".to_string(),
        image: Some(kaniko_image.to_string()),
        args: Some(args),
        resources: Some(ResourceRequirements {
            limits: Some(limits),
            requests: Some(resources_map),
            ..Default::default()
        }),
        ..Default::default()
    };

    let image_pull_secrets = image_pull_secret.map(|secret| {
        vec![k8s_openapi::api::core::v1::LocalObjectReference {
            name: secret.to_string(),
        }]
    });

    Pod {
        metadata: ObjectMeta {
            name: Some(name.to_string()),
            namespace: Some(namespace.to_string()),
            labels: Some(BTreeMap::from([
                ("app.kubernetes.io/managed-by".to_string(), "sunmao".to_string()),
                ("sunmao.dev/component".to_string(), "kaniko-build".to_string()),
            ])),
            ..Default::default()
        },
        spec: Some(PodSpec {
            restart_policy: Some("Never".to_string()),
            containers: vec![container],
            image_pull_secrets,
            ..Default::default()
        }),
        ..Default::default()
    }
}
