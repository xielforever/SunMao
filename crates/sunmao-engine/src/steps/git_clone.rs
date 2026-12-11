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

/// Git 克隆凭证（从 credentials 与关联 git_provider 构造）
#[derive(Debug, Clone)]
pub struct GitCredential {
    /// 用户名（HTTPS 场景，可选；缺省用 "oauth2"）
    pub username: Option<String>,
    /// HTTPS Token 或密码
    pub token: Option<String>,
    /// SSH 私钥内容（PEM）
    pub private_key: Option<String>,
    /// 私有 Git 实例自定义根证书（PEM）
    pub ca_cert: Option<String>,
    /// 是否校验证书（默认 true）
    pub tls_verify: bool,
}

impl Default for GitCredential {
    fn default() -> Self {
        Self {
            username: None,
            token: None,
            private_key: None,
            ca_cert: None,
            tls_verify: true,
        }
    }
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
) -> anyhow::Result<Option<crate::steps::kaniko_build::CommitInfo>> {
    let branch = branch.unwrap_or("master");

    log.append(&format!(
        "[git_clone] Cloning {} (branch: {})\n",
        redact_git_url(url),
        branch
    ));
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
            let key = key_path.to_string_lossy().replace('\\', "/");
            envs.insert(
                "GIT_SSH_COMMAND".to_string(),
                format!(
                    "ssh -i \"{key}\" -o StrictHostKeyChecking=no -o IdentitiesOnly=yes"
                ),
            );
            guard.push(key_path);
            log.append("[git_clone] Using SSH key authentication.\n");
        }
        if !cred.tls_verify {
            envs.insert("GIT_SSL_NO_VERIFY".to_string(), "true".to_string());
        } else if let Some(ca_pem) = cred.ca_cert.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let ca_path = write_temp_file("sunmao-git-ca", ca_pem).await?;
            envs.insert("GIT_SSL_CAINFO".to_string(), ca_path.to_string_lossy().to_string());
            guard.push(ca_path);
        }
    }

    // 执行 git clone
    let mut cmd = Command::new("git");
    cmd.args(sunmao_plan::git_clone_args(&effective_url, branch, target_dir));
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

    // 获取 commit SHA 与提交信息
    let sha_output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(target_dir)
        .output()
        .await;

    let mut commit_sha = None;
    if let Ok(sha) = sha_output {
        if sha.status.success() {
            let s = String::from_utf8_lossy(&sha.stdout).trim().to_string();
            if !s.is_empty() {
                log.append(&format!("[git_clone] Commit: {}\n", s));
                commit_sha = Some(s);
            }
        }
    }

    let commit_msg = if commit_sha.is_some() {
        let msg_output = Command::new("git")
            .args(["log", "-1", "--format=%s"])
            .current_dir(target_dir)
            .output()
            .await;
        match msg_output {
            Ok(out) if out.status.success() => {
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            }
            _ => String::new(),
        }
    } else {
        String::new()
    };

    let commit_info = commit_sha.map(|sha| crate::steps::kaniko_build::CommitInfo {
        sha,
        message: commit_msg,
    });

    log.append("[git_clone] Clone completed successfully.\n");
    Ok(commit_info)
}

/// 去掉 `https://user:token@host/...` 里的用户信息，避免检出日志带出凭证。
pub fn redact_git_url(url: &str) -> String {
    sunmao_plan::redact_git_url(url)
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
    redact_userinfo_text(&out)
}

