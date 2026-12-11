//! Kaniko 镜像构建步骤
//!
//! 创建 Kaniko Pod 执行 daemonless 镜像构建并推送到镜像仓库。
//! 降级路径：Kaniko → Buildah → 远程 Docker (bollard)

use crate::clients::kubernetes::{
    apply_workspace_mount_to_pod, attach_build_id_label, build_kaniko_pod, KubeClient, PodPhase,
};
use crate::log_capture::LogCapture;
use tracing::warn;
use uuid::Uuid;

/// Git 提交信息
#[derive(Debug, Clone)]
pub struct CommitInfo {
    pub sha: String,
    pub message: String,
}

/// Kaniko 构建参数
pub struct KanikoBuildParams {
    /// 构建 ID（用于生成 Pod 名称）
    pub build_id: Uuid,
    /// Dockerfile 路径
    pub dockerfile: String,
    /// 构建上下文（git URL 或目录）
    pub context: String,
    /// 目标镜像地址 (registry/org/image:tag)
    pub destination: String,
    /// Kaniko 镜像
    pub kaniko_image: String,
    /// 构建命名空间
    pub namespace: String,
    /// CPU 限制
    pub cpu: String,
    /// 内存限制
    pub memory: String,
    /// 可选显式 CPU 请求
    pub requests_cpu: Option<String>,
    /// 可选显式内存请求
    pub requests_memory: Option<String>,
    /// 超时秒数
    pub timeout_secs: u64,
    /// Git 分支
    pub branch: String,
    /// 镜像仓库认证 Secret 名称
    pub swr_secret_name: Option<String>,
    /// Git 仓库 URL（用于 initContainer clone）
    pub git_repo: Option<String>,
    /// Git 镜像（用于 initContainer）
    pub git_image: Option<String>,
    /// 共享工作区宿主机路径（无 git_repo 且启用 workspace 时挂载到 /workspace）
    pub workspace_host_path: Option<String>,
    /// 统一工作区挂载后端（优先级高于 workspace_host_path）
    pub workspace_mount: Option<crate::workspace::KubeWorkspaceMount>,
    /// 附加 Kaniko 参数（如 `--skip-tls-verify` 等）
    pub extra_args: Vec<String>,
    /// 指定调度节点名（确保与共享工作区 Pod 同节点）
    pub node_name: Option<String>,
}

/// 将相对工作区路径映射为容器内 `/workspace` 路径
fn resolve_workspace_context(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("dir://") {
        return trimmed.to_string();
    }
    let rel = trimmed.trim_start_matches("./").trim_matches('/');
    if rel.is_empty() || rel == "." {
        "dir:///workspace".to_string()
    } else {
        format!("dir:///workspace/{rel}")
    }
}

fn resolve_workspace_dockerfile(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('/') {
        return trimmed.to_string();
    }
    let rel = trimmed.trim_start_matches("./");
    format!("/workspace/{rel}")
}

