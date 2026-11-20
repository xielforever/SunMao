//! Git Clone 步骤
//!
//! 克隆 Git 仓库到工作目录。
//! 优先使用 shell git 命令（避免 libgit2 OpenSSL 链接问题）。
//!
//! 私有仓库凭证支持：
//! - HTTPS Token：通过 `GIT_ASKPASS` 脚本注入，用户名写入 URL、口令走环境变量，
//!   **绝不把 token 拼进 URL 或写进日志**。
//! - SSH Key：私钥写入临时文件（0600），通过 `GIT_SSH_COMMAND -i` 使用。
//! 临时文件在克隆结束后尽力清理。

use crate::log_capture::LogCapture;
use std::collections::HashMap;
use tokio::process::Command;

/// Git 克隆凭证（从 credentials 表解密后构造）
#[derive(Debug, Clone, Default)]
pub struct GitCredential {
    /// 用户名（HTTPS 场景，可选；缺省用 "oauth2"）
    pub username: Option<String>,
    /// HTTPS Token 或密码
    pub token: Option<String>,
    /// SSH 私钥内容（PEM）
    pub private_key: Option<String>,
}

impl GitCredential {
    fn has_https_token(&self) -> bool {
        self.token.as_deref().map(|t| !t.is_empty()).unwrap_or(false)
    }
    fn has_ssh_key(&self) -> bool {
        self.private_key.as_deref().map(|k| !k.is_empty()).unwrap_or(false)
    }
}

/// 临时凭证文件守卫：Drop 时删除，避免私钥/脚本残留
struct TempFileGuard {
    paths: Vec<std::path::PathBuf>,
}

impl TempFileGuard {
    fn new() -> Self {
        Self { paths: Vec::new() }
    }
    fn push(&mut self, p: std::path::PathBuf) {
        self.paths.push(p);
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        for p in &self.paths {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// 在 HTTPS URL 中插入用户名（`https://host/x` → `https://user@host/x`），
/// 已含用户名则原样返回。口令绝不进入 URL。
fn inject_username(url: &str, username: &str) -> String {
    for scheme in ["https://", "http://"] {
        if let Some(rest) = url.strip_prefix(scheme) {
            if rest.contains('@') {
                return url.to_string(); // 已带用户信息
            }
            let enc = urlencode(username);
            return format!("{}{}@{}", scheme, enc, rest);
        }
    }
    url.to_string()
}

/// 最小 URL 编码（仅处理用户名中的 `@ : / %` 等敏感字符）
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// 写入一个仅当前用户可读写（0600）的临时文件，返回路径
async fn write_temp_file(prefix: &str, content: &str) -> anyhow::Result<std::path::PathBuf> {
    let unique = format!(
        "{}-{}-{}",
        prefix,
        std::process::id(),
        uuid::Uuid::new_v4()
    );
    let path = std::env::temp_dir().join(unique);
    tokio::fs::write(&path, content).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        tokio::fs::set_permissions(&path, perms).await?;
    }
    Ok(path)
}

/// 执行 Git Clone
///
/// 使用 shell git 命令克隆仓库，支持私有仓库凭证注入。
pub async fn execute(
    url: &str,
    branch: Option<&str>,
    target_dir: &str,
    credential: Option<&GitCredential>,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let branch = branch.unwrap_or("master");

    log.append(&format!("[git_clone] Cloning {} (branch: {})\n", url, branch));
    log.append(&format!("[git_clone] Target: {}\n", target_dir));

    // 创建目标目录
    tokio::fs::create_dir_all(target_dir).await?;

    // 准备凭证注入
    let mut guard = TempFileGuard::new();
    let mut envs: HashMap<String, String> = HashMap::new();
    let mut effective_url = url.to_string();

    if let Some(cred) = credential {
        if cred.has_https_token() {
            let username = cred
                .username
                .clone()
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| "oauth2".to_string());
            effective_url = inject_username(url, &username);

            // GIT_ASKPASS 脚本：口令从环境变量读取（不落盘明文 token）
            let script = "#!/bin/sh\nexec echo \"$SUNMAO_GIT_PASSWORD\"\n";
            let script_path = write_temp_file("sunmao-askpass", script).await?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let perms = std::fs::Permissions::from_mode(0o700);
                tokio::fs::set_permissions(&script_path, perms).await?;
            }
            envs.insert(
                "GIT_ASKPASS".to_string(),
                script_path.to_string_lossy().to_string(),
            );
            envs.insert(
                "SUNMAO_GIT_PASSWORD".to_string(),
                cred.token.clone().unwrap_or_default(),
            );
            // 非交互，避免卡在终端提示
            envs.insert("GIT_TERMINAL_PROMPT".to_string(), "0".to_string());
            guard.push(script_path);
            log.append("[git_clone] Using HTTPS token authentication.\n");
        } else if cred.has_ssh_key() {
            let key_path = write_temp_file(
                "sunmao-sshkey",
                cred.private_key.as_deref().unwrap_or(""),
            )
            .await?;
            envs.insert(
                "GIT_SSH_COMMAND".to_string(),
                format!(
                    "ssh -i {} -o StrictHostKeyChecking=no -o IdentitiesOnly=yes",
                    key_path.to_string_lossy()
                ),
            );
            guard.push(key_path);
            log.append("[git_clone] Using SSH key authentication.\n");
        }
    }

    // 执行 git clone
    let mut cmd = Command::new("git");
    cmd.args([
        "clone",
        "--depth",
        "1",
        "--branch",
        branch,
        "--single-branch",
        &effective_url,
        target_dir,
    ]);
    for (k, v) in &envs {
        cmd.env(k, v);
    }

    let output = cmd
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to execute git: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    // 日志脱敏：即使 git 回显了 URL 也剥离可能的用户信息
    if !stdout.is_empty() {
        log.append(&redact(&stdout, credential));
    }
    if !stderr.is_empty() {
        log.append(&redact(&stderr, credential));
    }

    if !output.status.success() {
        return Err(anyhow::anyhow!(
            "git clone failed (exit code: {:?}): {}",
            output.status.code(),
            redact(&stderr, credential)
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

/// 从日志文本中剥除可能出现的 token（防御性脱敏）
fn redact(text: &str, credential: Option<&GitCredential>) -> String {
    let mut out = text.to_string();
    if let Some(cred) = credential {
        if let Some(token) = cred.token.as_deref() {
            if !token.is_empty() {
                out = out.replace(token, "***");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_inject_username() {
        assert_eq!(
            inject_username("https://github.com/x/y.git", "alice"),
            "https://alice@github.com/x/y.git"
        );
        // 已带用户信息则不改
        assert_eq!(
            inject_username("https://bob@github.com/x/y.git", "alice"),
            "https://bob@github.com/x/y.git"
        );
        // 非 http(s) 原样返回
        assert_eq!(
            inject_username("git@github.com:x/y.git", "alice"),
            "git@github.com:x/y.git"
        );
    }

    #[test]
    fn test_urlencode_special() {
        assert_eq!(urlencode("a@b"), "a%40b");
        assert_eq!(urlencode("plain"), "plain");
    }

    #[test]
    fn test_redact_token() {
        let cred = GitCredential {
            username: None,
            token: Some("supersecret".into()),
            private_key: None,
        };
        let red = redact("fatal: auth failed for supersecret\n", Some(&cred));
        assert!(!red.contains("supersecret"));
        assert!(red.contains("***"));
    }
}
