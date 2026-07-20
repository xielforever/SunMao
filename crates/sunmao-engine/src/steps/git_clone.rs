//! Git Clone 步骤
//!
//! 克隆 Git 仓库到工作目录。
//! 优先使用 shell git 命令（避免 libgit2 OpenSSL 链接问题）。

use crate::log_capture::LogCapture;
use tokio::process::Command;

/// 执行 Git Clone
///
/// 使用 shell git 命令克隆仓库。
pub async fn execute(
    url: &str,
    branch: Option<&str>,
    target_dir: &str,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let branch = branch.unwrap_or("master");

    log.append(&format!("[git_clone] Cloning {} (branch: {})\n", url, branch));
    log.append(&format!("[git_clone] Target: {}\n", target_dir));

    // 创建目标目录
    tokio::fs::create_dir_all(target_dir).await?;

    // 执行 git clone
    let output = Command::new("git")
        .args([
            "clone",
            "--depth", "1",
            "--branch", branch,
            "--single-branch",
            url,
            target_dir,
        ])
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to execute git: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !stdout.is_empty() {
        log.append(&stdout);
    }
    if !stderr.is_empty() {
        log.append(&stderr);
    }

    if !output.status.success() {
        return Err(anyhow::anyhow!(
            "git clone failed (exit code: {:?}): {}",
            output.status.code(),
            stderr
        ));
    }

    // 获取 commit SHA
    let sha_output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(target_dir)
        .output()
        .await;

    if let Ok(sha) = sha_output {
        if sha.status.success() {
            let commit_sha = String::from_utf8_lossy(&sha.stdout).trim().to_string();
            log.append(&format!("[git_clone] Commit: {}\n", commit_sha));
        }
    }

    log.append("[git_clone] Clone completed successfully.\n");
    Ok(())
}
