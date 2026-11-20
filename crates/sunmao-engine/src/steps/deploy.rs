//! K8s 部署步骤
//!
//! 通过 kube-rs patch Deployment 的容器镜像实现滚动更新。
//! 支持部署失败时自动回滚到上一个镜像。

use crate::clients::kubernetes::KubeClient;
use crate::log_capture::LogCapture;
use sunmao_shared::pipeline::ImageOverride;

/// 执行部署
///
/// 逐个 patch Deployment 中的容器镜像，失败时回滚。
pub async fn execute(
    kube: &KubeClient,
    namespace: &str,
    deployment: &str,
    image_overrides: &[ImageOverride],
    timeout_secs: u64,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    log.append(&format!(
        "[deploy] Updating deployment {}/{} with {} image(s)\n",
        namespace, deployment, image_overrides.len()
    ));

    // 记录当前镜像（用于回滚）
    let previous_images = get_current_images(kube, namespace, deployment, image_overrides).await;

    for override_img in image_overrides {
        log.append(&format!(
            "[deploy]   {} -> {}\n",
            override_img.container, override_img.image
        ));

        kube.patch_deployment_image(
            namespace,
            deployment,
            &override_img.container,
            &override_img.image,
        )
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to patch container '{}' in deployment '{}/{}': {}",
                override_img.container, namespace, deployment, e
            )
        })?;
    }

    log.append("[deploy] All images patched, waiting for rollout...\n");

    // 等待 rollout 完成
    match kube.wait_deployment_ready(namespace, deployment, timeout_secs).await {
        Ok(()) => {
            log.append("[deploy] Rollout complete!\n");
            Ok(())
        }
        Err(e) => {
            log.append(&format!("[deploy] Rollout FAILED: {}\n", e));

            // 回滚到上一个镜像
            if let Some(prev) = &previous_images {
                log.append("[deploy] Initiating rollback to previous images...\n");
                for (container, image) in prev {
                    log.append(&format!("[deploy]   rollback {} -> {}\n", container, image));
                    let _ = kube
                        .patch_deployment_image(namespace, deployment, container, image)
                        .await;
                }
                log.append("[deploy] Rollback patches applied.\n");
            }

            Err(anyhow::anyhow!(
                "Deployment rollout failed for {}/{}: {}",
                namespace, deployment, e
            ))
        }
    }
}

/// 获取当前 Deployment 中相关容器的镜像（用于回滚）
async fn get_current_images(
    kube: &KubeClient,
    namespace: &str,
    deployment: &str,
    image_overrides: &[ImageOverride],
) -> Option<Vec<(String, String)>> {
    use k8s_openapi::api::apps::v1::Deployment;
    use kube::api::Api;

    let deployments: Api<Deployment> = Api::namespaced(kube.inner().clone(), namespace);
    let deploy = deployments.get(deployment).await.ok()?;
    let containers = deploy.spec?.template.spec?.containers;

    let mut result = Vec::new();
    for override_img in image_overrides {
        if let Some(c) = containers.iter().find(|c| c.name == override_img.container) {
            if let Some(image) = &c.image {
                result.push((c.name.clone(), image.clone()));
            }
        }
    }

    if result.is_empty() {
        None
    } else {
        Some(result)
    }
}
