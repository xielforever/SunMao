//! Kaniko 镜像构建步骤
//!
//! 创建 Kaniko Pod 执行 daemonless 镜像构建并推送到 SWR。
//! 降级路径：Kaniko → Buildah → 远程 Docker (bollard)

use crate::clients::kubernetes::{build_kaniko_pod, KubeClient, PodPhase};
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
    /// 超时秒数
    pub timeout_secs: u64,
    /// Git 分支
    pub branch: String,
    /// SWR 认证 Secret 名称
    pub swr_secret_name: Option<String>,
    /// Git 仓库 URL（用于 initContainer clone）
    pub git_repo: Option<String>,
    /// Git 镜像（用于 initContainer）
    pub git_image: Option<String>,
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
    let pod_name = format!("kaniko-{}", &params.build_id.to_string()[..8]);

    log.append(&format!("[kaniko] Creating build pod: {}\n", pod_name));
    log.append(&format!("[kaniko] Destination: {}\n", params.destination));
    log.append(&format!("[kaniko] Dockerfile: {}\n", params.dockerfile));

    // Determine context: use dir:///workspace if git_repo is specified
    let context = if params.git_repo.is_some() {
        log.append(&format!("[kaniko] Git repo: {}\n", params.git_repo.as_ref().unwrap()));
        "dir:///workspace".to_string()
    } else {
        log.append(&format!("[kaniko] Context: {}\n", params.context));
        params.context.clone()
    };

    // 构建 Kaniko 参数
    let args = vec![
        format!("--dockerfile={}", params.dockerfile),
        format!("--destination={}", params.destination),
        format!("--context={}", context),
        "--cache=true".to_string(),
        format!("--cache-repo={}/cache", 
            params.destination.rsplit_once('/').map(|(r, _)| r).unwrap_or(&params.destination)
        ),
        "--verbosity=info".to_string(),
    ];

    // 创建 Pod
    let pod = build_kaniko_pod(
        &pod_name,
        &params.namespace,
        &params.kaniko_image,
        args,
        &params.cpu,
        &params.memory,
        params.swr_secret_name.as_deref(),
        params.git_repo.as_deref(),
        Some(&params.branch),
        params.git_image.as_deref(),
        params.swr_secret_name.as_deref(),
    );

    kube.create_pod(&params.namespace, &pod).await.map_err(|e| {
        anyhow::anyhow!("Failed to create Kaniko pod: {}", e)
    })?;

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

    // 清理 Pod
    if let Err(e) = kube.delete_pod(&params.namespace, &pod_name).await {
        warn!("Failed to cleanup kaniko pod {}: {}", pod_name, e);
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

/// 生成 SWR Docker Config JSON
///
/// 用于创建 K8s docker-registry Secret
pub fn generate_swr_docker_config(
    registry: &str,
    username: &str,
    password: &str,
) -> String {
    use base64::Engine as _;
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", username, password));
    serde_json::json!({
        "auths": {
            registry: {
                "username": username,
                "password": password,
                "auth": auth
            }
        }
    })
    .to_string()
}
