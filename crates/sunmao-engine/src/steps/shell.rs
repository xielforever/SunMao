//! Shell 步骤
//!
//! 在 K8s Pod 内执行 shell 脚本（隔离、受 RBAC 约束），严禁在 server 宿主执行。

use crate::clients::kubernetes::{build_shell_pod, KubeClient, PodPhase};
use crate::log_capture::LogCapture;
use tracing::warn;
use uuid::Uuid;

/// Shell 执行参数
pub struct ShellParams {
    pub build_id: Uuid,
    pub script: String,
    pub image: String,
    pub namespace: String,
    pub cpu: String,
    pub memory: String,
    pub timeout_secs: u64,
    /// 若为 Some，则挂载该宿主目录到 /workspace（产物流转）
    pub workspace_host_path: Option<String>,
    /// 私有镜像仓库的拉取 Secret。空则不挂载。
    pub image_pull_secret: Option<String>,
    /// 指定调度节点名（确保与共享工作区 Pod 同节点）
    pub node_name: Option<String>,
}

/// 执行 shell 脚本步骤
pub async fn execute(
    kube: &KubeClient,
    params: &ShellParams,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let pod_name = format!("shell-{}-{}", &params.build_id.to_string()[..8], rand_suffix());

    log.append(&format!("[shell] Creating pod: {} (image: {})\n", pod_name, params.image));

    let pod = build_shell_pod(
        &pod_name,
        &params.namespace,
        &params.image,
        &params.script,
        &params.cpu,
        &params.memory,
        params.workspace_host_path.as_deref(),
        params.image_pull_secret.as_deref(),
        params.node_name.as_deref(),
    );

    kube.create_pod(&params.namespace, &pod)
        .await
        .map_err(|e| anyhow::anyhow!("Failed to create shell pod: {}", e))?;

    log.append("[shell] Pod created, waiting for script to complete...\n");

    let phase = kube
        .wait_pod_completion(&params.namespace, &pod_name, params.timeout_secs)
        .await;

    match kube.get_pod_logs(&params.namespace, &pod_name).await {
        Ok(logs) => {
            log.append("--- Shell Output ---\n");
            log.append(&logs);
            log.append("--- End Shell Output ---\n");
        }
        Err(e) => {
            warn!("Failed to get shell pod logs: {}", e);
            log.append(&format!("[shell] Warning: could not retrieve logs: {}\n", e));
        }
    }

    if let Err(e) = kube.delete_pod(&params.namespace, &pod_name).await {
        warn!("Failed to cleanup shell pod {}: {}", pod_name, e);
    }

    match phase {
        Ok(PodPhase::Succeeded) => {
            log.append("[shell] Script completed successfully!\n");
            Ok(())
        }
        Ok(PodPhase::Failed { reason, message }) => {
            log.append(&format!("[shell] Script FAILED: {} - {}\n", reason, message));
            Err(anyhow::anyhow!("shell script failed: {} - {}", reason, message))
        }
        Err(e) => {
            log.append(&format!("[shell] Error: {}\n", e));
            Err(e)
        }
    }
}

/// 生成短随机后缀（避免同一 build 多个 shell 步骤 Pod 名冲突）
fn rand_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{:06x}", nanos & 0xffffff)
}
