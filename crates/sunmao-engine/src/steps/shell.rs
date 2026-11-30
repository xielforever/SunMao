//! Shell 步骤
//!
//! 在 K8s Pod 内执行 shell 脚本（隔离、受 RBAC 约束），严禁在 server 宿主执行。

use crate::clients::kubernetes::{attach_build_id_label, build_shell_pod, KubeClient, PodPhase};
use crate::log_capture::LogCapture;
use crate::steps::helm_deploy::{collect_kubeconfig_secrets, redact_secrets};
use std::collections::BTreeMap;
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
    pub requests_cpu: Option<String>,
    pub requests_memory: Option<String>,
    pub timeout_secs: u64,
    /// 若为 Some，则挂载该宿主目录到 /workspace（产物流转）
    pub workspace_host_path: Option<String>,
    /// 若为 Some，则通过临时 Secret 只读挂载到 `/var/run/sunmao-shell/kubeconfig` 并注入 `KUBECONFIG`
    pub kubeconfig: Option<String>,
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
    let suffix = rand_suffix();
    let short_id = &params.build_id.to_string()[..8];
    let pod_name = format!("shell-{}-{}", short_id, suffix);

    // 若配置了 kubeconfig，创建临时只读 Secret 供 Pod 挂载，结束后无条件清理
    let mut redaction_targets: Vec<String> = Vec::new();
    let temp_secret_name = if let Some(kc) = params
        .kubeconfig
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        redaction_targets = collect_kubeconfig_secrets(kc);
        let sec_name = format!("shell-sec-{}-{}", short_id, suffix);
        let mut data = BTreeMap::new();
        data.insert("kubeconfig".to_string(), kc.as_bytes().to_vec());
        kube.create_opaque_secret_for_build(&params.namespace, &sec_name, Some(params.build_id), data)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create temporary shell kubeconfig secret: {}", e))?;
        log.append(&format!(
            "[shell] Mounted temporary kubeconfig secret ({}) at /var/run/sunmao-shell/kubeconfig\n",
            sec_name
        ));
        Some(sec_name)
    } else {
        None
    };

    log.append(&format!("[shell] Creating pod: {} (image: {})\n", pod_name, params.image));

    let mut pod = build_shell_pod(
        &pod_name,
        &params.namespace,
        &params.image,
        &params.script,
        &params.cpu,
        &params.memory,
        params.requests_cpu.as_deref(),
        params.requests_memory.as_deref(),
        params.workspace_host_path.as_deref(),
        temp_secret_name.as_deref(),
        params.image_pull_secret.as_deref(),
        params.node_name.as_deref(),
    );
    attach_build_id_label(&mut pod, params.build_id);

    let create_res = kube
        .create_pod(&params.namespace, &pod)
        .await
        .map_err(|e| anyhow::anyhow!("Failed to create shell pod: {}", e));

    if let Err(err) = create_res {
        if let Some(sec_name) = temp_secret_name.as_deref() {
            if let Err(ce) = kube.delete_secret(&params.namespace, sec_name).await {
                warn!("Failed to cleanup shell secret {}: {}", sec_name, ce);
            }
        }
        return Err(err);
    }

    log.append("[shell] Pod created, waiting for script to complete...\n");

    let phase = kube
        .wait_pod_completion(&params.namespace, &pod_name, params.timeout_secs)
        .await;

    match kube.get_pod_logs(&params.namespace, &pod_name).await {
        Ok(logs) => {
            let safe_logs = if redaction_targets.is_empty() {
                logs
            } else {
                redact_secrets(&logs, &redaction_targets)
            };
            log.append("--- Shell Output ---\n");
            log.append(&safe_logs);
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
    if let Some(sec_name) = temp_secret_name.as_deref() {
        if let Err(e) = kube.delete_secret(&params.namespace, sec_name).await {
            warn!("Failed to cleanup shell secret {}: {}", sec_name, e);
        }
    }

    match phase {
        Ok(PodPhase::Succeeded) => {
            log.append("[shell] Script completed successfully!\n");
            Ok(())
        }
        Ok(PodPhase::Failed { reason, message }) => {
            let safe_msg = redact_secrets(&message, &redaction_targets);
            log.append(&format!("[shell] Script FAILED: {} - {}\n", reason, safe_msg));
            Err(anyhow::anyhow!("shell script failed: {} - {}", reason, safe_msg))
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
