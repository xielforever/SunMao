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

    /// 从 kubeconfig YAML 内容创建目标集群/命名空间客户端
    pub async fn from_kubeconfig_yaml(kubeconfig_yaml: &str) -> anyhow::Result<Self> {
        let kc = kube::config::Kubeconfig::from_yaml(kubeconfig_yaml)
            .map_err(|e| anyhow::anyhow!("Invalid kubeconfig YAML: {e}"))?;
        let config = kube::Config::from_custom_kubeconfig(
            kc,
            &kube::config::KubeConfigOptions::default(),
        )
        .await
        .map_err(|e| anyhow::anyhow!("Failed to build kube Config from kubeconfig: {e}"))?;
        let client = Client::try_from(config)
            .map_err(|e| anyhow::anyhow!("Failed to create kube Client from kubeconfig: {e}"))?;
        Ok(Self { client })
    }

    /// 获取内部 kube Client
    pub fn inner(&self) -> &Client {
        &self.client
    }

    /// 探测 Kubernetes API Server 版本及目标命名空间 Pod 列举权限
    pub async fn probe_connectivity(&self, namespace: &str) -> Result<String, String> {
        let ver = self
            .client
            .apiserver_version()
            .await
            .map_err(|e| format!("Kubernetes API 连通失败：{e}"))?;
        let ver_str = ver.git_version;
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let lp = ListParams::default().limit(1);
        pods.list(&lp)
            .await
            .map_err(|e| format!("已连接集群 ({ver_str})，但命名空间 {namespace} Pod 探测失败：{e}"))?;
        Ok(ver_str)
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

    /// 精确清理意外重启遗留终态构建所关联的孤儿 Pod 与临时 Secret
    pub async fn cleanup_orphaned_build_resources(
        &self,
        namespace: &str,
        build_ids: &[uuid::Uuid],
    ) -> anyhow::Result<(u32, u32)> {
        use k8s_openapi::api::core::v1::Secret;

        if build_ids.is_empty() {
            return Ok((0, 0));
        }

        let lp = ListParams::default().labels("app.kubernetes.io/managed-by=sunmao");
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), namespace);
        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), namespace);

        let mut pods_deleted = 0u32;
        for pod in pods.list(&lp).await?.items {
            let name = pod.metadata.name.as_deref().unwrap_or_default();
            if resource_matches_build_ids(name, pod.metadata.labels.as_ref(), build_ids) {
                if let Err(e) = self.delete_pod(namespace, name).await {
                    debug!(namespace, name, error = %e, "Failed to cleanup orphaned pod");
                } else {
                    pods_deleted += 1;
                }
            }
        }

        let mut secrets_deleted = 0u32;
        for sec in secrets.list(&lp).await?.items {
            let name = sec.metadata.name.as_deref().unwrap_or_default();
            if resource_matches_build_ids(name, sec.metadata.labels.as_ref(), build_ids) {
                if let Err(e) = self.delete_secret(namespace, name).await {
                    debug!(namespace, name, error = %e, "Failed to cleanup orphaned secret");
                } else {
                    secrets_deleted += 1;
                }
            }
        }

        Ok((pods_deleted, secrets_deleted))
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
        self.create_docker_registry_secret_for_build(namespace, name, None, docker_config_json)
            .await
    }

    /// 创建关联指定 `build_id` 的 Docker 镜像仓库拉取 Secret（便于服务重启或孤儿 GC 时按标签清理）
    pub async fn create_docker_registry_secret_for_build(
        &self,
        namespace: &str,
        name: &str,
        build_id: Option<uuid::Uuid>,
        docker_config_json: &str,
    ) -> anyhow::Result<()> {
        use k8s_openapi::api::core::v1::Secret;
        use k8s_openapi::ByteString;

        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), namespace);

        let mut labels = BTreeMap::from([
            ("app.kubernetes.io/managed-by".to_string(), "sunmao".to_string()),
            ("sunmao.dev/component".to_string(), "registry-auth".to_string()),
        ]);
        if let Some(bid) = build_id {
            labels.insert("sunmao.dev/build-id".to_string(), bid.to_string());
        }

        let secret = Secret {
            metadata: ObjectMeta {
                name: Some(name.to_string()),
                namespace: Some(namespace.to_string()),
                labels: Some(labels),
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

    /// 创建临时 Opaque Secret（供临时 Helm/Shell Pod 挂载 kubeconfig、敏感 values 与仓库凭据）
    pub async fn create_opaque_secret(
        &self,
        namespace: &str,
        name: &str,
        entries: BTreeMap<String, Vec<u8>>,
    ) -> anyhow::Result<()> {
        self.create_opaque_secret_for_build(namespace, name, None, entries)
            .await
    }

    /// 创建关联指定 `build_id` 的临时 Opaque Secret（便于服务重启自愈时精准清理）
    pub async fn create_opaque_secret_for_build(
        &self,
        namespace: &str,
        name: &str,
        build_id: Option<uuid::Uuid>,
        entries: BTreeMap<String, Vec<u8>>,
    ) -> anyhow::Result<()> {
        use k8s_openapi::api::core::v1::Secret;
        use k8s_openapi::ByteString;

        let secrets: Api<Secret> = Api::namespaced(self.client.clone(), namespace);
        let data = entries
            .into_iter()
            .map(|(k, v)| (k, ByteString(v)))
            .collect();

        let mut labels = BTreeMap::from([
            ("app.kubernetes.io/managed-by".to_string(), "sunmao".to_string()),
            ("sunmao.dev/component".to_string(), "helm-deploy".to_string()),
        ]);
        if let Some(bid) = build_id {
            labels.insert("sunmao.dev/build-id".to_string(), bid.to_string());
        }

        let secret = Secret {
            metadata: ObjectMeta {
                name: Some(name.to_string()),
                namespace: Some(namespace.to_string()),
                labels: Some(labels),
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

    /// 检查命名空间 RBAC 权限（通过 SelfSubjectAccessReview）
    pub async fn check_namespace_rbac(
        &self,
        namespace: &str,
    ) -> Vec<(String, String, bool, String)> {
        use k8s_openapi::api::authorization::v1::{
            ResourceAttributes, SelfSubjectAccessReview, SelfSubjectAccessReviewSpec,
        };

        let api: Api<SelfSubjectAccessReview> = Api::all(self.client.clone());
        let checks = [
            ("pods", "create", "创建构建 Pod"),
            ("pods", "get", "读取 Pod 状态与日志"),
            ("pods", "delete", "清理构建 Pod"),
            ("secrets", "create", "创建临时 Secret"),
            ("secrets", "delete", "清理临时 Secret"),
            ("deployments", "patch", "滚动更新 Deployment"),
        ];

        let mut results = Vec::with_capacity(checks.len());
        for (resource, verb, label) in checks {
            let review = SelfSubjectAccessReview {
                spec: SelfSubjectAccessReviewSpec {
                    resource_attributes: Some(ResourceAttributes {
                        namespace: Some(namespace.to_string()),
                        verb: Some(verb.to_string()),
                        resource: Some(resource.to_string()),
                        group: if resource == "deployments" {
                            Some("apps".to_string())
                        } else {
                            None
                        },
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                ..Default::default()
            };
            match api.create(&PostParams::default(), &review).await {
                Ok(resp) => {
                    let status = resp.status.unwrap_or_default();
                    let detail = if status.allowed {
                        format!("{resource}.{verb} 允许")
                    } else {
                        status
                            .reason
                            .unwrap_or_else(|| format!("{resource}.{verb} 被拒绝"))
                    };
                    results.push((
                        format!("rbac_{resource}_{verb}"),
                        label.to_string(),
                        status.allowed,
                        detail,
                    ));
                }
                Err(e) => {
                    results.push((
                        format!("rbac_{resource}_{verb}"),
                        label.to_string(),
                        false,
                        format!("SelfSubjectAccessReview 调用失败: {e}"),
                    ));
                }
            }
        }
        results
    }

    /// 检查命名空间是否存在
    pub async fn check_namespace_exists(&self, namespace: &str) -> Result<bool, String> {
        use k8s_openapi::api::core::v1::Namespace;

        let api: Api<Namespace> = Api::all(self.client.clone());
        match api.get_opt(namespace).await {
            Ok(Some(_)) => Ok(true),
            Ok(None) => Ok(false),
            Err(e) => Err(format!("查询命名空间 '{namespace}' 失败: {e}")),
        }
    }

    /// 校验 StorageClass 是否存在并读取其 provisioner
    pub async fn check_storage_class_exists(&self, name: &str) -> Result<String, String> {
        use k8s_openapi::api::storage::v1::StorageClass;

        let api: Api<StorageClass> = Api::all(self.client.clone());
        match api.get_opt(name).await {
            Ok(Some(sc)) => Ok(sc.provisioner),
            Ok(None) => Err(format!("StorageClass '{name}' 不存在")),
            Err(e) => Err(format!("查询 StorageClass '{name}' 失败: {e}")),
        }
    }

    /// 检查 PVC 是否存在且处于 Bound 状态
    pub async fn check_pvc_bound(&self, namespace: &str, name: &str) -> Result<String, String> {
        use k8s_openapi::api::core::v1::PersistentVolumeClaim;

        let api: Api<PersistentVolumeClaim> = Api::namespaced(self.client.clone(), namespace);
        match api.get_opt(name).await {
            Ok(Some(pvc)) => {
                let phase = pvc
                    .status
                    .and_then(|s| s.phase)
                    .unwrap_or_else(|| "Unknown".to_string());
                if phase == "Bound" {
                    Ok(phase)
                } else {
                    Err(format!("PVC '{namespace}/{name}' 当前状态为 {phase}（期望 Bound）"))
                }
            }
            Ok(None) => Err(format!("PVC '{namespace}/{name}' 不存在")),
            Err(e) => Err(format!("查询 PVC '{namespace}/{name}' 失败: {e}")),
        }
    }

    /// 为构建创建临时 RWX PVC（支持跨节点共享工作区）
    pub async fn create_rwx_pvc(
        &self,
        namespace: &str,
        build_id: uuid::Uuid,
        name: &str,
        storage_class: Option<&str>,
        access_mode: &str,
        size: &str,
    ) -> anyhow::Result<()> {
        use k8s_openapi::api::core::v1::{
            PersistentVolumeClaim, PersistentVolumeClaimSpec, VolumeResourceRequirements,
        };

        let pvcs: Api<PersistentVolumeClaim> = Api::namespaced(self.client.clone(), namespace);
        let labels = BTreeMap::from([
            ("app.kubernetes.io/managed-by".to_string(), "sunmao".to_string()),
            ("sunmao.dev/component".to_string(), "workspace-pvc".to_string()),
            ("sunmao.dev/build-id".to_string(), build_id.to_string()),
        ]);

        let pvc = PersistentVolumeClaim {
            metadata: ObjectMeta {
                name: Some(name.to_string()),
                namespace: Some(namespace.to_string()),
                labels: Some(labels),
                ..Default::default()
            },
            spec: Some(PersistentVolumeClaimSpec {
                access_modes: Some(vec![if access_mode.trim().is_empty() {
                    "ReadWriteMany".to_string()
                } else {
                    access_mode.trim().to_string()
                }]),
                storage_class_name: storage_class
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                resources: Some(VolumeResourceRequirements {
                    requests: Some(BTreeMap::from([(
                        "storage".to_string(),
                        Quantity(if size.trim().is_empty() {
                            "10Gi".to_string()
                        } else {
                            size.trim().to_string()
                        }),
                    )])),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };

        match pvcs.create(&PostParams::default(), &pvc).await {
            Ok(_) => Ok(()),
            Err(kube::Error::Api(e)) if e.code == 409 => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// 删除指定 PVC（忽略 404）
    pub async fn delete_pvc(&self, namespace: &str, name: &str) -> anyhow::Result<()> {
        use k8s_openapi::api::core::v1::PersistentVolumeClaim;

        let pvcs: Api<PersistentVolumeClaim> = Api::namespaced(self.client.clone(), namespace);
        match pvcs.delete(name, &DeleteParams::default()).await {
            Ok(_) | Err(_) => {}
        }
        Ok(())
    }

    /// 清理超期的构建临时 PVC
    pub async fn cleanup_expired_build_pvcs(
        &self,
        namespace: &str,
        max_age_secs: u64,
    ) -> anyhow::Result<u32> {
        use k8s_openapi::api::core::v1::PersistentVolumeClaim;

        let pvcs: Api<PersistentVolumeClaim> = Api::namespaced(self.client.clone(), namespace);
        let lp = ListParams::default().labels("sunmao.dev/component=workspace-pvc");
        let list = pvcs.list(&lp).await?;
        let now = chrono::Utc::now();
        let mut deleted = 0u32;
        for pvc in list.items {
            let name = pvc.metadata.name.as_deref().unwrap_or_default();
            let created = pvc
                .metadata
                .creation_timestamp
                .as_ref()
                .map(|t| t.0)
                .unwrap_or(now);
            let age = (now - created).num_seconds().max(0) as u64;
            if age > max_age_secs {
                let _ = self.delete_pvc(namespace, name).await;
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    /// 将平台托管 Helm Chart 文件树写入临时 Opaque Secret（返回 `(secret_key, relative_path)` 映射供 KeyToPath 挂载）
    pub async fn create_chart_files_secret(
        &self,
        namespace: &str,
        build_id: uuid::Uuid,
        secret_name: &str,
        files: &BTreeMap<String, String>,
    ) -> anyhow::Result<Vec<(String, String)>> {
        let mut entries = BTreeMap::new();
        let mut items = Vec::with_capacity(files.len());
        for (idx, (rel_path, content)) in files.iter().enumerate() {
            let key = format!("f{idx}");
            entries.insert(key.clone(), content.as_bytes().to_vec());
            items.push((key, rel_path.trim().trim_start_matches('/').to_string()));
        }
        self.create_opaque_secret_for_build(namespace, secret_name, Some(build_id), entries)
            .await?;
        Ok(items)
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

/// 解析 CPU 数量为 millicores（例如 `"1500m"` -> `1500`，`"2"` -> `2000`，`"0.5"` -> `500`）
fn parse_cpu_millicores(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if let Some(m) = s.strip_suffix('m') {
        return m.trim().parse::<u64>().ok();
    }
    let cores = s.parse::<f64>().ok()?;
    if cores <= 0.0 {
        return None;
    }
    Some((cores * 1000.0).round() as u64)
}

/// 解析内存数量为 MiB（例如 `"4Gi"` -> `4096`，`"512Mi"` -> `512`，`"2G"` -> `2000`）
fn parse_memory_mib(raw: &str) -> Option<u64> {
    let s = raw.trim();
    let (num_str, factor_mib): (&str, f64) = if let Some(n) = s.strip_suffix("Gi") {
        (n, 1024.0)
    } else if let Some(n) = s.strip_suffix("Mi") {
        (n, 1.0)
    } else if let Some(n) = s.strip_suffix("Ki") {
        (n, 1.0 / 1024.0)
    } else if let Some(n) = s.strip_suffix('G') {
        (n, 1000.0)
    } else if let Some(n) = s.strip_suffix('M') {
        (n, 1.0)
    } else {
        return None;
    };
    let val = num_str.trim().parse::<f64>().ok()?;
    if val <= 0.0 {
        return None;
    }
    Some((val * factor_mib).round().max(1.0) as u64)
}

/// 根据 limits 和可选显式 requests 计算 Pod 的 `(requests_cpu, requests_memory)`。
///
/// 未显式指定 requests 时，按保守上限（CPU <= 500m、内存 <= 1024Mi）且绝不超过 limits 生成，
/// 避免高配构建 Pod 因 Guaranteed QoS 在高分配率节点上长期 `Pending`。
pub fn resolve_pod_requests(
    limit_cpu: &str,
    limit_memory: &str,
    req_cpu: Option<&str>,
    req_memory: Option<&str>,
) -> (String, String) {
    let cpu = match req_cpu.map(str::trim).filter(|s| !s.is_empty()) {
        Some(explicit) => explicit.to_string(),
        None => match parse_cpu_millicores(limit_cpu) {
            Some(limit_m) => format!("{}m", limit_m.min(500).max(100)),
            None => limit_cpu.to_string(),
        },
    };
    let memory = match req_memory.map(str::trim).filter(|s| !s.is_empty()) {
        Some(explicit) => explicit.to_string(),
        None => match parse_memory_mib(limit_memory) {
            Some(limit_mi) => format!("{}Mi", limit_mi.min(1024).max(128)),
            None => limit_memory.to_string(),
        },
    };
    (cpu, memory)
}

/// 构建 Kaniko Pod 定义（带 git clone initContainer 或共享工作区挂载）
pub fn build_kaniko_pod(
    name: &str,
    namespace: &str,
    kaniko_image: &str,
    args: Vec<String>,
    cpu: &str,
    memory: &str,
    requests_cpu: Option<&str>,
    requests_memory: Option<&str>,
    image_pull_secret: Option<&str>,
    git_repo: Option<&str>,
    git_branch: Option<&str>,
    git_image: Option<&str>,
    docker_config_secret: Option<&str>,
    workspace_host_path: Option<&str>,
    node_name: Option<&str>,
) -> Pod {
    let (req_cpu, req_mem) = resolve_pod_requests(cpu, memory, requests_cpu, requests_memory);
    let mut resources_map = BTreeMap::new();
    resources_map.insert("cpu".to_string(), Quantity(req_cpu));
    resources_map.insert("memory".to_string(), Quantity(req_mem));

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

/// Kubernetes Shell Pod 只读凭证文件挂载描述
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KubeCredFileMount {
    pub secret_key: String,
    pub mount_path: String,
}

/// 构建 Shell 执行 Pod
///
/// 在指定镜像中通过 `/bin/sh -c` 执行脚本；若指定 workspace_host_path，
/// 则挂载该宿主目录到 /workspace 并作为工作目录，实现产物跨步骤流转；
/// 若指定 kubeconfig_secret_name，则只读挂载到 `/var/run/sunmao-shell`（0400）并注入 `KUBECONFIG`；
/// 若指定 env_secret_name / cred_files_secret_name，则通过 `envFrom.secretRef` 和 `0400` 只读卷挂载注入凭证。
pub fn build_shell_pod(
    name: &str,
    namespace: &str,
    image: &str,
    script: &str,
    cpu: &str,
    memory: &str,
    requests_cpu: Option<&str>,
    requests_memory: Option<&str>,
    workspace_host_path: Option<&str>,
    kubeconfig_secret_name: Option<&str>,
    image_pull_secret: Option<&str>,
    node_name: Option<&str>,
    env_secret_name: Option<&str>,
    extra_env: &[(String, String)],
    cred_files_secret_name: Option<&str>,
    cred_file_mounts: &[KubeCredFileMount],
) -> Pod {
    use k8s_openapi::api::core::v1::{
        EnvFromSource, EnvVar, SecretEnvSource, SecretVolumeSource, Volume, VolumeMount,
    };

    let (req_cpu, req_mem) = resolve_pod_requests(cpu, memory, requests_cpu, requests_memory);
    let mut requests = BTreeMap::new();
    requests.insert("cpu".to_string(), Quantity(req_cpu));
    requests.insert("memory".to_string(), Quantity(req_mem));
    let mut limits = BTreeMap::new();
    limits.insert("cpu".to_string(), Quantity(cpu.to_string()));
    limits.insert("memory".to_string(), Quantity(memory.to_string()));

    let mut volume_mounts = vec![];
    let mut volumes = vec![];
    let mut env_vars = vec![];
    let mut env_from = vec![];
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

    if let Some(sec_name) = kubeconfig_secret_name {
        volume_mounts.push(VolumeMount {
            name: "shell-kubeconfig".to_string(),
            mount_path: "/var/run/sunmao-shell".to_string(),
            read_only: Some(true),
            ..Default::default()
        });
        volumes.push(Volume {
            name: "shell-kubeconfig".to_string(),
            secret: Some(SecretVolumeSource {
                secret_name: Some(sec_name.to_string()),
                default_mode: Some(0o400),
                ..Default::default()
            }),
            ..Default::default()
        });
        env_vars.push(EnvVar {
            name: "KUBECONFIG".to_string(),
            value: Some("/var/run/sunmao-shell/kubeconfig".to_string()),
            ..Default::default()
        });
    }

    if let Some(env_sec) = env_secret_name {
        env_from.push(EnvFromSource {
            secret_ref: Some(SecretEnvSource {
                name: env_sec.to_string(),
                optional: Some(false),
            }),
            ..Default::default()
        });
    }

    for (k, v) in extra_env {
        env_vars.push(EnvVar {
            name: k.clone(),
            value: Some(v.clone()),
            ..Default::default()
        });
    }

    if let Some(files_sec) = cred_files_secret_name {
        if !cred_file_mounts.is_empty() {
            volumes.push(Volume {
                name: "shell-cred-files".to_string(),
                secret: Some(SecretVolumeSource {
                    secret_name: Some(files_sec.to_string()),
                    default_mode: Some(0o400),
                    ..Default::default()
                }),
                ..Default::default()
            });
            for fm in cred_file_mounts {
                volume_mounts.push(VolumeMount {
                    name: "shell-cred-files".to_string(),
                    mount_path: fm.mount_path.clone(),
                    sub_path: Some(fm.secret_key.clone()),
                    read_only: Some(true),
                    ..Default::default()
                });
            }
        }
    }

    let container = Container {
        name: "shell".to_string(),
        image: Some(image.to_string()),
        command: Some(vec!["/bin/sh".to_string(), "-c".to_string()]),
        args: Some(vec![script.to_string()]),
        working_dir,
        env: if env_vars.is_empty() { None } else { Some(env_vars) },
        env_from: if env_from.is_empty() { None } else { Some(env_from) },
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
            automount_service_account_token: Some(kubeconfig_secret_name.is_none()),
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

/// 为临时 Pod 附加 `sunmao.dev/build-id` 标签，便于服务重启后精准清理孤儿资源
pub fn attach_build_id_label(pod: &mut Pod, build_id: uuid::Uuid) {
    let labels = pod.metadata.labels.get_or_insert_with(BTreeMap::new);
    labels.insert("sunmao.dev/build-id".to_string(), build_id.to_string());
}

/// 将平台托管 Helm Chart Secret 挂载到 `/var/run/sunmao-chart`（按相对路径还原目录结构，彻底解除对 hostPath 的依赖）
pub fn apply_chart_secret_to_pod(
    pod: &mut Pod,
    secret_name: &str,
    items: &[(String, String)],
) {
    use k8s_openapi::api::core::v1::{KeyToPath, SecretVolumeSource, Volume, VolumeMount};

    let Some(spec) = pod.spec.as_mut() else {
        return;
    };
    let key_items: Vec<KeyToPath> = items
        .iter()
        .map(|(k, p)| KeyToPath {
            key: k.clone(),
            path: p.clone(),
            ..Default::default()
        })
        .collect();

    let vols = spec.volumes.get_or_insert_with(Vec::new);
    vols.push(Volume {
        name: "sunmao-chart".to_string(),
        secret: Some(SecretVolumeSource {
            secret_name: Some(secret_name.to_string()),
            items: Some(key_items),
            default_mode: Some(0o444),
            ..Default::default()
        }),
        ..Default::default()
    });

    if let Some(main) = spec.containers.first_mut() {
        let mounts = main.volume_mounts.get_or_insert_with(Vec::new);
        mounts.push(VolumeMount {
            name: "sunmao-chart".to_string(),
            mount_path: "/var/run/sunmao-chart".to_string(),
            read_only: Some(true),
            ..Default::default()
        });
    }
}

/// 为 Pod 挂载统一的工作区后端（HostPath / RWX PVC / S3-MinIO ObjectStore Sync InitContainer）
pub fn apply_workspace_mount_to_pod(
    pod: &mut Pod,
    mount: &crate::workspace::KubeWorkspaceMount,
) {
    use k8s_openapi::api::core::v1::{
        EmptyDirVolumeSource, PersistentVolumeClaimVolumeSource, SecretVolumeSource, Volume,
        VolumeMount,
    };

    let Some(spec) = pod.spec.as_mut() else {
        return;
    };
    let vols = spec.volumes.get_or_insert_with(Vec::new);
    vols.retain(|v| v.name != "workspace" && v.name != "workspace-sync-sec");

    let mut sub_path: Option<String> = None;
    match mount {
        crate::workspace::KubeWorkspaceMount::HostPath { host_path, node_name } => {
            vols.push(Volume {
                name: "workspace".to_string(),
                host_path: Some(k8s_openapi::api::core::v1::HostPathVolumeSource {
                    path: host_path.clone(),
                    type_: Some("DirectoryOrCreate".to_string()),
                }),
                ..Default::default()
            });
            spec.node_name = node_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        crate::workspace::KubeWorkspaceMount::Pvc { claim_name, sub_path: sp } => {
            sub_path = sp.clone();
            vols.push(Volume {
                name: "workspace".to_string(),
                persistent_volume_claim: Some(PersistentVolumeClaimVolumeSource {
                    claim_name: claim_name.clone(),
                    read_only: Some(false),
                }),
                ..Default::default()
            });
            spec.node_name = None;
        }
        crate::workspace::KubeWorkspaceMount::ObjectStoreInit {
            sync_image,
            tls_verify,
            ca_cert,
            secret_name,
            ..
        } => {
            vols.push(Volume {
                name: "workspace".to_string(),
                empty_dir: Some(EmptyDirVolumeSource::default()),
                ..Default::default()
            });
            vols.push(Volume {
                name: "workspace-sync-sec".to_string(),
                secret: Some(SecretVolumeSource {
                    secret_name: Some(secret_name.clone()),
                    default_mode: Some(0o400),
                    ..Default::default()
                }),
                ..Default::default()
            });
            spec.node_name = None;

            let tls_flag = if !tls_verify {
                "--no-check-certificate "
            } else if ca_cert.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()) {
                "--ca-certificate=/var/run/sunmao-sync/ca.crt "
            } else {
                ""
            };
            let script = format!(
                "set -e; URL=$(cat /var/run/sunmao-sync/url); mkdir -p /workspace; \
                 if command -v curl >/dev/null 2>&1; then \
                   curl -fsSL {} \"$URL\" | tar -xf - -C /workspace; \
                 else \
                   wget -qO- {} \"$URL\" | tar -xf - -C /workspace; \
                 fi",
                if !tls_verify { "-k" } else if ca_cert.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()) { "--cacert /var/run/sunmao-sync/ca.crt" } else { "" },
                tls_flag,
            );
            let init = Container {
                name: "workspace-sync".to_string(),
                image: Some(sync_image.clone()),
                command: Some(vec!["/bin/sh".to_string(), "-c".to_string()]),
                args: Some(vec![script]),
                volume_mounts: Some(vec![
                    VolumeMount {
                        name: "workspace".to_string(),
                        mount_path: "/workspace".to_string(),
                        ..Default::default()
                    },
                    VolumeMount {
                        name: "workspace-sync-sec".to_string(),
                        mount_path: "/var/run/sunmao-sync".to_string(),
                        read_only: Some(true),
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            };
            spec.init_containers
                .get_or_insert_with(Vec::new)
                .insert(0, init);
        }
    }

    if let Some(main) = spec.containers.first_mut() {
        let mounts = main.volume_mounts.get_or_insert_with(Vec::new);
        mounts.retain(|m| m.name != "workspace");
        mounts.push(VolumeMount {
            name: "workspace".to_string(),
            mount_path: "/workspace".to_string(),
            sub_path,
            ..Default::default()
        });
        main.working_dir = Some("/workspace".to_string());
    }
}

/// 判断托管 Pod/Secret 是否属于指定终态构建集合（优先标签精确匹配，其次短前缀兜底）
pub fn resource_matches_build_ids(
    name: &str,
    labels: Option<&BTreeMap<String, String>>,
    build_ids: &[uuid::Uuid],
) -> bool {
    if build_ids.is_empty() {
        return false;
    }
    if let Some(label_bid) = labels.and_then(|m| m.get("sunmao.dev/build-id")) {
        return build_ids.iter().any(|bid| bid.to_string() == *label_bid);
    }
    build_ids.iter().any(|bid| {
        let full = bid.to_string();
        let short8 = &full[..8];
        name.contains(&format!("-{short8}-"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_build_id_label_and_resource_matching() {
        let b1 = uuid::Uuid::new_v4();
        let b2 = uuid::Uuid::new_v4();
        let mut pod = build_shell_pod(
            "shell-test",
            "sunmao",
            "alpine:3.19",
            "echo hi",
            "1",
            "2Gi",
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            &[],
            None,
            &[],
        );
        attach_build_id_label(&mut pod, b1);
        assert!(resource_matches_build_ids(
            "unrelated-name",
            pod.metadata.labels.as_ref(),
            &[b1]
        ));
        assert!(!resource_matches_build_ids(
            "unrelated-name",
            pod.metadata.labels.as_ref(),
            &[b2]
        ));
        // 无标签旧资源通过 8 位短前缀回退匹配
        let short1 = &b1.to_string()[..8];
        assert!(resource_matches_build_ids(
            &format!("helm-sec-{short1}-abc123"),
            None,
            &[b1]
        ));
        assert!(!resource_matches_build_ids("helm-sec-deadbeef-abc123", None, &[b1]));
    }

    #[test]
    fn resolve_pod_requests_splits_high_limits_and_respects_explicit_values() {
        assert_eq!(
            resolve_pod_requests("4", "8Gi", None, None),
            ("500m".to_string(), "1024Mi".to_string())
        );
        assert_eq!(
            resolve_pod_requests("1500m", "4Gi", None, None),
            ("500m".to_string(), "1024Mi".to_string())
        );
        assert_eq!(
            resolve_pod_requests("250m", "512Mi", None, None),
            ("250m".to_string(), "512Mi".to_string())
        );
        assert_eq!(
            resolve_pod_requests("4", "8Gi", Some("1"), Some("2Gi")),
            ("1".to_string(), "2Gi".to_string())
        );
    }

    #[test]
    fn build_kaniko_pod_sets_split_requests_and_limits() {
        let pod = build_kaniko_pod(
            "kaniko-test",
            "sunmao",
            "kaniko:v1",
            vec![],
            "4",
            "8Gi",
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let res = pod.spec.unwrap().containers[0].resources.clone().unwrap();
        assert_eq!(res.requests.as_ref().unwrap()["cpu"].0, "500m");
        assert_eq!(res.requests.as_ref().unwrap()["memory"].0, "1024Mi");
        assert_eq!(res.limits.as_ref().unwrap()["cpu"].0, "4");
        assert_eq!(res.limits.as_ref().unwrap()["memory"].0, "8Gi");
    }

    #[test]
    fn build_shell_pod_mounts_kubeconfig_secret_and_disables_sa_token() {
        let pod = build_shell_pod(
            "shell-test",
            "sunmao",
            "alpine:3.19",
            "kubectl get pods",
            "1",
            "2Gi",
            None,
            None,
            None,
            Some("shell-sec-1234"),
            None,
            None,
            Some("shell-env-1234"),
            &[("CERT_PATH".into(), "/var/run/secrets/cert.pem".into())],
            Some("shell-files-1234"),
            &[KubeCredFileMount {
                secret_key: "f0".into(),
                mount_path: "/var/run/secrets/cert.pem".into(),
            }],
        );
        let spec = pod.spec.unwrap();
        assert_eq!(spec.automount_service_account_token, Some(false));
        let env = spec.containers[0].env.as_ref().unwrap();
        assert!(env.iter().any(|e| e.name == "KUBECONFIG" && e.value.as_deref() == Some("/var/run/sunmao-shell/kubeconfig")));
        assert!(env.iter().any(|e| e.name == "CERT_PATH" && e.value.as_deref() == Some("/var/run/secrets/cert.pem")));
        let env_from = spec.containers[0].env_from.as_ref().unwrap();
        assert_eq!(env_from[0].secret_ref.as_ref().unwrap().name, "shell-env-1234");
        let mounts = spec.containers[0].volume_mounts.as_ref().unwrap();
        assert!(mounts.iter().any(|m| m.mount_path == "/var/run/sunmao-shell" && m.read_only == Some(true)));
        assert!(mounts.iter().any(|m| m.mount_path == "/var/run/secrets/cert.pem" && m.sub_path.as_deref() == Some("f0") && m.read_only == Some(true)));
    }
}
