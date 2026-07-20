//! Kaniko 镜像构建步骤
//!
//! 创建 Kaniko Pod 执行 daemonless 镜像构建并推送到 SWR。
//! 降级路径：Kaniko → Buildah → 远程 Docker (bollard)

use crate::clients::kubernetes::{build_kaniko_pod, KubeClient, PodPhase};
use crate::log_capture::LogCapture;
use tracing::warn;
use uuid::Uuid;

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
/// 5. 清理 Pod
pub async fn execute(
    kube: &KubeClient,
    params: &KanikoBuildParams,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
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

    // 清理 Pod
    if let Err(e) = kube.delete_pod(&params.namespace, &pod_name).await {
        warn!("Failed to cleanup kaniko pod {}: {}", pod_name, e);
    }

    // 检查结果
    match phase {
        Ok(PodPhase::Succeeded) => {
            log.append("[kaniko] Build completed successfully!\n");
            Ok(())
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

/// 生成 SWR Docker Config JSON
///
/// 用于创建 K8s docker-registry Secret
pub fn generate_swr_docker_config(
    registry: &str,
    username: &str,
    password: &str,
) -> String {
    let auth = base64_encode(&format!("{}:{}", username, password));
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

/// 简单 base64 编码
fn base64_encode(input: &str) -> String {
    use std::fmt::Write;
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = input.as_bytes();
    let mut result = String::with_capacity((bytes.len() + 2) / 3 * 4);

    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };

        let triple = (b0 << 16) | (b1 << 8) | b2;

        let _ = write!(result, "{}", CHARS[((triple >> 18) & 0x3F) as usize] as char);
        let _ = write!(result, "{}", CHARS[((triple >> 12) & 0x3F) as usize] as char);

        if chunk.len() > 1 {
            let _ = write!(result, "{}", CHARS[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            result.push('=');
        }

        if chunk.len() > 2 {
            let _ = write!(result, "{}", CHARS[(triple & 0x3F) as usize] as char);
        } else {
            result.push('=');
        }
    }

    result
}
