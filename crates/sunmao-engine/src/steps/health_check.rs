//! 健康检查步骤
//!
//! 验证部署后的服务可用性：Pod Ready + HTTP 探活。

use crate::clients::kubernetes::KubeClient;
use crate::log_capture::LogCapture;
use tracing::debug;

/// 执行健康检查
///
/// 1. 等待 Deployment 所有 Pod Ready
/// 2. 如果配置了 http_url，进行 HTTP 探活
pub async fn execute(
    kube: &KubeClient,
    namespace: &str,
    deployment: &str,
    http_url: Option<&str>,
    timeout_secs: u64,
    poll_interval_secs: u64,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    log.append(&format!(
        "[health_check] Checking deployment {}/{} (timeout: {}s)\n",
        namespace, deployment, timeout_secs
    ));

    // 1. 等待 Deployment Ready
    log.append("[health_check] Waiting for deployment to be ready...\n");
    kube.wait_deployment_ready(namespace, deployment, timeout_secs)
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "Health check failed: deployment {}/{} not ready: {}",
                namespace, deployment, e
            )
        })?;

    log.append("[health_check] Deployment is ready.\n");

    // 2. HTTP 探活（如果配置了）
    if let Some(url) = http_url {
        log.append(&format!("[health_check] HTTP probe: {}\n", url));

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()?;

        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(timeout_secs);
        let poll_interval = tokio::time::Duration::from_secs(poll_interval_secs);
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
