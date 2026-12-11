//! Shell 步骤
//!
//! 在 K8s Pod 内执行 shell 脚本（隔离、受 RBAC 约束），严禁无意暴露明文凭据。
//! 敏感环境变量通过临时 Secret 的 `envFrom.secretRef` 注入，文件型凭据以 `0400` 只读卷挂载，
//! 执行完成后无条件清理全部临时 Secret。

use crate::clients::kubernetes::{
    apply_workspace_mount_to_pod, attach_build_id_label, build_shell_pod, KubeClient,
    KubeCredFileMount, PodPhase,
};
use crate::log_capture::LogCapture;
use crate::steps::helm_deploy::{collect_kubeconfig_secrets, redact_secrets};
use std::collections::BTreeMap;
use tracing::warn;
use uuid::Uuid;

/// Shell 步骤待挂载的只读凭证文件
#[derive(Debug, Clone)]
pub struct ShellMountedFile {
    /// Secret 内的唯一键名（仅含 `[a-zA-Z0-9._-]`）
    pub key: String,
    /// 容器内挂载绝对路径
    pub mount_path: String,
    /// 文件二进制内容
    pub content: Vec<u8>,
    /// 若设置，则将该容器内路径写入此环境变量
    pub env_var: Option<String>,
}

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
    /// 统一工作区挂载后端（优先级高于 workspace_host_path）
    pub workspace_mount: Option<crate::workspace::KubeWorkspaceMount>,
    /// 若为 Some，则通过临时 Secret 只读挂载到 `/var/run/sunmao-shell/kubeconfig` 并注入 `KUBECONFIG`
    pub kubeconfig: Option<String>,
    /// 私有镜像仓库的拉取 Secret。空则不挂载。
    pub image_pull_secret: Option<String>,
    /// 指定调度节点名（确保与共享工作区 Pod 同节点）
    pub node_name: Option<String>,
    /// 非敏感步骤环境变量（通过 Pod env 直接注入）
    pub plain_env: BTreeMap<String, String>,
    /// 敏感环境变量（通过临时 K8s Secret envFrom.secretRef 注入，不在 Pod manifest 留明文）
    pub secret_env: BTreeMap<String, String>,
    /// 敏感文件（通过临时 K8s Secret 0400 只读卷挂载）
    pub mounted_files: Vec<ShellMountedFile>,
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

    let mut temp_secrets: Vec<String> = Vec::new();
    let mut redaction_targets: Vec<String> = Vec::new();

    for v in params.secret_env.values() {
        if v.len() >= 4 {
            redaction_targets.push(v.clone());
        }
    }
    for mf in &params.mounted_files {
        if let Ok(txt) = std::str::from_utf8(&mf.content) {
            if txt.len() >= 6 {
                redaction_targets.push(txt.to_string());
            }
        }
    }

    // 1. kubeconfig 临时只读 Secret
    let temp_kc_secret = if let Some(kc) = params
        .kubeconfig
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        redaction_targets.extend(collect_kubeconfig_secrets(kc));
        let sec_name = format!("shell-sec-{}-{}", short_id, suffix);
        let mut data = BTreeMap::new();
        data.insert("kubeconfig".to_string(), kc.as_bytes().to_vec());
        if let Err(e) = kube
            .create_opaque_secret_for_build(&params.namespace, &sec_name, Some(params.build_id), data)
            .await
        {
            cleanup_secrets(kube, &params.namespace, &temp_secrets).await;
            return Err(anyhow::anyhow!("Failed to create temporary shell kubeconfig secret: {}", e));
        }
        temp_secrets.push(sec_name.clone());
        log.append(&format!(
            "[shell] Mounted temporary kubeconfig secret ({}) at /var/run/sunmao-shell/kubeconfig\n",
            sec_name
        ));
        Some(sec_name)
    } else {
        None
    };

    // 2. 敏感环境变量临时 Secret (envFrom.secretRef)
    let temp_env_secret = if !params.secret_env.is_empty() {
        let sec_name = format!("shell-env-{}-{}", short_id, suffix);
        let mut data = BTreeMap::new();
        for (k, v) in &params.secret_env {
            data.insert(k.clone(), v.as_bytes().to_vec());
        }
        if let Err(e) = kube
            .create_opaque_secret_for_build(&params.namespace, &sec_name, Some(params.build_id), data)
            .await
        {
            cleanup_secrets(kube, &params.namespace, &temp_secrets).await;
            return Err(anyhow::anyhow!("Failed to create temporary shell env secret: {}", e));
        }
        temp_secrets.push(sec_name.clone());
        log.append(&format!(
            "[shell] Injected {} secret env var(s) via temporary secret ({})\n",
            params.secret_env.len(),
            sec_name
        ));
        Some(sec_name)
    } else {
        None
    };

    // 3. 敏感文件临时 Secret (0400 read-only volumes)
    let mut extra_env: Vec<(String, String)> = params
        .plain_env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut cred_file_mounts: Vec<KubeCredFileMount> = Vec::new();
    let temp_files_secret = if !params.mounted_files.is_empty() {
        let sec_name = format!("shell-files-{}-{}", short_id, suffix);
        let mut data = BTreeMap::new();
        for mf in &params.mounted_files {
            data.insert(mf.key.clone(), mf.content.clone());
            cred_file_mounts.push(KubeCredFileMount {
                secret_key: mf.key.clone(),
                mount_path: mf.mount_path.clone(),
            });
            if let Some(ref ev) = mf.env_var {
                extra_env.push((ev.clone(), mf.mount_path.clone()));
            }
        }
        if let Err(e) = kube
            .create_opaque_secret_for_build(&params.namespace, &sec_name, Some(params.build_id), data)
            .await
        {
            cleanup_secrets(kube, &params.namespace, &temp_secrets).await;
            return Err(anyhow::anyhow!("Failed to create temporary shell credential files secret: {}", e));
        }
        temp_secrets.push(sec_name.clone());
        log.append(&format!(
            "[shell] Mounted {} credential file(s) (0400 ro) via temporary secret ({})\n",
            params.mounted_files.len(),
            sec_name
        ));
        Some(sec_name)
    } else {
        None
    };

    if let Some(crate::workspace::KubeWorkspaceMount::ObjectStoreInit {
        presigned_url,
        ca_cert,
        secret_name: sname,
        ..
    }) = &params.workspace_mount
    {
        let mut data = BTreeMap::from([("url".to_string(), presigned_url.as_bytes().to_vec())]);
        if let Some(ca) = ca_cert.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            data.insert("ca.crt".to_string(), ca.as_bytes().to_vec());
        }
        if let Err(e) = kube
            .create_opaque_secret_for_build(&params.namespace, sname, Some(params.build_id), data)
            .await
        {
            cleanup_secrets(kube, &params.namespace, &temp_secrets).await;
            return Err(anyhow::anyhow!("Failed to create temporary shell workspace sync secret: {}", e));
        }
        temp_secrets.push(sname.clone());
    }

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
        if params.workspace_mount.is_some() {
            None
        } else {
            params.workspace_host_path.as_deref()
        },
        temp_kc_secret.as_deref(),
        params.image_pull_secret.as_deref(),
        params.node_name.as_deref(),
        temp_env_secret.as_deref(),
        &extra_env,
        temp_files_secret.as_deref(),
        &cred_file_mounts,
    );
    if let Some(ref wm) = params.workspace_mount {
        apply_workspace_mount_to_pod(&mut pod, wm);
    }
    attach_build_id_label(&mut pod, params.build_id);

    let create_res = kube
        .create_pod(&params.namespace, &pod)
        .await
        .map_err(|e| anyhow::anyhow!("Failed to create shell pod: {}", e));

    if let Err(err) = create_res {
        cleanup_secrets(kube, &params.namespace, &temp_secrets).await;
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
    cleanup_secrets(kube, &params.namespace, &temp_secrets).await;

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

async fn cleanup_secrets(kube: &KubeClient, namespace: &str, secrets: &[String]) {
    for sec_name in secrets {
        if let Err(e) = kube.delete_secret(namespace, sec_name).await {
            warn!("Failed to cleanup shell secret {}: {}", sec_name, e);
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
