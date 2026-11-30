//! 执行环境跟随 SunMao 自己的部署环境。
//!
//! 不点名时：有 Kubernetes 就用当前集群；只有 Docker 时用本机 Docker；
//! 两者都没有时用主机。Kubernetes 和 Docker 同时存在时先用集群。
//! 支持为远程 Docker 临时挂载 mTLS 证书（DOCKER_CERT_PATH）或隔离 SSH 凭证。

use crate::log_capture::LogCapture;
use std::path::PathBuf;
use std::time::Duration;
use tokio::process::Command;

pub use sunmao_plan::{
    parse_auth_mode, parse_kind, plan_container_deploy, plan_container_run, plan_docker_login,
    plan_image_build, plan_shell_run, redact_docker_host, registry_of_image, select_runtime,
    ContainerDeployPlans, ContainerDeploySpec, DeploymentCapabilities, DockerAuthMode,
    DockerRunPlan, EnvKind, ExecutionEnvironment, RuntimeChoice,
};

/// 远程 Docker 认证材料
#[derive(Debug, Clone)]
pub enum DockerAuthMaterial {
    Tls {
        ca_cert: String,
        client_cert: String,
        client_key: String,
    },
    Ssh {
        private_key: String,
        passphrase: Option<String>,
    },
}

/// RAII 临时认证目录：落盘临时 mTLS / SSH 文件，Drop 时自动清理
pub struct DockerAuthContext {
    temp_dir: PathBuf,
    env_vars: Vec<(String, String)>,
}

impl DockerAuthContext {
    pub fn temp_dir(&self) -> &std::path::Path {
        &self.temp_dir
    }

    pub fn env_vars(&self) -> &[(String, String)] {
        &self.env_vars
    }