fn redact_userinfo_text(text: &str) -> String {
    sunmao_plan::redact_git_text(text, None)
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
    fn test_redact_git_url_strips_userinfo() {
        assert_eq!(
            redact_git_url("https://oauth2:supersecret@github.com/x/y.git"),
            "https://github.com/x/y.git"
        );
        assert_eq!(
            redact_git_url("https://github.com/x/y.git"),
            "https://github.com/x/y.git"
        );
    }

    #[test]
    fn test_redact_token() {
        let cred = GitCredential {
            username: None,
            token: Some("supersecret".into()),
            private_key: None,
            ca_cert: None,
            tls_verify: true,
        };
        let red = redact("fatal: auth failed for supersecret\n", Some(&cred));
        assert!(!red.contains("supersecret"));
        assert!(red.contains("***"));
    }

    #[test]
    fn test_redact_strips_userinfo_in_git_output() {
        let red = redact(
            "Cloning into 'y'...\nfatal: https://oauth2:supersecret@github.com/x/y.git\n",
            None,
        );
        assert!(!red.contains("supersecret"));
        assert!(red.contains("https://github.com/x/y.git"));
    }

    async fn run_git(dir: &std::path::Path, args: &[&str]) {
        let out = tokio::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .await
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[tokio::test]
    async fn clones_requested_branch_without_leaking_token() {
        let root = std::env::temp_dir().join(format!(
            "sunmao-engine-clone-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let origin = root.join("origin");
        let target = root.join("target");
        let _ = tokio::fs::remove_dir_all(&root).await;
        tokio::fs::create_dir_all(&origin).await.unwrap();

        run_git(&origin, &["init", "-b", "main"]).await;
        run_git(&origin, &["config", "user.name", "SunMao Test"]).await;
        run_git(&origin, &["config", "user.email", "test@sunmao.local"]).await;
        tokio::fs::write(origin.join("Cargo.toml"), "[package]\nname=\"demo\"\n")
            .await
            .unwrap();
        run_git(&origin, &["add", "Cargo.toml"]).await;
        run_git(&origin, &["commit", "-m", "init main"]).await;

        run_git(&origin, &["checkout", "-b", "release"]).await;
        tokio::fs::write(origin.join("release.txt"), "ok\n")
            .await
            .unwrap();
        run_git(&origin, &["add", "release.txt"]).await;
        run_git(&origin, &["commit", "-m", "release branch commit"]).await;

        let origin_slash = origin.to_string_lossy().replace('\\', "/");
        let origin_url = if origin_slash.starts_with('/') {
            format!("file://{origin_slash}")
        } else {
            format!("file:///{origin_slash}")
        };
        let target_str = target.to_string_lossy().to_string();
        let token = "sunmao-probe-token-not-real";
        let cred = GitCredential {
            username: Some("oauth2".into()),
            token: Some(token.into()),
            private_key: None,
            ca_cert: None,
            tls_verify: true,
        };
        let mut log = LogCapture::new(
            uuid::Uuid::new_v4(),
            "clone".into(),
            crate::event::EventBus::new(8),
        );
        let commit = execute(
            &origin_url,
            Some("release"),
            &target_str,
            Some(&cred),
            &mut log,
        )
        .await
        .expect("git clone")
        .expect("commit info");
        let text = log.full_log();
        assert!(!text.contains(token), "{text}");
        assert!(text.contains("branch: release"), "{text}");
        assert_eq!(commit.message, "release branch commit");
        assert!(target.join("release.txt").is_file());
        let head = tokio::process::Command::new("git")
            .args(["-C", &target_str, "rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .await
            .expect("rev-parse");
        assert!(head.status.success());
        assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "release");

        // 即使发生连接失败，错误与日志也不得泄露 URL 中的 token
        let fail_target = root.join("fail-target");
        let mut fail_log = LogCapture::new(
            uuid::Uuid::new_v4(),
            "clone-fail".into(),
            crate::event::EventBus::new(8),
        );
        let err = execute(
            &format!("https://oauth2:{token}@127.0.0.1:1/nonexistent.git"),
            Some("main"),
            &fail_target.to_string_lossy(),
            Some(&cred),
            &mut fail_log,
        )
        .await
        .expect_err("closed local port should fail");
        assert!(!err.to_string().contains(token), "token leaked in error: {err}");
        assert!(
            !fail_log.full_log().contains(token),
            "token leaked in log: {}",
            fail_log.full_log()
        );
        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
