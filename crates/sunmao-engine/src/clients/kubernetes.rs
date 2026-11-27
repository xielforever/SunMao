//! Kubernetes 客户端封装
//!
//! 基于 kube-rs，提供 Pod 创建/等待/日志获取/删除等高层操作。

use k8s_openapi::api::core::v1::{Pod, PodSpec, Container, ResourceRequirements};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::{Api, DeleteParams, ListParams, LogParams, PostParams};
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

    /// 清理残留的 SunMao 管理 Pod（超过指定时间的）
    pub async fn cleanup_stale_pods(&self, namespace: &str, max_age_secs: u64) -> anyhow::Result<u32> {
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let lp = ListParams::default().labels("app.kubernetes.io/managed-by=sunmao");
        let pod_list = pods.list(&lp).await?;

        let now = chrono::Utc::now();
        let mut cleaned = 0u32;

        for pod in &pod_list.items {
            let name = pod.metadata.name.as_deref().unwrap_or_default();
            let created = pod.metadata.creation_timestamp
                .as_ref()
                .map(|t| t.0)
                .unwrap_or(now);

            let age = (now - created).num_seconds().max(0) as u64;
            if age > max_age_secs {
                if let Err(e) = self.delete_pod(namespace, name).await {
                    debug!(namespace, name, error = %e, "Failed to cleanup stale pod");
                } else {
                    cleaned += 1;
                }
            }
        }

        if cleaned > 0 {
            info!(namespace, cleaned, "Cleaned up stale build pods");
        }
        Ok(cleaned)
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
    /// 使用轮询方式检查 Pod 状态，避免 WatchParams timeout 限制。
    pub async fn wait_pod_completion(
        &self,
        namespace: &str,
        name: &str,
        timeout_secs: u64,
    ) -> anyhow::Result<PodPhase> {
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(timeout_secs);
        let poll_interval = tokio::time::Duration::from_secs(3);

        loop {
            if tokio::time::Instant::now() > deadline {
                return Err(anyhow::anyhow!("Timeout waiting for pod {}/{} to complete", namespace, name));
            }

            match pods.get(name).await {
                Ok(pod) => {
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
                Err(kube::Error::Api(e)) if e.code == 404 => {
                    return Err(anyhow::anyhow!("Pod {}/{} not found (may have been deleted)", namespace, name));
                }
                Err(e) => {
                    debug!(namespace, name, error = %e, "Transient error polling pod");
                }
            }

            tokio::time::sleep(poll_interval).await;
        }
    }

    /// 获取 Pod 日志
    pub async fn get_pod_logs(&self, namespace: &str, name: &str) -> anyhow::Result<String> {
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let lp = LogParams { follow: false, ..Default::default() };
        let logs = pods.logs(name, &lp).await?;
        Ok(logs)
    }

    /// 获取 Pod 指定容器的日志
    pub async fn get_container_logs(&self, namespace: &str, name: &str, container: &str) -> anyhow::Result<String> {
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let lp = LogParams {
            follow: false,
            container: Some(container.to_string()),
            ..Default::default()
        };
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

    /// 创建临时 Opaque Secret（供临时 Helm Pod 挂载 kubeconfig、敏感 values 与仓库凭据）
    pub async fn create_opaque_secret(
        &self,
        namespace: &str,
        name: &str,
        entries: BTreeMap<String, Vec<u8>>,
    ) -> anyhow::Result<()> {
        use k8s_openapi::api::core::v1::Secret;
        use k8s_openapi::ByteString;

        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), namespace);
        let data = entries
            .into_iter()
            .map(|(k, v)| (k, ByteString(v)))
            .collect();

        let secret = Secret {
            metadata: ObjectMeta {
                name: Some(name.to_string()),
                namespace: Some(namespace.to_string()),
                labels: Some(BTreeMap::from([
                    ("app.kubernetes.io/managed-by".to_string(), "sunmao".to_string()),
                    ("sunmao.dev/component".to_string(), "helm-deploy".to_string()),
                ])),
                ..Default::default()
            },
            type_: Some("Opaque".to_string()),
            data: Some(data),
            ..Default::default()
        };

        match secrets.create(&PostParams::default(), &secret).await {
            Ok(_) => debug!(namespace, name, "Temporary opaque secret created"),
            Err(kube::Error::Api(e)) if e.code == 409 => {
                secrets.delete(name, &DeleteParams::default()).await?;
                secrets.create(&PostParams::default(), &secret).await?;
                debug!(namespace, name, "Temporary opaque secret replaced");
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    /// 删除 Secret（不存在时忽略 404）
    pub async fn delete_secret(&self, namespace: &str, name: &str) -> anyhow::Result<()> {
        use k8s_openapi::api::core::v1::Secret;

        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), namespace);
        match secrets.delete(name, &DeleteParams::default()).await {
            Ok(_) => debug!(namespace, name, "Secret deleted"),
            Err(kube::Error::Api(e)) if e.code == 404 => debug!(namespace, name, "Secret already gone"),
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

/// 构建 Kaniko Pod 定义（带 git clone initContainer 或共享工作区挂载）
pub fn build_kaniko_pod(
    name: &str,
    namespace: &str,
    kaniko_image: &str,
    args: Vec<String>,
    cpu: &str,
    memory: &str,
    image_pull_secret: Option<&str>,
    git_repo: Option<&str>,
    git_branch: Option<&str>,
    git_image: Option<&str>,
    docker_config_secret: Option<&str>,
    workspace_host_path: Option<&str>,
    node_name: Option<&str>,
) -> Pod {
    let mut resources_map = BTreeMap::new();
    resources_map.insert("cpu".to_string(), Quantity(cpu.to_string()));
    resources_map.insert("memory".to_string(), Quantity(memory.to_string()));

    let mut limits = BTreeMap::new();
    limits.insert("cpu".to_string(), Quantity(cpu.to_string()));
    limits.insert("memory".to_string(), Quantity(memory.to_string()));

    // Volume mounts for kaniko container
    let mut volume_mounts = vec![];
    let mut volumes = vec![];

    // If git repo is specified, add initContainer and workspace volume
    let init_containers = if let (Some(repo), Some(git_img)) = (git_repo, git_image) {
        let branch = git_branch.unwrap_or("master");
        volume_mounts.push(k8s_openapi::api::core::v1::VolumeMount {
            name: "workspace".to_string(),
            mount_path: "/workspace".to_string(),
            ..Default::default()
        });
        volumes.push(k8s_openapi::api::core::v1::Volume {
            name: "workspace".to_string(),
            empty_dir: Some(k8s_openapi::api::core::v1::EmptyDirVolumeSource::default()),
            ..Default::default()
        });

        Some(vec![k8s_openapi::api::core::v1::Container {
            name: "git-clone".to_string(),
            image: Some(git_img.to_string()),
            command: Some(vec!["/bin/sh".to_string()]),
            args: Some(vec!["-c".to_string(), format!(
                "git clone --depth 1 --branch {} {} /workspace && cd /workspace && echo \"COMMIT_SHA=$(git rev-parse HEAD)\" && echo \"COMMIT_MSG=$(git log -1 --format=%s)\"",
                branch, repo
            )]),
            volume_mounts: Some(vec![k8s_openapi::api::core::v1::VolumeMount {
                name: "workspace".to_string(),
                mount_path: "/workspace".to_string(),
                ..Default::default()
            }]),
            ..Default::default()
        }])
    } else {
        if let Some(host_path) = workspace_host_path {
            volume_mounts.push(k8s_openapi::api::core::v1::VolumeMount {
                name: "workspace".to_string(),
                mount_path: "/workspace".to_string(),
                ..Default::default()
            });
            volumes.push(k8s_openapi::api::core::v1::Volume {
                name: "workspace".to_string(),
                host_path: Some(k8s_openapi::api::core::v1::HostPathVolumeSource {
                    path: host_path.to_string(),
                    type_: Some("DirectoryOrCreate".to_string()),
                }),
                ..Default::default()
            });
        }
        None
    };

    // Add docker config volume if secret is specified
    if let Some(secret_name) = docker_config_secret {
        volume_mounts.push(k8s_openapi::api::core::v1::VolumeMount {
            name: "docker-config".to_string(),
            mount_path: "/kaniko/.docker".to_string(),
            ..Default::default()
        });
        volumes.push(k8s_openapi::api::core::v1::Volume {
            name: "docker-config".to_string(),
            secret: Some(k8s_openapi::api::core::v1::SecretVolumeSource {
                secret_name: Some(secret_name.to_string()),
                items: Some(vec![k8s_openapi::api::core::v1::KeyToPath {
                    key: ".dockerconfigjson".to_string(),
                    path: "config.json".to_string(),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    let container = Container {
        name: "kaniko".to_string(),
        image: Some(kaniko_image.to_string()),
        args: Some(args),
        resources: Some(ResourceRequirements {
            limits: Some(limits),
            requests: Some(resources_map),
            ..Default::default()
        }),
        volume_mounts: if volume_mounts.is_empty() { None } else { Some(volume_mounts) },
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
            node_name: node_name.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            restart_policy: Some("Never".to_string()),
            containers: vec![container],
            init_containers,
            image_pull_secrets,
            volumes: if volumes.is_empty() { None } else { Some(volumes) },
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// 构建 Shell 执行 Pod
///
/// 在指定镜像中通过 `/bin/sh -c` 执行脚本；若指定 workspace_host_path，
/// 则挂载该宿主目录到 /workspace 并作为工作目录，实现产物跨步骤流转。
pub fn build_shell_pod(
    name: &str,
    namespace: &str,
    image: &str,
    script: &str,
    cpu: &str,
    memory: &str,
    workspace_host_path: Option<&str>,
    image_pull_secret: Option<&str>,
    node_name: Option<&str>,
) -> Pod {
    let mut requests = BTreeMap::new();
    requests.insert("cpu".to_string(), Quantity(cpu.to_string()));
    requests.insert("memory".to_string(), Quantity(memory.to_string()));
    let mut limits = BTreeMap::new();
    limits.insert("cpu".to_string(), Quantity(cpu.to_string()));
    limits.insert("memory".to_string(), Quantity(memory.to_string()));

    let mut volume_mounts = vec![];
    let mut volumes = vec![];
    let mut working_dir = None;

    if let Some(host_path) = workspace_host_path {
        volume_mounts.push(k8s_openapi::api::core::v1::VolumeMount {
            name: "workspace".to_string(),
            mount_path: "/workspace".to_string(),
            ..Default::default()
        });
        volumes.push(k8s_openapi::api::core::v1::Volume {
            name: "workspace".to_string(),
            host_path: Some(k8s_openapi::api::core::v1::HostPathVolumeSource {
                path: host_path.to_string(),
                type_: Some("DirectoryOrCreate".to_string()),
            }),
            ..Default::default()
        });
        working_dir = Some("/workspace".to_string());
    }

    let container = Container {
        name: "shell".to_string(),
        image: Some(image.to_string()),
        command: Some(vec!["/bin/sh".to_string(), "-c".to_string()]),
        args: Some(vec![script.to_string()]),
        working_dir,
        resources: Some(ResourceRequirements {
            limits: Some(limits),
            requests: Some(requests),
            ..Default::default()
        }),
        volume_mounts: if volume_mounts.is_empty() { None } else { Some(volume_mounts) },
        ..Default::default()
    };

    Pod {
        metadata: ObjectMeta {
            name: Some(name.to_string()),
            namespace: Some(namespace.to_string()),
            labels: Some(BTreeMap::from([
                ("app.kubernetes.io/managed-by".to_string(), "sunmao".to_string()),
                ("sunmao.dev/component".to_string(), "shell".to_string()),
            ])),
            ..Default::default()
        },
        spec: Some(PodSpec {
            node_name: node_name.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            restart_policy: Some("Never".to_string()),
            containers: vec![container],
            volumes: if volumes.is_empty() { None } else { Some(volumes) },
            image_pull_secrets: image_pull_secret
                .map(str::trim)
                .filter(|secret| !secret.is_empty())
                .map(|secret| {
                    vec![k8s_openapi::api::core::v1::LocalObjectReference {
                        name: secret.to_string(),
                    }]
                }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// 构建临时 Helm 执行 Pod
///
/// 按步骤指定版本拉起隔离 Helm 容器；敏感凭据（kubeconfig / 敏感 values / 仓库登录口令）
/// 仅通过临时 Secret 只读挂载到 `/var/run/sunmao-helm`（权限 0400），执行完毕立即清理。
pub fn build_helm_pod(
    name: &str,
    namespace: &str,
    image: &str,
    script: &str,
    cpu: &str,
    memory: &str,
    workspace_host_path: Option<&str>,
    secret_name: Option<&str>,
    has_kubeconfig: bool,
    service_account_name: Option<&str>,
    image_pull_secret: Option<&str>,
    node_name: Option<&str>,
) -> Pod {
    use k8s_openapi::api::core::v1::{EnvVar, SecretVolumeSource, Volume, VolumeMount};

    let mut requests = BTreeMap::new();
    requests.insert("cpu".to_string(), Quantity(cpu.to_string()));
    requests.insert("memory".to_string(), Quantity(memory.to_string()));
    let mut limits = BTreeMap::new();
    limits.insert("cpu".to_string(), Quantity(cpu.to_string()));
    limits.insert("memory".to_string(), Quantity(memory.to_string()));

    let mut volume_mounts = vec![];
    let mut volumes = vec![];
    let mut working_dir = None;

    if let Some(host_path) = workspace_host_path {
        volume_mounts.push(VolumeMount {
            name: "workspace".to_string(),
            mount_path: "/workspace".to_string(),
            ..Default::default()
        });
        volumes.push(Volume {
            name: "workspace".to_string(),
            host_path: Some(k8s_openapi::api::core::v1::HostPathVolumeSource {
                path: host_path.to_string(),
                type_: Some("DirectoryOrCreate".to_string()),
            }),
            ..Default::default()
        });
        working_dir = Some("/workspace".to_string());
    }

    if let Some(sec_name) = secret_name {
        volume_mounts.push(VolumeMount {
            name: "helm-secrets".to_string(),
            mount_path: "/var/run/sunmao-helm".to_string(),
            read_only: Some(true),
            ..Default::default()
        });
        volumes.push(Volume {
            name: "helm-secrets".to_string(),
            secret: Some(SecretVolumeSource {
                secret_name: Some(sec_name.to_string()),
                default_mode: Some(0o400),
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    let mut env_vars = vec![
        EnvVar {
            name: "HELM_CACHE_HOME".to_string(),
            value: Some("/tmp/.helm/cache".to_string()),
            ..Default::default()
        },
        EnvVar {
            name: "HELM_CONFIG_HOME".to_string(),
            value: Some("/tmp/.helm/config".to_string()),
            ..Default::default()
        },
        EnvVar {
            name: "HELM_DATA_HOME".to_string(),
            value: Some("/tmp/.helm/data".to_string()),
            ..Default::default()
        },
    ];
    if has_kubeconfig {
        env_vars.push(EnvVar {
            name: "KUBECONFIG".to_string(),
            value: Some("/var/run/sunmao-helm/kubeconfig".to_string()),
            ..Default::default()
        });
    }

    let container = Container {
        name: "helm".to_string(),
        image: Some(image.to_string()),
        command: Some(vec!["/bin/sh".to_string(), "-c".to_string()]),
        args: Some(vec![script.to_string()]),
        working_dir,
        env: Some(env_vars),
        resources: Some(ResourceRequirements {
            limits: Some(limits),
            requests: Some(requests),
            ..Default::default()
        }),
        volume_mounts: if volume_mounts.is_empty() {
            None
        } else {
            Some(volume_mounts)
        },
        ..Default::default()
    };

    Pod {
        metadata: ObjectMeta {
            name: Some(name.to_string()),
            namespace: Some(namespace.to_string()),
            labels: Some(BTreeMap::from([
                ("app.kubernetes.io/managed-by".to_string(), "sunmao".to_string()),
                ("sunmao.dev/component".to_string(), "helm-deploy".to_string()),
            ])),
            ..Default::default()
        },
        spec: Some(PodSpec {
            node_name: node_name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            service_account_name: service_account_name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            automount_service_account_token: Some(!has_kubeconfig),
            restart_policy: Some("Never".to_string()),
            containers: vec![container],
            volumes: if volumes.is_empty() {
                None
            } else {
                Some(volumes)
            },
            image_pull_secrets: image_pull_secret
                .map(str::trim)
                .filter(|secret| !secret.is_empty())
                .map(|secret| {
                    vec![k8s_openapi::api::core::v1::LocalObjectReference {
                        name: secret.to_string(),
                    }]
                }),
            ..Default::default()
        }),
        ..Default::default()
    }
}