    pub fn from_material(material: DockerAuthMaterial) -> anyhow::Result<Self> {
        let temp_dir = std::env::temp_dir().join(format!(
            "sunmao-docker-auth-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&temp_dir)?;
        set_private_dir_mode(&temp_dir);

        let mut env_vars = Vec::new();
        match material {
            DockerAuthMaterial::Tls {
                ca_cert,
                client_cert,
                client_key,
            } => {
                let ca_path = temp_dir.join("ca.pem");
                let cert_path = temp_dir.join("cert.pem");
                let key_path = temp_dir.join("key.pem");
                std::fs::write(&ca_path, normalize_pem(&ca_cert))?;
                std::fs::write(&cert_path, normalize_pem(&client_cert))?;
                std::fs::write(&key_path, normalize_pem(&client_key))?;
                set_private_file_mode(&key_path);
                env_vars.push(("DOCKER_TLS_VERIFY".to_string(), "1".to_string()));
                env_vars.push((
                    "DOCKER_CERT_PATH".to_string(),
                    temp_dir.to_string_lossy().to_string(),
                ));
            }
            DockerAuthMaterial::Ssh {
                private_key,
                passphrase,
            } => {
                let ssh_dir = temp_dir.join(".ssh");
                std::fs::create_dir_all(&ssh_dir)?;
                set_private_dir_mode(&ssh_dir);

                let key_path = ssh_dir.join("id_key");
                std::fs::write(&key_path, normalize_pem(&private_key))?;
                set_private_file_mode(&key_path);

                let known_hosts = ssh_dir.join("known_hosts");
                let passphrase = passphrase
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty());
                let mut config_content = format!(
                    "Host *\n  IdentityFile \"{}\"\n  IdentitiesOnly yes\n  StrictHostKeyChecking accept-new\n  UserKnownHostsFile \"{}\"\n  LogLevel ERROR\n",
                    key_path.display(),
                    known_hosts.display()
                );
                if passphrase.is_none() {
                    config_content.push_str("  BatchMode yes\n");
                }
                let cfg_path = ssh_dir.join("config");
                std::fs::write(&cfg_path, config_content)?;
                set_private_file_mode(&cfg_path);

                env_vars.push((
                    "HOME".to_string(),
                    temp_dir.to_string_lossy().to_string(),
                ));
                #[cfg(windows)]
                env_vars.push((
                    "USERPROFILE".to_string(),
                    temp_dir.to_string_lossy().to_string(),
                ));

                // OpenSSH on Linux reads pw_dir (~/.ssh/config) from /etc/passwd instead of $HOME,
                // so prepend a tiny ssh wrapper on PATH that explicitly passes `-F <cfg_path>`.
                #[cfg(unix)]
                {
                    let bin_dir = temp_dir.join("bin");
                    std::fs::create_dir_all(&bin_dir)?;
                    set_private_dir_mode(&bin_dir);
                    let current_path = std::env::var("PATH").unwrap_or_default();
                    let real_ssh = resolve_real_ssh_binary(&current_path);
                    let wrapper_path = bin_dir.join("ssh");
                    let wrapper_script = format!(
                        "#!/bin/sh\nexec {} -F {} \"$@\"\n",
                        shell_single_quote(&real_ssh),
                        shell_single_quote(&cfg_path.to_string_lossy())
                    );
                    std::fs::write(&wrapper_path, wrapper_script)?;
                    set_executable_private_mode(&wrapper_path);
                    let new_path = if current_path.is_empty() {
                        bin_dir.to_string_lossy().to_string()
                    } else {
                        format!("{}:{}", bin_dir.display(), current_path)
                    };
                    env_vars.push(("PATH".to_string(), new_path));
                }

                if let Some(pass) = passphrase {
                    let askpass = temp_dir.join("askpass.sh");
                    let escaped = pass.replace('\'', "'\\''");
                    std::fs::write(&askpass, format!("#!/bin/sh\nprintf '%s\\n' '{escaped}'\n"))?;
                    set_executable_private_mode(&askpass);
                    env_vars.push((
                        "SSH_ASKPASS".to_string(),
                        askpass.to_string_lossy().to_string(),
                    ));
                    env_vars.push(("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string()));
                    env_vars.push(("DISPLAY".to_string(), ":0".to_string()));
                }
            }
        }

        Ok(Self { temp_dir, env_vars })
    }

    pub fn apply_to_command(&self, cmd: &mut Command) {
        for (k, v) in &self.env_vars {
            cmd.env(k, v);
        }
    }
}

impl Drop for DockerAuthContext {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.temp_dir);
    }
}

fn normalize_pem(raw: &str) -> String {
    let s = raw.replace("\r\n", "\n");
    if s.ends_with('\n') {
        s
    } else {
        format!("{s}\n")
    }
}

#[cfg(unix)]
fn set_private_dir_mode(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_private_dir_mode(_path: &std::path::Path) {}

#[cfg(unix)]
fn set_private_file_mode(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn set_private_file_mode(_path: &std::path::Path) {}

#[cfg(unix)]
fn set_executable_private_mode(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_executable_private_mode(_path: &std::path::Path) {}

#[cfg(unix)]
fn resolve_real_ssh_binary(current_path: &str) -> String {
    for dir in std::env::split_paths(current_path) {
        let candidate = dir.join("ssh");
        if candidate.is_file() {
            return candidate.to_string_lossy().to_string();
        }
    }
    "/usr/bin/ssh".to_string()
}

#[cfg(unix)]
fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 执行已经计划好的 docker 命令，并把选择的环境写进日志。
pub async fn run_planned(
    plan: &DockerRunPlan,
    auth: Option<&DockerAuthContext>,
    log: &mut LogCapture,
) -> anyhow::Result<std::process::Output> {
    let mut cmd = Command::new("docker");
    if let Some(host) = &plan.docker_host {
        log.append(&format!(
            "[docker] DOCKER_HOST={}\n",
            redact_docker_host(host)
        ));
        cmd.env("DOCKER_HOST", host);
    } else {
        log.append("[docker] using local docker\n");
        cmd.env_remove("DOCKER_HOST");
    }
    if let Some(ctx) = auth {
        ctx.apply_to_command(&mut cmd);
    }
    cmd.args(&plan.args);
    cmd.output()
        .await
        .map_err(|err| anyhow::anyhow!("Failed to execute docker: {err}"))
}

/// 执行 docker 命令，并把机密从标准输入送入。日志不记录机密内容。
pub async fn run_with_secret_stdin(
    plan: &DockerRunPlan,
    auth: Option<&DockerAuthContext>,
    secret: &str,
    log: &mut LogCapture,
) -> anyhow::Result<std::process::Output> {
    log.append("[docker] login via stdin\n");
    let mut cmd = Command::new("docker");
    if let Some(host) = &plan.docker_host {
        cmd.env("DOCKER_HOST", host);
    } else {
        cmd.env_remove("DOCKER_HOST");
    }
    if let Some(ctx) = auth {
        ctx.apply_to_command(&mut cmd);
    }
    cmd.args(&plan.args);
    cmd.stdin(std::process::Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|err| anyhow::anyhow!("Failed to execute docker: {err}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin
            .write_all(secret.as_bytes())
            .await
            .map_err(|err| anyhow::anyhow!("Failed to write docker login secret: {err}"))?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|err| anyhow::anyhow!("Failed to write docker login secret: {err}"))?;
    }
    child
        .wait_with_output()
        .await
        .map_err(|err| anyhow::anyhow!("Failed to wait for docker: {err}"))
}

/// 探测 Docker 连通性与服务端版本（带 8 秒超时）
pub async fn probe_docker_version(
    docker_host: Option<&str>,
    auth: Option<&DockerAuthContext>,
) -> Result<String, String> {
    let mut cmd = Command::new("docker");
    if let Some(host) = docker_host {
        cmd.env("DOCKER_HOST", host);
    } else {
        cmd.env_remove("DOCKER_HOST");
    }
    if let Some(ctx) = auth {
        ctx.apply_to_command(&mut cmd);
    }
    cmd.args(["version", "--format", "{{.Server.Version}}"]);

    let output = tokio::time::timeout(Duration::from_secs(8), cmd.output())
        .await
        .map_err(|_| "连接超时（8s）".to_string())?
        .map_err(|e| format!("执行 docker 命令失败: {e}"))?;

    if output.status.success() {
        let ver = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(if ver.is_empty() { "unknown".to_string() } else { ver })
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exit {}", output.status)
        } else {
            stderr
        };
        Err(detail)
    }
}

/// 本机是否有可用的 docker 命令。探测失败视为没有 Docker。
pub async fn local_docker_available() -> bool {
    Command::new("docker")
        .arg("version")
        .env_remove("DOCKER_HOST")
        .output()
        .await
        .map(|output| output.status.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_docker_auth_context_tls_and_cleanup() {
        let dir_path;
        {
            let ctx = DockerAuthContext::from_material(DockerAuthMaterial::Tls {
                ca_cert: "CA".to_string(),
                client_cert: "CERT".to_string(),
                client_key: "KEY".to_string(),
            })
            .expect("tls context");
            dir_path = ctx.temp_dir().to_path_buf();
            assert!(dir_path.join("ca.pem").exists());
            assert!(dir_path.join("cert.pem").exists());
            assert!(dir_path.join("key.pem").exists());
            assert!(ctx
                .env_vars()
                .iter()
                .any(|(k, v)| k == "DOCKER_TLS_VERIFY" && v == "1"));
            assert!(ctx
                .env_vars()
                .iter()
                .any(|(k, v)| k == "DOCKER_CERT_PATH" && v == &dir_path.to_string_lossy()));
        }
        assert!(!dir_path.exists());
    }

    #[test]
    fn test_docker_auth_context_ssh_and_cleanup() {
        let dir_path;
        {
            let ctx = DockerAuthContext::from_material(DockerAuthMaterial::Ssh {
                private_key: "PRIVATE-KEY".to_string(),
                passphrase: Some("pass'123".to_string()),
            })
            .expect("ssh context");
            dir_path = ctx.temp_dir().to_path_buf();
            assert!(dir_path.join(".ssh").join("id_key").exists());
            let cfg_path = dir_path.join(".ssh").join("config");
            assert!(cfg_path.exists());
            let cfg = std::fs::read_to_string(&cfg_path).unwrap();
            assert!(cfg.contains("StrictHostKeyChecking accept-new"));
            assert!(cfg.contains("IdentitiesOnly yes"));
            assert!(cfg.contains("LogLevel ERROR"));
            assert!(!cfg.contains("BatchMode yes"));
            assert!(dir_path.join("askpass.sh").exists());
            #[cfg(unix)]
            {
                let wrapper = std::fs::read_to_string(dir_path.join("bin").join("ssh")).unwrap();
                assert!(wrapper.contains("-F"));
                assert!(wrapper.contains(&cfg_path.to_string_lossy().to_string()));
                let bin_prefix = format!("{}:", dir_path.join("bin").display());
                assert!(ctx
                    .env_vars()
                    .iter()
                    .any(|(k, v)| k == "PATH" && (v.starts_with(&bin_prefix) || v == &dir_path.join("bin").to_string_lossy())));
            }
        }
        assert!(!dir_path.exists());
    }

    #[test]
    fn test_docker_auth_context_ssh_without_passphrase_enables_batch_mode() {
        let dir_path;
        {
            let ctx = DockerAuthContext::from_material(DockerAuthMaterial::Ssh {
                private_key: "PRIVATE-KEY".to_string(),
                passphrase: None,
            })
            .expect("ssh context without passphrase");
            dir_path = ctx.temp_dir().to_path_buf();
            let cfg = std::fs::read_to_string(dir_path.join(".ssh").join("config")).unwrap();
            assert!(cfg.contains("BatchMode yes"));
            assert!(cfg.contains("StrictHostKeyChecking accept-new"));
            assert!(cfg.contains("IdentitiesOnly yes"));
            assert!(cfg.contains("LogLevel ERROR"));
            assert!(!dir_path.join("askpass.sh").exists());
        }
        assert!(!dir_path.exists());
    }
}
