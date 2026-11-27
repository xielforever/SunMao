//! 健康检查步骤
//!
//! 验证部署后的服务可用性：Pod Ready + HTTP 探活。

use crate::clients::kubernetes::KubeClient;
use crate::log_capture::LogCapture;
use tracing::debug;

/// 执行健康检查
///
/// 1. 若配置了 `deployment`（与 `namespace`），等待目标 Deployment 所有 Pod Ready（支持跨集群/跨命名空间 kubeconfig）
/// 2. 若配置了 `http_url`，进行 HTTP 轮询探活直至返回 2xx 或超时
pub async fn execute(
    kube: Option<&KubeClient>,
    namespace: Option<&str>,
    deployment: Option<&str>,
    http_url: Option<&str>,
    timeout_secs: u64,
    poll_interval_secs: u64,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let deploy_opt = deployment.map(str::trim).filter(|s| !s.is_empty());
    let ns_opt = namespace.map(str::trim).filter(|s| !s.is_empty());
    let url_opt = http_url.map(str::trim).filter(|s| !s.is_empty());

    if deploy_opt.is_none() && url_opt.is_none() {
        return Err(anyhow::anyhow!(
            "Health check requires either deployment (with namespace) or http_url"
        ));
    }

    // 1. 等待 Deployment Ready（可选）
    if let Some(deploy) = deploy_opt {
        let ns = ns_opt.ok_or_else(|| {
            anyhow::anyhow!("Health check specifies deployment '{deploy}' but missing namespace")
        })?;
        let client = kube.ok_or_else(|| {
            anyhow::anyhow!("Kubernetes client not available for deployment health check")
        })?;

        log.append(&format!(
            "[health_check] Checking deployment {}/{} (timeout: {}s)\n",
            ns, deploy, timeout_secs
        ));
        log.append("[health_check] Waiting for deployment to be ready...\n");
        client
            .wait_deployment_ready(ns, deploy, timeout_secs)
            .await
            .map_err(|e| {
                anyhow::anyhow!(
                    "Health check failed: deployment {}/{} not ready: {}",
                    ns, deploy, e
                )
            })?;
        log.append("[health_check] Deployment is ready.\n");
    } else {
        log.append(&format!(
            "[health_check] Pure HTTP polling mode (timeout: {}s, interval: {}s)\n",
            timeout_secs, poll_interval_secs
        ));
    }

    // 2. HTTP 探活（如果配置了）
    if let Some(url) = url_opt {
        log.append(&format!("[health_check] HTTP probe: {}\n", url));

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()?;

        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(timeout_secs);
        let poll_interval = tokio::time::Duration::from_secs(poll_interval_secs.max(1));
        let mut last_error = String::new();

        loop {
            if tokio::time::Instant::now() > deadline {
                log.append(&format!(
                    "[health_check] HTTP probe FAILED after {}s: {}\n",
                    timeout_secs, last_error
                ));
                return Err(anyhow::anyhow!(
                    "Health check HTTP probe failed for {}: {}",
                    url, last_error
                ));
            }

            match client.get(url).send().await {
                Ok(resp) if resp.status().is_success() => {
                    log.append(&format!(
                        "[health_check] HTTP probe OK (status: {})\n",
                        resp.status()
                    ));
                    break;
                }
                Ok(resp) => {
                    last_error = format!("HTTP {}", resp.status());
                    debug!(url, status = %resp.status(), "Health probe not ready");
                }
                Err(e) => {
                    last_error = e.to_string();
                    debug!(url, error = %e, "Health probe connection failed");
                }
            }

            tokio::time::sleep(poll_interval).await;
        }
    }

    log.append("[health_check] All checks passed!\n");
    Ok(())
}