/// 执行 Kaniko 构建
///
/// 1. 构建 Kaniko Pod 定义
/// 2. 创建 Pod
/// 3. 等待 Pod 完成
/// 4. 获取日志
/// 5. 提取 commit 信息
/// 6. 清理 Pod
pub async fn execute(
    kube: &KubeClient,
    params: &KanikoBuildParams,
    log: &mut LogCapture,
) -> anyhow::Result<Option<CommitInfo>> {
    let rand_suffix = &Uuid::new_v4().simple().to_string()[..6];
    let pod_name = format!("kaniko-{}-{}", &params.build_id.to_string()[..8], rand_suffix);

    log.append(&format!("[kaniko] Creating build pod: {}\n", pod_name));
    log.append(&format!("[kaniko] Destination: {}\n", params.destination));

    // Determine context & dockerfile
    let has_shared_ws = params.workspace_mount.is_some() || params.workspace_host_path.is_some();
    let (context, dockerfile) = if params.git_repo.is_some() {
        log.append(&format!("[kaniko] Git repo: {}\n", params.git_repo.as_ref().unwrap()));
        ("dir:///workspace".to_string(), params.dockerfile.clone())
    } else if has_shared_ws {
        let ctx = resolve_workspace_context(&params.context);
        let df = resolve_workspace_dockerfile(&params.dockerfile);
        log.append(&format!("[kaniko] Shared workspace context: {}\n", ctx));
        (ctx, df)
    } else {
        log.append(&format!("[kaniko] Context: {}\n", params.context));
        (params.context.clone(), params.dockerfile.clone())
    };
    log.append(&format!("[kaniko] Dockerfile: {}\n", dockerfile));

    // 构建 Kaniko 参数
    let mut args = vec![
        format!("--dockerfile={}", dockerfile),
        format!("--destination={}", params.destination),
        format!("--context={}", context),
        "--cache=true".to_string(),
        format!(
            "--cache-repo={}/cache",
            params.destination.rsplit_once('/').map(|(r, _)| r).unwrap_or(&params.destination)
        ),
        "--verbosity=info".to_string(),
    ];
    for ea in &params.extra_args {
        if !ea.trim().is_empty() {
            args.push(ea.trim().to_string());
        }
    }

    let mut sync_secret_name: Option<String> = None;
    if let Some(crate::workspace::KubeWorkspaceMount::ObjectStoreInit {
        presigned_url,
        ca_cert,
        secret_name: sname,
        ..
    }) = &params.workspace_mount
    {
        let mut entries = std::collections::BTreeMap::from([(
            "url".to_string(),
            presigned_url.as_bytes().to_vec(),
        )]);
        if let Some(ca) = ca_cert.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            entries.insert("ca.crt".to_string(), ca.as_bytes().to_vec());
        }
        kube.create_opaque_secret_for_build(&params.namespace, sname, Some(params.build_id), entries)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create kaniko workspace sync secret: {}", e))?;
        sync_secret_name = Some(sname.clone());
    }

    // 创建 Pod
    let mut pod = build_kaniko_pod(
        &pod_name,
        &params.namespace,
        &params.kaniko_image,
        args,
        &params.cpu,
        &params.memory,
        params.requests_cpu.as_deref(),
        params.requests_memory.as_deref(),
        params.swr_secret_name.as_deref(),
        params.git_repo.as_deref(),
        Some(&params.branch),
        params.git_image.as_deref(),
        params.swr_secret_name.as_deref(),
        if params.workspace_mount.is_some() {
            None
        } else {
            params.workspace_host_path.as_deref()
        },
        params.node_name.as_deref(),
    );
    if params.git_repo.is_none() {
        if let Some(ref wm) = params.workspace_mount {
            apply_workspace_mount_to_pod(&mut pod, wm);
        }
    }
    attach_build_id_label(&mut pod, params.build_id);

    if let Err(e) = kube.create_pod(&params.namespace, &pod).await {
        if let Some(ssec) = &sync_secret_name {
            let _ = kube.delete_secret(&params.namespace, ssec).await;
        }
        return Err(anyhow::anyhow!("Failed to create Kaniko pod: {}", e));
    }

    log.append("[kaniko] Pod created, waiting for build to complete...\n");

    // 等待 Pod 完成
    let phase = kube
        .wait_pod_completion(&params.namespace, &pod_name, params.timeout_secs)
        .await;

    // 获取日志（无论成功失败都获取）
    match kube.get_pod_logs(&params.namespace, &pod_name).await {
        Ok(logs) => {
            log.append("--- Kaniko Build Log ---\n");
            log.append(&logs);
            log.append("--- End Build Log ---\n");
        }
        Err(e) => {
            warn!("Failed to get kaniko pod logs: {}", e);
            log.append(&format!("[kaniko] Warning: could not retrieve build logs: {}\n", e));
        }
    }

    // 提取 git-clone initContainer 的 commit 信息
    let commit_info = if params.git_repo.is_some() {
        extract_commit_info(kube, &params.namespace, &pod_name).await
    } else {
        None
    };

    // 清理 Pod 与临时同步 Secret
    if let Err(e) = kube.delete_pod(&params.namespace, &pod_name).await {
        warn!("Failed to cleanup kaniko pod {}: {}", pod_name, e);
    }
    if let Some(ssec) = &sync_secret_name {
        if let Err(e) = kube.delete_secret(&params.namespace, ssec).await {
            warn!("Failed to cleanup kaniko workspace sync secret {}: {}", ssec, e);
        }
    }

    // 检查结果
    match phase {
        Ok(PodPhase::Succeeded) => {
            log.append("[kaniko] Build completed successfully!\n");
            Ok(commit_info)
        }
        Ok(PodPhase::Failed { reason, message }) => {
            log.append(&format!("[kaniko] Build FAILED: {} - {}\n", reason, message));
            Err(anyhow::anyhow!("Kaniko build failed: {} - {}", reason, message))
        }
        Err(e) => {
            log.append(&format!("[kaniko] Build error: {}\n", e));
            Err(e)
        }
    }
}

/// 从 git-clone initContainer 日志中提取 commit 信息
async fn extract_commit_info(kube: &KubeClient, namespace: &str, pod_name: &str) -> Option<CommitInfo> {
    let logs = kube.get_container_logs(namespace, pod_name, "git-clone").await.ok()?;

    let mut sha = None;
    let mut message = None;

    for line in logs.lines() {
        if let Some(val) = line.strip_prefix("COMMIT_SHA=") {
            sha = Some(val.trim().to_string());
        } else if let Some(val) = line.strip_prefix("COMMIT_MSG=") {
            message = Some(val.trim().to_string());
        }
    }

    match (sha, message) {
        (Some(sha), msg) => Some(CommitInfo {
            sha,
            message: msg.unwrap_or_default(),
        }),
        _ => None,
    }
}

/// 生成单仓库 Docker Config JSON（兼容旧调用方）
pub fn generate_swr_docker_config(
    registry: &str,
    username: &str,
    password: &str,
) -> String {
    generate_multi_registry_docker_config(&[(
        registry.to_string(),
        username.to_string(),
        password.to_string(),
    )])
}

/// 生成多仓库合并 Docker Config JSON（供 K8s `kubernetes.io/dockerconfigjson` Secret 与 Kaniko 使用）
pub fn generate_multi_registry_docker_config(
    entries: &[(String, String, String)],
) -> String {
    use base64::Engine as _;
    let mut auths = serde_json::Map::new();
    for (registry, username, password) in entries {
        let reg = registry.trim();
        if reg.is_empty() || username.is_empty() || password.is_empty() {
            continue;
        }
        let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", username, password));
        auths.insert(
            reg.to_string(),
            serde_json::json!({
                "username": username,
                "password": password,
                "auth": auth
            }),
        );
    }
    serde_json::json!({ "auths": auths }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_multi_registry_docker_config_merges_entries() {
        let json_str = generate_multi_registry_docker_config(&[
            ("registry.a.local".to_string(), "u1".to_string(), "p1".to_string()),
            ("registry.b.local:5000".to_string(), "u2".to_string(), "p2".to_string()),
        ]);
        let val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(val["auths"]["registry.a.local"]["username"], "u1");
        assert_eq!(val["auths"]["registry.b.local:5000"]["username"], "u2");
        assert!(val["auths"]["registry.a.local"]["auth"].as_str().unwrap().len() > 4);
    }
}
