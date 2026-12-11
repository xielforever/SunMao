//! 执行环境跟随 SunMao 自己的部署环境。
//!
//! 不点名时：有 Kubernetes 就用当前集群；只有 Docker 时用本机 Docker；
//! 两者都没有时用主机。Kubernetes 和 Docker 同时存在时先用集群。
//! 支持为远程 Docker 临时挂载 mTLS 证书（DOCKER_CERT_PATH）或隔离 SSH 凭证。

use crate::log_capture::LogCapture;
use std::path::PathBuf;
use std::time::Duration;
use sunmao_shared::dto::{EnvDiagnosticCheck, EnvDiagnostics, EnvFixCommand};
use tokio::process::Command;

pub use sunmao_plan::{
    analyze_pipeline_images, build_offline_migration_script, hosts_match, normalize_image_ref,
    normalize_registry_host_token, normalize_target_platform, parse_auth_mode,
    parse_image_auth_policy, parse_image_pull_policy, parse_kind, parse_runtime_adapter,
    plan_container_deploy, plan_container_run, plan_docker_login, plan_image_build,
    plan_shell_run, plan_shell_run_with_secrets, redact_docker_host, registry_of_image,
    resolve_image, select_runtime, validate_image_profile_plan, validate_image_ref,
    validate_mirror_prefix, validate_registry_host, ContainerDeployPlans, ContainerDeploySpec,
    DeploymentCapabilities, DockerAuthMode, DockerRunPlan, EnvKind, ExecutionEnvironment,
    ImageAuthPolicy, ImageDependencyKind, ImageProfilePlan, ImagePullPolicy, NormalizedImageRef,
    PipelineImageAnalysisItem, PipelineImageInput, RegistryBindingPlan, ResolvedAuth,
    ResolvedImage, RuntimeAdapter, RuntimeChoice, ShellMountSpec,
};

/// 远程 Docker / 本地隔离认证材料
#[derive(Debug, Clone)]
pub enum DockerAuthMaterial {
    /// 仅隔离控制面 DOCKER_CONFIG（用于 local_docker 或无 mTLS/SSH 的远程 docker_socket）
    LocalConfig,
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
    ssh_config_path: Option<PathBuf>,
    env_vars: Vec<(String, String)>,
}

impl DockerAuthContext {
    pub fn temp_dir(&self) -> &std::path::Path {
        &self.temp_dir
    }

    pub fn ssh_config_path(&self) -> Option<&std::path::Path> {
        self.ssh_config_path.as_deref()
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
        let mut ssh_config_path = None;
        let docker_cfg_dir = temp_dir.join("docker-config");
        std::fs::create_dir_all(&docker_cfg_dir)?;
        set_private_dir_mode(&docker_cfg_dir);
        env_vars.push((
            "DOCKER_CONFIG".to_string(),
            docker_cfg_dir.to_string_lossy().to_string(),
        ));

        match material {
            DockerAuthMaterial::LocalConfig => {}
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
                ssh_config_path = Some(cfg_path.clone());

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

        Ok(Self {
            temp_dir,
            ssh_config_path,
            env_vars,
        })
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

pub fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 合法解析后的 SSH 目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshTarget {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

impl SshTarget {
    pub fn target_spec(&self) -> String {
        match &self.user {
            Some(u) => format!("{u}@{}", self.host),
            None => self.host.clone(),
        }
    }
}

/// 严格解析 `ssh://[user@]host[:port]`，拦截控制字符、空格与 `-oProxyCommand=` 等 flag 注入。
pub fn parse_ssh_docker_host(docker_host: &str) -> Result<SshTarget, String> {
    let trimmed = docker_host.trim();
    let rest = trimmed
        .strip_prefix("ssh://")
        .ok_or_else(|| format!("DOCKER_HOST '{trimmed}' 必须以 ssh:// 开头"))?;
    if rest.is_empty() {
        return Err("DOCKER_HOST 缺少主机地址".to_string());
    }
    if rest.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '/' | '\\' | '?' | '#' | '\'' | '"' | ';' | '&' | '|' | '$')
    }) {
        return Err(format!("DOCKER_HOST '{trimmed}' 包含非法字符"));
    }

    let (user, host_port) = match rest.split_once('@') {
        Some((u, hp)) => {
            if hp.contains('@') {
                return Err(format!("DOCKER_HOST '{trimmed}' 包含多个 '@'"));
            }
            if u.is_empty()
                || u.starts_with('-')
                || !u.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            {
                return Err(format!("DOCKER_HOST 中的 SSH 用户名 '{u}' 非法"));
            }
            (Some(u.to_string()), hp)
        }
        None => (None, rest),
    };

    if host_port.is_empty() {
        return Err("DOCKER_HOST 缺少主机地址".to_string());
    }

    let (host, port) = if let Some(after_open) = host_port.strip_prefix('[') {
        let (addr, tail) = after_open
            .split_once(']')
            .ok_or_else(|| format!("DOCKER_HOST '{trimmed}' 方括号未闭合"))?;
        if addr.is_empty() || !addr.chars().all(|c| c.is_ascii_hexdigit() || c == ':') {
            return Err(format!("DOCKER_HOST 中的 IPv6 地址 '{addr}' 非法"));
        }
        let parsed_port = if tail.is_empty() {
            None
        } else if let Some(p_str) = tail.strip_prefix(':') {
            let p: u16 = p_str
                .parse()
                .map_err(|_| format!("DOCKER_HOST 端口 '{p_str}' 非法"))?;
            if p == 0 {
                return Err("DOCKER_HOST 端口不能为 0".to_string());
            }
            Some(p)
        } else {
            return Err(format!("DOCKER_HOST '{trimmed}' 格式非法"));
        };
        (addr.to_string(), parsed_port)
    } else if let Some((h, p_str)) = host_port.split_once(':') {
        let p: u16 = p_str
            .parse()
            .map_err(|_| format!("DOCKER_HOST 端口 '{p_str}' 非法"))?;
        if p == 0 {
            return Err("DOCKER_HOST 端口不能为 0".to_string());
        }
        (h.to_string(), Some(p))
    } else {
        (host_port.to_string(), None)
    };

    if host.is_empty()
        || host.starts_with('-')
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
    {
        return Err(format!("DOCKER_HOST 主机名 '{host}' 非法"));
    }

    Ok(SshTarget { user, host, port })
}

/// 使用白名单适配器与严格 POSIX 单引号转义装配 `ssh` CLI 参数及远端命令串。
pub fn build_ssh_cli_argv(
    docker_host: &str,
    adapter: RuntimeAdapter,
    container_args: &[String],
) -> Result<(Vec<String>, String), String> {
    let prefix = adapter
        .ssh_cli_prefix()
        .ok_or_else(|| format!("适配器 '{}' 不属于 ssh_cli_* 模式", adapter.as_str()))?;
    let target = parse_ssh_docker_host(docker_host)?;
    let mut remote_parts: Vec<String> = prefix.iter().map(|s| (*s).to_string()).collect();
    for arg in container_args {
        remote_parts.push(shell_single_quote(arg));
    }
    let remote_cmd = remote_parts.join(" ");

    let mut ssh_args = vec!["-o".to_string(), "ConnectTimeout=10".to_string()];
    if let Some(port) = target.port {
        ssh_args.push("-p".to_string());
        ssh_args.push(port.to_string());
    }
    ssh_args.push("--".to_string());
    ssh_args.push(target.target_spec());
    ssh_args.push(remote_cmd.clone());
    Ok((ssh_args, remote_cmd))
}

fn build_ssh_base_command(
    docker_host: &str,
    auth: Option<&DockerAuthContext>,
    remote_cmd: &str,
) -> anyhow::Result<Command> {
    let target = parse_ssh_docker_host(docker_host).map_err(anyhow::Error::msg)?;
    let mut cmd = Command::new("ssh");
    if let Some(cfg) = auth.and_then(|a| a.ssh_config_path()) {
        cmd.arg("-F").arg(cfg);
    }
    cmd.args(["-o", "ConnectTimeout=10"]);
    if let Some(port) = target.port {
        cmd.arg("-p").arg(port.to_string());
    }
    cmd.arg("--").arg(target.target_spec()).arg(remote_cmd);
    if let Some(ctx) = auth {
        ctx.apply_to_command(&mut cmd);
    }
    Ok(cmd)
}

/// 执行已经计划好的容器命令（支持 `docker_socket` 与 `ssh_cli_*`），并将实际通道记入日志。
pub async fn run_planned(
    plan: &DockerRunPlan,
    auth: Option<&DockerAuthContext>,
    log: &mut LogCapture,
) -> anyhow::Result<std::process::Output> {
    let target_label = plan
        .docker_host
        .as_deref()
        .map(redact_docker_host)
        .unwrap_or_else(|| "local".to_string());
    log.append(&format!(
        "[runtime] adapter={} target={}\n",
        plan.adapter.as_str(),
        target_label
    ));

    if plan.adapter.is_ssh_cli() {
        let host = plan
            .docker_host
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("ssh_cli adapter requires docker_host"))?;
        let (ssh_args, _remote_cmd) =
            build_ssh_cli_argv(host, plan.adapter, &plan.args).map_err(anyhow::Error::msg)?;
        let mut cmd = Command::new("ssh");
        if let Some(cfg) = auth.and_then(|a| a.ssh_config_path()) {
            cmd.arg("-F").arg(cfg);
        }
        cmd.args(&ssh_args);
        if let Some(ctx) = auth {
            ctx.apply_to_command(&mut cmd);
        }
        cmd.stdin(std::process::Stdio::null());
        return cmd
            .output()
            .await
            .map_err(|err| anyhow::anyhow!("Failed to execute ssh ({}): {err}", plan.adapter.as_str()));
    }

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

/// 执行容器登录命令，并把机密仅从标准输入送入。日志与命令行均不记录机密内容。
pub async fn run_with_secret_stdin(
    plan: &DockerRunPlan,
    auth: Option<&DockerAuthContext>,
    secret: &str,
    log: &mut LogCapture,
) -> anyhow::Result<std::process::Output> {
    let target_label = plan
        .docker_host
        .as_deref()
        .map(redact_docker_host)
        .unwrap_or_else(|| "local".to_string());
    log.append(&format!(
        "[runtime] adapter={} target={} (login via stdin)\n",
        plan.adapter.as_str(),
        target_label
    ));

    let mut cmd = if plan.adapter.is_ssh_cli() {
        let host = plan
            .docker_host
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("ssh_cli adapter requires docker_host"))?;
        let (ssh_args, _remote_cmd) =
            build_ssh_cli_argv(host, plan.adapter, &plan.args).map_err(anyhow::Error::msg)?;
        let mut c = Command::new("ssh");
        if let Some(cfg) = auth.and_then(|a| a.ssh_config_path()) {
            c.arg("-F").arg(cfg);
        }
        c.args(&ssh_args);
        if let Some(ctx) = auth {
            ctx.apply_to_command(&mut c);
        }
        c
    } else {
        let mut c = Command::new("docker");
        if let Some(host) = &plan.docker_host {
            c.env("DOCKER_HOST", host);
        } else {
            c.env_remove("DOCKER_HOST");
        }
        if let Some(ctx) = auth {
            ctx.apply_to_command(&mut c);
        }
        c.args(&plan.args);
        c
    };

    cmd.stdin(std::process::Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|err| anyhow::anyhow!("Failed to execute login command: {err}"))?;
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
        .map_err(|err| anyhow::anyhow!("Failed to wait for login command: {err}"))
}

/// 为远端 `ssh_cli_*` 构建单次隔离认证脚本（`docker --config <tmp>` / `podman --authfile <tmp>/auth.json`），
/// 并在脚本退出时通过 `trap` 自动清理临时目录，避免在目标主机残留明文镜像仓库凭证。
/// 密码通过 stdin 送入，不出现在命令串或日志中。
pub fn build_ssh_cli_ephemeral_auth_script(
    adapter: RuntimeAdapter,
    registry: &str,
    username: &str,
    action_args: &[String],
) -> Result<String, String> {
    let prefix = adapter
        .ssh_cli_prefix()
        .ok_or_else(|| format!("适配器 '{}' 不属于 ssh_cli_* 模式", adapter.as_str()))?;
    if action_args.is_empty() {
        return Err("远端容器操作参数不能为空".to_string());
    }
    let is_podman = matches!(
        adapter,
        RuntimeAdapter::SshCliPodman | RuntimeAdapter::SshCliSudoPodman
    );
    let prefix_str = prefix.join(" ");
    let q_reg = shell_single_quote(registry);
    let q_user = shell_single_quote(username);

    let (login_cmd, action_cmd) = if is_podman {
        let subcmd = shell_single_quote(&action_args[0]);
        let rest: String = action_args[1..]
            .iter()
            .map(|a| shell_single_quote(a))
            .collect::<Vec<_>>()
            .join(" ");
        let login = format!(
            "{prefix_str} login --authfile \"$TMP_CFG/auth.json\" -u {q_user} --password-stdin {q_reg}"
        );
        let action = if rest.is_empty() {
            format!("{prefix_str} {subcmd} --authfile \"$TMP_CFG/auth.json\"")
        } else {
            format!("{prefix_str} {subcmd} --authfile \"$TMP_CFG/auth.json\" {rest}")
        };
        (login, action)
    } else {
        let args_str = action_args
            .iter()
            .map(|a| shell_single_quote(a))
            .collect::<Vec<_>>()
            .join(" ");
        let login = format!(
            "{prefix_str} --config \"$TMP_CFG\" login -u {q_user} --password-stdin {q_reg}"
        );
        let action = format!("{prefix_str} --config \"$TMP_CFG\" {args_str}");
        (login, action)
    };

    Ok(format!(
        "TMP_CFG=$(mktemp -d /tmp/sunmao-regauth-XXXXXX) && chmod 700 \"$TMP_CFG\" && trap 'sudo -n rm -rf \"$TMP_CFG\" 2>/dev/null || rm -rf \"$TMP_CFG\"' EXIT && {login_cmd} && {action_cmd}"
    ))
}

/// 在远端 `ssh_cli_*` 主机上使用临时隔离认证目录执行「登录 + 拉取/推送」原子操作，
/// 密码通过 stdin 送入，结束后自动销毁临时目录。
pub async fn run_ssh_cli_with_ephemeral_auth(
    plan: &DockerRunPlan,
    auth: Option<&DockerAuthContext>,
    registry: &str,
    username: &str,
    secret: &str,
    log: &mut LogCapture,
) -> anyhow::Result<std::process::Output> {
    let host = plan
        .docker_host
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("ssh_cli adapter requires docker_host"))?;
    let target_label = redact_docker_host(host);
    log.append(&format!(
        "[runtime] adapter={} target={} registry={} (ephemeral auth)\n",
        plan.adapter.as_str(),
        target_label,
        registry
    ));

    let remote_script =
        build_ssh_cli_ephemeral_auth_script(plan.adapter, registry, username, &plan.args)
            .map_err(anyhow::Error::msg)?;
    let mut cmd = build_ssh_base_command(host, auth, &remote_script)?;
    cmd.stdin(std::process::Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|err| anyhow::anyhow!("Failed to execute remote authenticated container command: {err}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin
            .write_all(secret.as_bytes())
            .await
            .map_err(|err| anyhow::anyhow!("Failed to write registry login secret: {err}"))?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|err| anyhow::anyhow!("Failed to write registry login secret: {err}"))?;
    }
    child
        .wait_with_output()
        .await
        .map_err(|err| anyhow::anyhow!("Failed to wait for remote authenticated container command: {err}"))
}

/// 远端 SSH Shell 文件挂载规格
#[derive(Debug, Clone)]
pub struct RemoteShellFilePayload {
    pub key: String,
    pub container_path: String,
    pub content: Vec<u8>,
}

/// 在远端 `ssh_cli_*` 主机上以零命令行泄密方式运行 Shell 容器：
/// 通过 SSH `stdin` 传输 base64 编码的环境变量与只读挂载文件，写入远端 `mktemp -d`（0600 `.env` + 0400 文件），
/// 执行完毕由 `trap` 原子清理。
pub async fn run_ssh_cli_shell_with_secrets(
    choice: &RuntimeChoice,
    auth: Option<&DockerAuthContext>,
    image: &str,
    script: &str,
    env_vars: &std::collections::BTreeMap<String, String>,
    files: &[RemoteShellFilePayload],
    log: &mut LogCapture,
) -> anyhow::Result<std::process::Output> {
    use base64::Engine as _;

    let (docker_host, adapter) = match choice {
        RuntimeChoice::RemoteDocker {
            docker_host,
            runtime_adapter,
            ..
        } => (docker_host.as_str(), *runtime_adapter),
        _ => anyhow::bail!("run_ssh_cli_shell_with_secrets requires RemoteDocker"),
    };
    let prefix = adapter
        .ssh_cli_prefix()
        .ok_or_else(|| anyhow::anyhow!("适配器 '{}' 不支持 ssh_cli_* 模式", adapter.as_str()))?;

    let prefix_str = prefix.join(" ");
    let q_image = shell_single_quote(image);
    let q_script = shell_single_quote(script);

    let mut mount_flags = String::new();
    let mut stdin_blob = String::new();
    for (idx, f) in files.iter().enumerate() {
        let b64 = base64::engine::general_purpose::STANDARD.encode(&f.content);
        let q_cpath = shell_single_quote(&f.container_path);
        stdin_blob.push_str(&format!("FILE\t{idx}\t{b64}\n"));
        mount_flags.push_str(&format!(" -v \"$TMP_SEC/f_{idx}\":{q_cpath}:ro"));
    }
    let env_flag = if !env_vars.is_empty() {
        let mut env_text = String::new();
        for (k, v) in env_vars {
            if v.contains('\n') || v.contains('\r') {
                anyhow::bail!("环境变量 '{k}' 包含换行符，无法通过 docker --env-file 安全传递；请改用文件型凭证挂载");
            }
            env_text.push_str(&format!("{k}={v}\n"));
        }
        let env_b64 = base64::engine::general_purpose::STANDARD.encode(env_text.as_bytes());
        stdin_blob.push_str(&format!("ENV\t{env_b64}\n"));
        " --env-file \"$TMP_SEC/.env\""
    } else {
        ""
    };

    let remote_script = format!(
        "TMP_SEC=$(mktemp -d /tmp/sunmao-sec-XXXXXX) && chmod 700 \"$TMP_SEC\" && \
         trap 'sudo -n rm -rf \"$TMP_SEC\" 2>/dev/null || rm -rf \"$TMP_SEC\"' EXIT && \
         while IFS='\t' read -r kind a b; do \
           case \"$kind\" in \
             ENV) printf '%s' \"$a\" | base64 -d > \"$TMP_SEC/.env\" && chmod 600 \"$TMP_SEC/.env\" ;; \
             FILE) printf '%s' \"$b\" | base64 -d > \"$TMP_SEC/f_$a\" && chmod 400 \"$TMP_SEC/f_$a\" ;; \
           esac; \
         done && \
         {prefix_str} run --rm{env_flag}{mount_flags} {q_image} sh -c {q_script}"
    );

    log.append(&format!(
        "[runtime] adapter={} target={} (ephemeral stdin secrets)\n",
        adapter.as_str(),
        redact_docker_host(docker_host)
    ));

    let mut cmd = build_ssh_base_command(docker_host, auth, &remote_script)?;
    cmd.stdin(std::process::Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|err| anyhow::anyhow!("Failed to spawn ssh shell with secrets: {err}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(stdin_blob.as_bytes()).await?;
    }
    child
        .wait_with_output()
        .await
        .map_err(|err| anyhow::anyhow!("Failed to wait for remote shell with secrets: {err}"))
}

pub fn friendly_docker_error(raw: &str, is_remote: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("http://docker.example.com")
        || trimmed.contains("Cannot connect to the Docker daemon")
    {
        if is_remote {
            return format!(
                "无法连接远端容器守护进程：可能远端 Docker 服务未启动、当前 SSH 用户缺少 `/var/run/docker.sock` 访问权限（例如未加入 `docker` 组），或主机使用了 Podman。建议使用 SSH 认证配合「自动适配」执行一次完整诊断（原始信息：{trimmed}）"
            );
        }
        return format!(
            "无法连接本地 Docker 守护进程，请确认 dockerd 已启动且当前用户具备 `/var/run/docker.sock` 权限（原始信息：{trimmed}）"
        );
    }
    trimmed.to_string()
}

/// 探测 Docker 连通性与服务端版本（带 8 秒超时，适用于本地与 mTLS/无认证远程 Docker）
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
            friendly_docker_error(&stderr, docker_host.is_some())
        };
        Err(detail)
    }
}

/// 远端只读 SSH 预检脚本采集到的主机画像快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshProbeSnapshot {
    pub remote_user: String,
    pub remote_groups: Vec<String>,
    pub remote_arch: String,
    pub docker_bin: String,
    pub docker_cli_ver: String,
    pub docker_dial_stdio: bool,
    pub docker_direct_ok: bool,
    pub docker_server_ver: String,
    pub docker_direct_err: String,
    pub docker_sudo_ok: bool,
    pub docker_sudo_ver: String,
    pub docker_sock_exists: bool,
    pub docker_sock_owner: String,
    pub podman_bin: String,
    pub podman_ver: String,
    pub podman_dial_stdio: bool,
    pub podman_direct_ok: bool,
    pub podman_info_ver: String,
    pub podman_sudo_ok: bool,
    pub podman_sudo_ver: String,
    pub podman_socket_active: bool,
    pub podman_linger: String,
}

/// 远端 SSH 自适应预检结果（含结构化诊断与一键修复建议）。
#[derive(Debug, Clone)]
pub struct SshProbeOutcome {
    pub ok: bool,
    pub message: String,
    pub version: Option<String>,
    pub diagnostics: EnvDiagnostics,
}

const SSH_PREFLIGHT_SCRIPT: &str = r#"
printf 'REMOTE_USER=%s\n' "$(whoami 2>/dev/null || id -un 2>/dev/null || true)"
printf 'REMOTE_GROUPS=%s\n' "$(id -Gn 2>/dev/null || true)"
printf 'REMOTE_ARCH=%s\n' "$(uname -m 2>/dev/null || true)"
DOCKER_BIN=$(command -v docker 2>/dev/null || true)
printf 'DOCKER_BIN=%s\n' "$DOCKER_BIN"
if [ -S /var/run/docker.sock ]; then
  printf 'DOCKER_SOCK_EXISTS=1\n'
  printf 'DOCKER_SOCK_OWNER=%s\n' "$(ls -ld /var/run/docker.sock 2>/dev/null | awk '{print $3":"$4":"$1}' || true)"
else
  printf 'DOCKER_SOCK_EXISTS=0\n'
fi
if [ -n "$DOCKER_BIN" ]; then
  printf 'DOCKER_CLI_VER=%s\n' "$(docker --version 2>/dev/null | head -n 1 || true)"
  if docker system dial-stdio --help >/dev/null 2>&1; then printf 'DOCKER_DIAL_STDIO=1\n'; else printf 'DOCKER_DIAL_STDIO=0\n'; fi
  DVER=$(docker version --format '{{.Server.Version}}' 2>&1)
  DRC=$?
  if [ $DRC -eq 0 ] && [ -n "$DVER" ]; then
    printf 'DOCKER_DIRECT_OK=1\n'
    printf 'DOCKER_SERVER_VER=%s\n' "$(printf '%s' "$DVER" | head -n 1)"
  else
    printf 'DOCKER_DIRECT_OK=0\n'
    printf 'DOCKER_DIRECT_ERR=%s\n' "$(printf '%s' "$DVER" | tr '\r\n' ' ' | cut -c1-200)"
  fi
  if sudo -n docker version --format '{{.Server.Version}}' >/dev/null 2>&1; then
    printf 'DOCKER_SUDO_OK=1\n'
    printf 'DOCKER_SUDO_VER=%s\n' "$(sudo -n docker version --format '{{.Server.Version}}' 2>/dev/null | head -n 1 || true)"
  else
    printf 'DOCKER_SUDO_OK=0\n'
  fi
fi
PODMAN_BIN=$(command -v podman 2>/dev/null || true)
printf 'PODMAN_BIN=%s\n' "$PODMAN_BIN"
if [ -n "$PODMAN_BIN" ]; then
  printf 'PODMAN_VER=%s\n' "$(podman --version 2>/dev/null | head -n 1 || true)"
  if podman system dial-stdio --help >/dev/null 2>&1; then printf 'PODMAN_DIAL_STDIO=1\n'; else printf 'PODMAN_DIAL_STDIO=0\n'; fi
  PVER=$(podman info --format '{{.Version.Version}}' 2>/dev/null | head -n 1 || true)
  if [ -n "$PVER" ]; then
    printf 'PODMAN_DIRECT_OK=1\n'
    printf 'PODMAN_INFO_VER=%s\n' "$PVER"
  elif podman version >/dev/null 2>&1; then
    printf 'PODMAN_DIRECT_OK=1\n'
    printf 'PODMAN_INFO_VER=%s\n' "$(podman --version 2>/dev/null | awk '{print $NF}' | head -n 1 || true)"
  else
    printf 'PODMAN_DIRECT_OK=0\n'
  fi
  if sudo -n podman info --format '{{.Version.Version}}' >/dev/null 2>&1; then
    printf 'PODMAN_SUDO_OK=1\n'
    printf 'PODMAN_SUDO_VER=%s\n' "$(sudo -n podman info --format '{{.Version.Version}}' 2>/dev/null | head -n 1 || true)"
  else
    printf 'PODMAN_SUDO_OK=0\n'
  fi
  SOCK_OK=0
  if command -v systemctl >/dev/null 2>&1; then
    if systemctl is-active --quiet podman.socket 2>/dev/null || systemctl --user is-active --quiet podman.socket 2>/dev/null; then
      SOCK_OK=1
    fi
  fi
  printf 'PODMAN_SOCKET_ACTIVE=%s\n' "$SOCK_OK"
  LINGER=$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null || true)
  printf 'PODMAN_LINGER=%s\n' "$LINGER"
fi
"#;

fn parse_bool_flag(v: &str) -> bool {
    let t = v.trim();
    t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes")
}

/// 解析只读 SSH 预检脚本输出。
pub fn parse_ssh_probe_output(stdout: &str) -> SshProbeSnapshot {
    let mut snap = SshProbeSnapshot::default();
    for line in stdout.lines() {
        let line = line.trim_end_matches('\r');
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let v = val.trim();
        match key.trim() {
            "REMOTE_USER" => snap.remote_user = v.to_string(),
            "REMOTE_GROUPS" => {
                snap.remote_groups = v.split_whitespace().map(str::to_string).collect();
            }
            "REMOTE_ARCH" => snap.remote_arch = v.to_string(),
            "DOCKER_BIN" => snap.docker_bin = v.to_string(),
            "DOCKER_CLI_VER" => snap.docker_cli_ver = v.to_string(),
            "DOCKER_DIAL_STDIO" => snap.docker_dial_stdio = parse_bool_flag(v),
            "DOCKER_DIRECT_OK" => snap.docker_direct_ok = parse_bool_flag(v),
            "DOCKER_SERVER_VER" => snap.docker_server_ver = v.to_string(),
            "DOCKER_DIRECT_ERR" => snap.docker_direct_err = v.to_string(),
            "DOCKER_SUDO_OK" => snap.docker_sudo_ok = parse_bool_flag(v),
            "DOCKER_SUDO_VER" => snap.docker_sudo_ver = v.to_string(),
            "DOCKER_SOCK_EXISTS" => snap.docker_sock_exists = parse_bool_flag(v),
            "DOCKER_SOCK_OWNER" => snap.docker_sock_owner = v.to_string(),
            "PODMAN_BIN" => snap.podman_bin = v.to_string(),
            "PODMAN_VER" => snap.podman_ver = v.to_string(),
            "PODMAN_DIAL_STDIO" => snap.podman_dial_stdio = parse_bool_flag(v),
            "PODMAN_DIRECT_OK" => snap.podman_direct_ok = parse_bool_flag(v),
            "PODMAN_INFO_VER" => snap.podman_info_ver = v.to_string(),
            "PODMAN_SUDO_OK" => snap.podman_sudo_ok = parse_bool_flag(v),
            "PODMAN_SUDO_VER" => snap.podman_sudo_ver = v.to_string(),
            "PODMAN_SOCKET_ACTIVE" => snap.podman_socket_active = parse_bool_flag(v),
            "PODMAN_LINGER" => snap.podman_linger = v.to_string(),
            _ => {}
        }
    }
    snap
}

fn is_podman_docker_wrapper(snap: &SshProbeSnapshot) -> bool {
    snap.docker_cli_ver.to_ascii_lowercase().contains("podman")
}

fn extract_ver_token(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    s.split_whitespace()
        .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .or_else(|| s.split_whitespace().last())
        .map(|w| w.trim_end_matches(',').to_string())
        .filter(|w| !w.is_empty())
}

fn push_fix_unique(fixes: &mut Vec<EnvFixCommand>, title: &str, command: String) {
    if !fixes.iter().any(|f| f.command == command) {
        fixes.push(EnvFixCommand {
            title: title.to_string(),
            command,
        });
    }
}

/// 纯函数诊断决策引擎：根据 SSH 探测结果推荐最佳适配器并生成分项检查与修复建议。
pub fn diagnose_ssh_probe(
    docker_host: &str,
    requested_adapter: RuntimeAdapter,
    probe_result: Result<SshProbeSnapshot, String>,
) -> SshProbeOutcome {
    let redacted_host = redact_docker_host(docker_host);
    let parsed_target = parse_ssh_docker_host(docker_host).ok();
    let user_specified = parsed_target.as_ref().and_then(|t| t.user.as_deref());

    let snap = match probe_result {
        Ok(s) => s,
        Err(ssh_err) => {
            let err_clean = ssh_err.trim().to_string();
            let mut fixes = Vec::new();
            let hint = if user_specified.is_none() {
                let host_only = parsed_target
                    .as_ref()
                    .map(|t| match t.port {
                        Some(p) => format!("{}:{}", t.host, p),
                        None => t.host.clone(),
                    })
                    .unwrap_or_else(|| redacted_host.trim_start_matches("ssh://").to_string());
                push_fix_unique(
                    &mut fixes,
                    "在 DOCKER_HOST 中显式填写 SSH 用户名",
                    format!("ssh://root@{host_only}"),
                );
                "DOCKER_HOST 未指定用户名（默认使用容器内 sunmao 用户连接）。请改为 `ssh://<目标用户名>@<主机IP>`，并确认目标用户已写入该 SSH 凭证对应的公钥。"
            } else if err_clean.contains("Permission denied") {
                "SSH 公钥认证被拒绝，请前往「凭证管理」点击该凭证的「公钥」按钮，将一行写入命令在目标主机的对应用户下执行，并确认 `~/.ssh/authorized_keys` 权限为 `600`。"
            } else if err_clean.contains("超时") {
                "SSH 连接超时，请检查 CCE 到目标主机的内网路由或安全组 22 端口放行。"
            } else {
                "SSH 连接失败，请核对主机地址、端口与关联的 `ssh_key` 凭证。"
            };

            let checks = vec![EnvDiagnosticCheck {
                key: "ssh".to_string(),
                label: "SSH 连通与认证".to_string(),
                status: "fail".to_string(),
                detail: format!("{hint}（底层：{err_clean}）"),
            }];

            return SshProbeOutcome {
                ok: false,
                message: format!("远程主机 ({redacted_host}) SSH 探测失败：{hint}"),
                version: None,
                diagnostics: EnvDiagnostics {
                    remote_user: user_specified.map(str::to_string),
                    remote_groups: vec![],
                    target_platform: None,
                    detected_runtime: None,
                    recommended_adapter: None,
                    effective_adapter: None,
                    checks,
                    image_checks: vec![],
                    fix_commands: fixes,
                },
            };
        }
    };

    let remote_user = if snap.remote_user.is_empty() {
        user_specified.map(str::to_string)
    } else {
        Some(snap.remote_user.clone())
    };
    let effective_user_for_fix = remote_user
        .as_deref()
        .filter(|u| !u.is_empty())
        .unwrap_or("<你的用户名>");

    let is_podman_docker = is_podman_docker_wrapper(&snap);
    let has_docker_bin = !snap.docker_bin.is_empty() && !is_podman_docker;
    let has_podman_bin = !snap.podman_bin.is_empty();

    let docker_socket_ok = if has_docker_bin {
        snap.docker_direct_ok && snap.docker_dial_stdio
    } else if is_podman_docker {
        snap.docker_direct_ok && snap.docker_dial_stdio && snap.podman_socket_active
    } else {
        false
    };
    let ssh_cli_docker_ok = has_docker_bin && snap.docker_direct_ok;
    let ssh_cli_podman_ok = has_podman_bin && snap.podman_direct_ok;
    let ssh_cli_sudo_docker_ok = has_docker_bin && snap.docker_sudo_ok;
    let ssh_cli_sudo_podman_ok = has_podman_bin && snap.podman_sudo_ok;

    let recommended = if docker_socket_ok {
        Some(RuntimeAdapter::DockerSocket)
    } else if ssh_cli_docker_ok {
        Some(RuntimeAdapter::SshCliDocker)
    } else if ssh_cli_podman_ok {
        Some(RuntimeAdapter::SshCliPodman)
    } else if ssh_cli_sudo_docker_ok {
        Some(RuntimeAdapter::SshCliSudoDocker)
    } else if ssh_cli_sudo_podman_ok {
        Some(RuntimeAdapter::SshCliSudoPodman)
    } else {
        None
    };

    let supports = |adapter: RuntimeAdapter| -> bool {
        match adapter {
            RuntimeAdapter::Auto => recommended.is_some(),
            RuntimeAdapter::DockerSocket => docker_socket_ok,
            RuntimeAdapter::SshCliDocker => ssh_cli_docker_ok,
            RuntimeAdapter::SshCliPodman => ssh_cli_podman_ok,
            RuntimeAdapter::SshCliSudoDocker => ssh_cli_sudo_docker_ok,
            RuntimeAdapter::SshCliSudoPodman => ssh_cli_sudo_podman_ok,
        }
    };

    let effective = if requested_adapter == RuntimeAdapter::Auto {
        recommended
    } else if supports(requested_adapter) {
        Some(requested_adapter)
    } else {
        None
    };

    let (detected_runtime, server_version) = match effective.or(recommended) {
        Some(RuntimeAdapter::DockerSocket) if !is_podman_docker => {
            let v = if !snap.docker_server_ver.is_empty() {
                snap.docker_server_ver.clone()
            } else {
                extract_ver_token(&snap.docker_cli_ver).unwrap_or_else(|| "unknown".to_string())
            };
            (Some(format!("docker {v}")), Some(v))
        }
        Some(RuntimeAdapter::SshCliDocker) => {
            let v = if !snap.docker_server_ver.is_empty() {
                snap.docker_server_ver.clone()
            } else {
                extract_ver_token(&snap.docker_cli_ver).unwrap_or_else(|| "unknown".to_string())
            };
            (Some(format!("docker {v}")), Some(v))
        }
        Some(RuntimeAdapter::SshCliSudoDocker) => {
            let v = if !snap.docker_sudo_ver.is_empty() {
                snap.docker_sudo_ver.clone()
            } else {
                extract_ver_token(&snap.docker_cli_ver).unwrap_or_else(|| "unknown".to_string())
            };
            (Some(format!("docker {v} (sudo)")), Some(v))
        }
        Some(RuntimeAdapter::DockerSocket | RuntimeAdapter::SshCliPodman | RuntimeAdapter::SshCliSudoPodman) => {
            let v = if !snap.podman_info_ver.is_empty() {
                snap.podman_info_ver.clone()
            } else if !snap.podman_sudo_ver.is_empty() {
                snap.podman_sudo_ver.clone()
            } else {
                extract_ver_token(&snap.podman_ver).unwrap_or_else(|| "unknown".to_string())
            };
            let mode = if matches!(effective.or(recommended), Some(RuntimeAdapter::SshCliSudoPodman))
                || remote_user.as_deref() == Some("root")
            {
                "rootful"
            } else {
                "rootless"
            };
            (Some(format!("podman {v} ({mode})")), Some(v))
        }
        _ => {
            if has_docker_bin {
                let v = extract_ver_token(&snap.docker_cli_ver);
                (
                    Some(match &v {
                        Some(ver) => format!("docker {ver} (unavailable)"),
                        None => "docker (unavailable)".to_string(),
                    }),
                    None,
                )
            } else if has_podman_bin {
                let v = extract_ver_token(&snap.podman_ver);
                (
                    Some(match &v {
                        Some(ver) => format!("podman {ver} (unavailable)"),
                        None => "podman (unavailable)".to_string(),
                    }),
                    None,
                )
            } else {
                (None, None)
            }
        }
    };

    let mut checks = Vec::new();
    let mut fixes = Vec::new();

    // 1. SSH identity check
    let groups_text = if snap.remote_groups.is_empty() {
        "无".to_string()
    } else {
        snap.remote_groups.join(" ")
    };
    checks.push(EnvDiagnosticCheck {
        key: "ssh".to_string(),
        label: "SSH 连通与身份".to_string(),
        status: if user_specified.is_none() { "warn" } else { "ok" }.to_string(),
        detail: format!(
            "已登录 {}（属组：{}）{}",
            remote_user.as_deref().unwrap_or("unknown"),
            groups_text,
            if user_specified.is_none() {
                "；提示：DOCKER_HOST 未显式带用户名"
            } else {
                ""
            }
        ),
    });

    // 2. Runtime binary & socket / permission check
    if !has_docker_bin && !has_podman_bin && !is_podman_docker {
        checks.push(EnvDiagnosticCheck {
            key: "runtime".to_string(),
            label: "容器引擎".to_string(),
            status: "fail".to_string(),
            detail: "目标主机未检测到 `docker` 或 `podman` 命令。".to_string(),
        });
        push_fix_unique(
            &mut fixes,
            "在目标主机安装 Docker（或安装 Podman 4+）",
            "curl -fsSL https://get.docker.com | sh && sudo systemctl enable --now docker".to_string(),
        );
    } else {
        if has_docker_bin {
            if snap.docker_direct_ok {
                checks.push(EnvDiagnosticCheck {
                    key: "docker".to_string(),
                    label: "Docker 引擎与权限".to_string(),
                    status: if snap.docker_dial_stdio { "ok" } else { "warn" }.to_string(),
                    detail: if snap.docker_dial_stdio {
                        format!(
                            "Docker Server {} 直连可用，支持 `dial-stdio`。",
                            snap.docker_server_ver
                        )
                    } else {
                        format!(
                            "Docker Server {} 直连可用，但缺少 `dial-stdio`（建议走 `ssh_cli_docker`）。",
                            snap.docker_server_ver
                        )
                    },
                });
            } else {
                let err_low = snap.docker_direct_err.to_ascii_lowercase();
                let is_perm_err = err_low.contains("permission denied");
                let sock_group = snap.docker_sock_owner.split(':').nth(1).unwrap_or("");
                let in_sock_group = !sock_group.is_empty()
                    && snap.remote_groups.iter().any(|g| g == sock_group);

                let status = if snap.docker_sudo_ok { "warn" } else { "fail" };
                let detail = if snap.docker_sudo_ok {
                    format!(
                        "当前用户直连 Docker 失败（{}），但已具备免密 `sudo -n docker`（可用 `ssh_cli_sudo_docker`）。",
                        if snap.docker_direct_err.is_empty() {
                            "权限不足"
                        } else {
                            &snap.docker_direct_err
                        }
                    )
                } else if !snap.docker_sock_exists {
                    "未检测到 `/var/run/docker.sock`，Docker 守护进程可能未启动。".to_string()
                } else if is_perm_err || !in_sock_group {
                    format!(
                        "当前用户 {} 无权访问 `/var/run/docker.sock`（{}），且未配置免密 `sudo -n docker`。",
                        effective_user_for_fix,
                        if snap.docker_sock_owner.is_empty() {
                            "权限受限"
                        } else {
                            &snap.docker_sock_owner
                        }
                    )
                } else {
                    format!("Docker daemon 不可达：{}", snap.docker_direct_err)
                };
                checks.push(EnvDiagnosticCheck {
                    key: "docker".to_string(),
                    label: "Docker 引擎与权限".to_string(),
                    status: status.to_string(),
                    detail,
                });

                if !snap.docker_sock_exists {
                    push_fix_unique(
                        &mut fixes,
                        "启动并启用 Docker 守护进程",
                        "sudo systemctl enable --now docker".to_string(),
                    );
                } else if sock_group == "dockerroot" && !in_sock_group {
                    push_fix_unique(
                        &mut fixes,
                        "将登录用户加入 dockerroot 组",
                        format!("sudo usermod -aG dockerroot {effective_user_for_fix}"),
                    );
                } else if sock_group == "docker" && !in_sock_group {
                    push_fix_unique(
                        &mut fixes,
                        "将登录用户加入 docker 组",
                        format!("sudo usermod -aG docker {effective_user_for_fix}"),
                    );
                } else if !in_sock_group {
                    push_fix_unique(
                        &mut fixes,
                        "创建 docker 组并授权当前用户（免重启立即生效）",
                        format!(
                            "sudo groupadd -f docker && sudo usermod -aG docker {effective_user_for_fix} && sudo chgrp docker /var/run/docker.sock && sudo chmod 660 /var/run/docker.sock"
                        ),
                    );
                }
            }
        }

        if has_podman_bin || is_podman_docker {
            let podman_v = if !snap.podman_info_ver.is_empty() {
                snap.podman_info_ver.as_str()
            } else if !snap.podman_ver.is_empty() {
                snap.podman_ver.as_str()
            } else {
                "installed"
            };
            let socket_ready = snap.podman_socket_active && is_podman_docker && snap.docker_dial_stdio;
            let p_status = if snap.podman_direct_ok || snap.podman_sudo_ok {
                "ok"
            } else {
                "fail"
            };
            let p_detail = if snap.podman_direct_ok {
                if socket_ready {
                    format!("Podman ({podman_v}) 直连与 `podman.socket` / `podman-docker` 均已就绪。")
                } else if !snap.podman_dial_stdio {
                    format!("Podman ({podman_v}) 无 `dial-stdio`（如 3.x），可通过 `ssh_cli_podman` 直接执行。")
                } else {
                    format!("Podman ({podman_v}) 直连可用；未启用 `podman.socket` 或 `podman-docker`，可通过 `ssh_cli_podman` 直接运行。")
                }
            } else if snap.podman_sudo_ok {
                format!("Podman ({podman_v}) 可通过免密 `sudo -n podman` 运行（`ssh_cli_sudo_podman`）。")
            } else {
                format!("Podman ({podman_v}) 不可用且无免密 sudo 权限。")
            };
            checks.push(EnvDiagnosticCheck {
                key: "podman".to_string(),
                label: "Podman 运行时".to_string(),
                status: p_status.to_string(),
                detail: p_detail,
            });

            if requested_adapter == RuntimeAdapter::DockerSocket && !socket_ready && snap.podman_direct_ok {
                push_fix_unique(
                    &mut fixes,
                    "如需强制走 docker_socket 模式，请启用 podman.socket 并安装 podman-docker",
                    if remote_user.as_deref() == Some("root") {
                        "sudo systemctl enable --now podman.socket".to_string()
                    } else {
                        "systemctl --user enable --now podman.socket".to_string()
                    },
                );
            }

            // Rootless linger check
            if remote_user.as_deref() != Some("root")
                && snap.podman_direct_ok
                && snap.podman_linger.eq_ignore_ascii_case("no")
            {
                checks.push(EnvDiagnosticCheck {
                    key: "podman_linger".to_string(),
                    label: "Rootless 会话驻留 (Linger)".to_string(),
                    status: "warn".to_string(),
                    detail: "当前用户的 systemd linger 未开启，SSH 会话结束后长驻容器可能被回收。".to_string(),
                });
                push_fix_unique(
                    &mut fixes,
                    "为 Rootless Podman 用户开启 Linger 防止后台容器被回收",
                    format!("sudo loginctl enable-linger {effective_user_for_fix}"),
                );
            }
        }
    }

    let target_platform = if snap.remote_arch.trim().is_empty() {
        None
    } else {
        Some(normalize_target_platform(&snap.remote_arch))
    };

    // Adapter match / outcome summary
    if let Some(eff) = effective {
        let ver_display = server_version
            .as_deref()
            .unwrap_or("unknown");
        let rt_display = detected_runtime.as_deref().unwrap_or(ver_display);
        let msg = if requested_adapter == RuntimeAdapter::Auto {
            format!(
                "远程主机 ({redacted_host}) 连接成功（识别 {rt_display}，自动选用通道 `{}`）",
                eff.as_str()
            )
        } else {
            format!(
                "远程主机 ({redacted_host}) 连接成功（识别 {rt_display}，通道 `{}`）",
                eff.as_str()
            )
        };
        SshProbeOutcome {
            ok: true,
            message: msg,
            version: server_version,
            diagnostics: EnvDiagnostics {
                remote_user,
                remote_groups: snap.remote_groups,
                target_platform,
                detected_runtime,
                recommended_adapter: recommended.map(|a| a.as_str().to_string()),
                effective_adapter: Some(eff.as_str().to_string()),
                checks,
                image_checks: vec![],
                fix_commands: fixes,
            },
        }
    } else {
        let msg = if requested_adapter != RuntimeAdapter::Auto {
            if let Some(rec) = recommended {
                format!(
                    "远程主机 ({redacted_host}) 不支持指定的通道 `{}`，建议改为 `auto` 或 `{}`",
                    requested_adapter.as_str(),
                    rec.as_str()
                )
            } else {
                format!(
                    "远程主机 ({redacted_host}) 不支持指定的通道 `{}`，请按下方诊断建议排查主机环境",
                    requested_adapter.as_str()
                )
            }
        } else {
            let reason = checks
                .iter()
                .find(|c| c.status == "fail")
                .map(|c| c.detail.as_str())
                .unwrap_or("未找到可用的容器执行通道");
            format!("远程主机 ({redacted_host}) 连接失败：{reason}")
        };
        SshProbeOutcome {
            ok: false,
            message: msg,
            version: server_version,
            diagnostics: EnvDiagnostics {
                remote_user,
                remote_groups: snap.remote_groups,
                target_platform,
                detected_runtime,
                recommended_adapter: recommended.map(|a| a.as_str().to_string()),
                effective_adapter: None,
                checks,
                image_checks: vec![],
                fix_commands: fixes,
            },
        }
    }
}

/// 通过单次只读 SSH 脚本探测远端 Docker / Podman 运行时并输出结构化诊断结果（10 秒超时）。
pub async fn probe_remote_ssh_runtime(
    docker_host: &str,
    auth: Option<&DockerAuthContext>,
    requested_adapter: RuntimeAdapter,
) -> SshProbeOutcome {
    let mut cmd = match build_ssh_base_command(docker_host, auth, SSH_PREFLIGHT_SCRIPT) {
        Ok(c) => c,
        Err(err) => {
            return diagnose_ssh_probe(docker_host, requested_adapter, Err(err.to_string()));
        }
    };
    cmd.stdin(std::process::Stdio::null());

    let probe_res = match tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
        Ok(Ok(output)) => {
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                Ok(parse_ssh_probe_output(&stdout))
            } else {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let err = if stderr.is_empty() {
                    format!("exit {}", output.status)
                } else {
                    stderr
                };
                Err(err)
            }
        }
        Ok(Err(e)) => Err(format!("启动 ssh 命令失败: {e}")),
        Err(_) => Err("SSH 探测连接超时（10s）".to_string()),
    };

    diagnose_ssh_probe(docker_host, requested_adapter, probe_res)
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

/// 批量只读检测目标容器主机本地是否已存在给定候选镜像（支持 `docker_socket` / `local_docker` / `ssh_cli_*`）。
/// 返回与 `candidate_groups` 等长的 `Option<String>`，命中时返回匹配到的本地镜像引用。
pub async fn inspect_local_images(
    docker_host: Option<&str>,
    auth: Option<&DockerAuthContext>,
    adapter: RuntimeAdapter,
    candidate_groups: &[Vec<String>],
) -> Result<Vec<Option<String>>, String> {
    if candidate_groups.is_empty() {
        return Ok(vec![]);
    }

    if adapter.is_ssh_cli() {
        let host = docker_host
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "ssh_cli 模式缺少 docker_host".to_string())?;
        let prefix = adapter
            .ssh_cli_prefix()
            .ok_or_else(|| format!("非法 ssh_cli 适配器: {}", adapter.as_str()))?
            .join(" ");

        let mut lines = Vec::new();
        for (idx, group) in candidate_groups.iter().enumerate() {
            let mut checks = Vec::new();
            for cand in group {
                let q = shell_single_quote(cand);
                checks.push(format!(
                    "if {prefix} image inspect {q} >/dev/null 2>&1; then printf 'HIT:{idx}=%s\\n' {q}; continue; fi"
                ));
            }
            if !checks.is_empty() {
                // Use a tiny shell loop with break on first hit for this group
                let mut per_group = format!("for _c in");
                for cand in group {
                    per_group.push(' ');
                    per_group.push_str(&shell_single_quote(cand));
                }
                per_group.push_str(&format!(
                    "; do if {prefix} image inspect \"$_c\" >/dev/null 2>&1; then printf 'HIT:{idx}=%s\\n' \"$_c\"; break; fi; done"
                ));
                lines.push(per_group);
            }
        }
        let script = lines.join("\n");
        let mut cmd = build_ssh_base_command(host, auth, &script).map_err(|e| e.to_string())?;
        cmd.stdin(std::process::Stdio::null());
        let output = tokio::time::timeout(Duration::from_secs(10), cmd.output())
            .await
            .map_err(|_| "远端镜像缓存探测超时（10s）".to_string())?
            .map_err(|e| format!("执行 ssh 探测本地镜像失败: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(format!("远端镜像缓存探测失败: {stderr}"));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut results = vec![None; candidate_groups.len()];
        for line in stdout.lines() {
            if let Some(rest) = line.trim().strip_prefix("HIT:") {
                if let Some((idx_str, matched)) = rest.split_once('=') {
                    if let Ok(idx) = idx_str.parse::<usize>() {
                        if idx < results.len() {
                            results[idx] = Some(matched.to_string());
                        }
                    }
                }
            }
        }
        return Ok(results);
    }

    let mut results = vec![None; candidate_groups.len()];
    for (idx, group) in candidate_groups.iter().enumerate() {
        for cand in group {
            let mut cmd = Command::new("docker");
            if let Some(host) = docker_host {
                cmd.env("DOCKER_HOST", host);
            } else {
                cmd.env_remove("DOCKER_HOST");
            }
            if let Some(ctx) = auth {
                ctx.apply_to_command(&mut cmd);
            }
            cmd.args(["image", "inspect", cand]);
            let ok = tokio::time::timeout(Duration::from_secs(8), cmd.output())
                .await
                .ok()
                .and_then(|r| r.ok())
                .is_some_and(|o| o.status.success());
            if ok {
                results[idx] = Some(cand.clone());
                break;
            }
        }
    }
    Ok(results)
}

/// 在目标执行环境上安全拉取单个镜像（使用隔离临时认证目录，绝不污染宿主机全局配置；180 秒超时）。
pub async fn pull_image_on_target(
    docker_host: Option<&str>,
    auth: Option<&DockerAuthContext>,
    adapter: RuntimeAdapter,
    image: &str,
    registry_auth: Option<(&str, &str, &str)>,
) -> Result<String, String> {
    let _local_guard: Option<DockerAuthContext>;
    let effective_auth = match auth {
        Some(ctx) => Some(ctx),
        None => {
            let ctx = DockerAuthContext::from_material(DockerAuthMaterial::LocalConfig)
                .map_err(|e| format!("创建临时 DOCKER_CONFIG 失败: {e}"))?;
            _local_guard = Some(ctx);
            _local_guard.as_ref()
        }
    };

    if adapter.is_ssh_cli() {
        let host = docker_host
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "ssh_cli 模式缺少 docker_host".to_string())?;
        let action_args = vec!["pull".to_string(), image.to_string()];
        if let Some((reg, user, pass)) = registry_auth {
            let remote_script =
                build_ssh_cli_ephemeral_auth_script(adapter, reg, user, &action_args)?;
            let mut cmd =
                build_ssh_base_command(host, effective_auth, &remote_script).map_err(|e| e.to_string())?;
            cmd.stdin(std::process::Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|e| format!("启动远端镜像拉取失败: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                use tokio::io::AsyncWriteExt;
                let _ = stdin.write_all(pass.as_bytes()).await;
                let _ = stdin.write_all(b"\n").await;
            }
            let output = tokio::time::timeout(Duration::from_secs(180), child.wait_with_output())
                .await
                .map_err(|_| format!("拉取镜像 '{image}' 超时（180s）"))?
                .map_err(|e| format!("等待远端拉取失败: {e}"))?;
            if output.status.success() {
                return Ok(format!("已拉取镜像 {image}"));
            }
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if err.is_empty() {
                format!("拉取失败 exit {}", output.status)
            } else {
                err
            });
        } else {
            let (ssh_args, _) = build_ssh_cli_argv(host, adapter, &action_args)?;
            let mut cmd = Command::new("ssh");
            if let Some(cfg) = effective_auth.and_then(|a| a.ssh_config_path()) {
                cmd.arg("-F").arg(cfg);
            }
            cmd.args(&ssh_args);
            if let Some(ctx) = effective_auth {
                ctx.apply_to_command(&mut cmd);
            }
            cmd.stdin(std::process::Stdio::null());
            let output = tokio::time::timeout(Duration::from_secs(180), cmd.output())
                .await
                .map_err(|_| format!("拉取镜像 '{image}' 超时（180s）"))?
                .map_err(|e| format!("执行 ssh 拉取失败: {e}"))?;
            if output.status.success() {
                return Ok(format!("已拉取镜像 {image}"));
            }
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if err.is_empty() {
                format!("拉取失败 exit {}", output.status)
            } else {
                err
            });
        }
    }

    if let Some((reg, user, pass)) = registry_auth {
        let mut login_cmd = Command::new("docker");
        if let Some(host) = docker_host {
            login_cmd.env("DOCKER_HOST", host);
        } else {
            login_cmd.env_remove("DOCKER_HOST");
        }
        if let Some(ctx) = effective_auth {
            ctx.apply_to_command(&mut login_cmd);
        }
        login_cmd.args(["login", reg, "-u", user, "--password-stdin"]);
        login_cmd.stdin(std::process::Stdio::piped());
        let mut child = login_cmd
            .spawn()
            .map_err(|e| format!("启动 docker login 失败: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(pass.as_bytes()).await;
            let _ = stdin.write_all(b"\n").await;
        }
        let login_out = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
            .await
            .map_err(|_| "docker login 超时（20s）".to_string())?
            .map_err(|e| format!("docker login 失败: {e}"))?;
        if !login_out.status.success() {
            let err = String::from_utf8_lossy(&login_out.stderr).trim().to_string();
            return Err(format!("仓库登录失败: {err}"));
        }
    }

    let mut pull_cmd = Command::new("docker");
    if let Some(host) = docker_host {
        pull_cmd.env("DOCKER_HOST", host);
    } else {
        pull_cmd.env_remove("DOCKER_HOST");
    }
    if let Some(ctx) = effective_auth {
        ctx.apply_to_command(&mut pull_cmd);
    }
    pull_cmd.args(["pull", image]);
    let pull_out = tokio::time::timeout(Duration::from_secs(180), pull_cmd.output())
        .await
        .map_err(|_| format!("拉取镜像 '{image}' 超时（180s）"))?
        .map_err(|e| format!("执行 docker pull 失败: {e}"))?;
    if pull_out.status.success() {
        Ok(format!("已拉取镜像 {image}"))
    } else {
        let err = String::from_utf8_lossy(&pull_out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("拉取失败 exit {}", pull_out.status)
        } else {
            friendly_docker_error(&err, docker_host.is_some())
        })
    }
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
            assert!(ctx.ssh_config_path().is_none());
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
            assert_eq!(ctx.ssh_config_path(), Some(cfg_path.as_path()));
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

    #[test]
    fn test_parse_ssh_docker_host_and_rejects_injection() {
        let t1 = parse_ssh_docker_host("ssh://ops@10.240.125.113:2222").unwrap();
        assert_eq!(t1.user.as_deref(), Some("ops"));
        assert_eq!(t1.host, "10.240.125.113");
        assert_eq!(t1.port, Some(2222));

        let t2 = parse_ssh_docker_host("ssh://[::1]:22").unwrap();
        assert_eq!(t2.host, "::1");
        assert_eq!(t2.port, Some(22));

        assert!(parse_ssh_docker_host("tcp://10.0.0.1:2376").is_err());
        assert!(parse_ssh_docker_host("ssh://-oProxyCommand=id@10.0.0.1").is_err());
        assert!(parse_ssh_docker_host("ssh://ops@-oProxyCommand=id").is_err());
        assert!(parse_ssh_docker_host("ssh://ops@10.0.0.1/extra").is_err());
        assert!(parse_ssh_docker_host("ssh://ops@10.0.0.1;id").is_err());
        assert!(parse_ssh_docker_host("ssh://ops@10.0.0.1:0").is_err());
    }

    #[test]
    fn test_build_ssh_cli_argv_whitelist_and_strict_quoting() {
        let args = vec![
            "run".to_string(),
            "-d".to_string(),
            "-e".to_string(),
            "MSG=hello 'world' $(id) `uname`; rm -rf /".to_string(),
        ];

        for (adapter, prefix) in [
            (RuntimeAdapter::SshCliDocker, "docker "),
            (RuntimeAdapter::SshCliPodman, "podman "),
            (RuntimeAdapter::SshCliSudoDocker, "sudo -n docker "),
            (RuntimeAdapter::SshCliSudoPodman, "sudo -n podman "),
        ] {
            let (ssh_args, remote_cmd) =
                build_ssh_cli_argv("ssh://deploy@10.0.0.9:2222", adapter, &args).unwrap();
            assert!(remote_cmd.starts_with(prefix));
            assert!(remote_cmd.contains("'MSG=hello '\\''world'\\'' $(id) `uname`; rm -rf /'"));
            assert_eq!(
                &ssh_args[..5],
                &["-o", "ConnectTimeout=10", "-p", "2222", "--"]
            );
            assert_eq!(ssh_args[5], "deploy@10.0.0.9");
        }

        // Reject non ssh_cli_* adapters
        assert!(build_ssh_cli_argv("ssh://deploy@10.0.0.9", RuntimeAdapter::DockerSocket, &args).is_err());
    }

    #[test]
    fn test_parse_ssh_probe_output_and_matrix_diagnostics() {
        // 1. Docker direct with dial-stdio -> docker_socket
        let raw_docker = "REMOTE_USER=ubuntu\nREMOTE_GROUPS=ubuntu docker\nDOCKER_BIN=/usr/bin/docker\nDOCKER_CLI_VER=Docker version 26.1.5\nDOCKER_SOCK_EXISTS=1\nDOCKER_SOCK_OWNER=root:docker:srw-rw----\nDOCKER_DIAL_STDIO=1\nDOCKER_DIRECT_OK=1\nDOCKER_SERVER_VER=26.1.5\nDOCKER_SUDO_OK=0\nPODMAN_BIN=\n";
        let out = diagnose_ssh_probe(
            "ssh://ubuntu@10.0.0.1",
            RuntimeAdapter::Auto,
            Ok(parse_ssh_probe_output(raw_docker)),
        );
        assert!(out.ok);
        assert_eq!(out.version.as_deref(), Some("26.1.5"));
        assert_eq!(out.diagnostics.recommended_adapter.as_deref(), Some("docker_socket"));
        assert_eq!(out.diagnostics.effective_adapter.as_deref(), Some("docker_socket"));

        // 2. Docker without dial-stdio -> ssh_cli_docker
        let mut snap2 = parse_ssh_probe_output(raw_docker);
        snap2.docker_dial_stdio = false;
        let out2 = diagnose_ssh_probe("ssh://ubuntu@10.0.0.1", RuntimeAdapter::Auto, Ok(snap2));
        assert!(out2.ok);
        assert_eq!(out2.diagnostics.recommended_adapter.as_deref(), Some("ssh_cli_docker"));

        // 3. Docker no group, NOPASSWD sudo available -> ssh_cli_sudo_docker
        let snap3 = SshProbeSnapshot {
            remote_user: "ops".into(),
            remote_groups: vec!["ops".into()],
            docker_bin: "/usr/bin/docker".into(),
            docker_cli_ver: "Docker version 24.0.9".into(),
            docker_sock_exists: true,
            docker_sock_owner: "root:root:srw-rw----".into(),
            docker_direct_ok: false,
            docker_direct_err: "permission denied while trying to connect".into(),
            docker_sudo_ok: true,
            docker_sudo_ver: "24.0.9".into(),
            ..Default::default()
        };
        let out3 = diagnose_ssh_probe("ssh://ops@10.0.0.2", RuntimeAdapter::Auto, Ok(snap3));
        assert!(out3.ok);
        assert_eq!(out3.diagnostics.recommended_adapter.as_deref(), Some("ssh_cli_sudo_docker"));

        // 4. Docker no group (root:root), no sudo -> fail + 4-step docker group fix command
        let snap4 = SshProbeSnapshot {
            remote_user: "ops".into(),
            remote_groups: vec!["ops".into()],
            docker_bin: "/usr/bin/docker".into(),
            docker_cli_ver: "Docker version 24.0.9".into(),
            docker_sock_exists: true,
            docker_sock_owner: "root:root:srw-rw----".into(),
            docker_direct_ok: false,
            docker_direct_err: "permission denied".into(),
            docker_sudo_ok: false,
            ..Default::default()
        };
        let out4 = diagnose_ssh_probe("ssh://ops@10.0.0.2", RuntimeAdapter::Auto, Ok(snap4));
        assert!(!out4.ok);
        assert!(out4.diagnostics.fix_commands.iter().any(|f| f.command.contains("groupadd -f docker")));

        // 5. Docker dockerroot group missing -> fail + dockerroot fix
        let snap5 = SshProbeSnapshot {
            remote_user: "ops".into(),
            remote_groups: vec!["ops".into()],
            docker_bin: "/usr/bin/docker".into(),
            docker_cli_ver: "Docker version 20.10.24".into(),
            docker_sock_exists: true,
            docker_sock_owner: "root:dockerroot:srw-rw----".into(),
            docker_direct_ok: false,
            docker_direct_err: "permission denied".into(),
            ..Default::default()
        };
        let out5 = diagnose_ssh_probe("ssh://ops@10.0.0.2", RuntimeAdapter::Auto, Ok(snap5));
        assert!(!out5.ok);
        assert!(out5.diagnostics.fix_commands.iter().any(|f| f.command.contains("usermod -aG dockerroot ops")));

        // 6. Podman 4.x rootless without socket, linger=no -> ssh_cli_podman + linger warning
        let snap6 = SshProbeSnapshot {
            remote_user: "poduser".into(),
            remote_groups: vec!["poduser".into()],
            podman_bin: "/usr/bin/podman".into(),
            podman_ver: "podman version 4.9.3".into(),
            podman_dial_stdio: true,
            podman_direct_ok: true,
            podman_info_ver: "4.9.3".into(),
            podman_socket_active: false,
            podman_linger: "no".into(),
            ..Default::default()
        };
        let out6 = diagnose_ssh_probe("ssh://poduser@10.0.0.3", RuntimeAdapter::Auto, Ok(snap6.clone()));
        assert!(out6.ok);
        assert_eq!(out6.diagnostics.recommended_adapter.as_deref(), Some("ssh_cli_podman"));
        assert!(out6.diagnostics.checks.iter().any(|c| c.key == "podman_linger" && c.status == "warn"));
        assert!(out6.diagnostics.fix_commands.iter().any(|f| f.command.contains("enable-linger poduser")));

        // 7. Podman 4.x with podman-docker + podman.socket -> docker_socket
        let mut snap7 = snap6.clone();
        snap7.docker_bin = "/usr/bin/docker".into();
        snap7.docker_cli_ver = "podman version 4.9.3".into();
        snap7.docker_dial_stdio = true;
        snap7.docker_direct_ok = true;
        snap7.podman_socket_active = true;
        snap7.podman_linger = "yes".into();
        let out7 = diagnose_ssh_probe("ssh://poduser@10.0.0.3", RuntimeAdapter::Auto, Ok(snap7));
        assert!(out7.ok);
        assert_eq!(out7.diagnostics.recommended_adapter.as_deref(), Some("docker_socket"));

        // 8. Podman 3.x without dial-stdio -> ssh_cli_podman
        let snap8 = SshProbeSnapshot {
            remote_user: "root".into(),
            remote_groups: vec!["root".into()],
            podman_bin: "/usr/bin/podman".into(),
            podman_ver: "podman version 3.4.4".into(),
            podman_dial_stdio: false,
            podman_direct_ok: true,
            podman_info_ver: "3.4.4".into(),
            ..Default::default()
        };
        let out8 = diagnose_ssh_probe("ssh://root@10.0.0.4", RuntimeAdapter::Auto, Ok(snap8));
        assert!(out8.ok);
        assert_eq!(out8.diagnostics.recommended_adapter.as_deref(), Some("ssh_cli_podman"));

        // 9. Neither docker nor podman installed -> fail with install guide
        let snap9 = SshProbeSnapshot {
            remote_user: "root".into(),
            remote_groups: vec!["root".into()],
            ..Default::default()
        };
        let out9 = diagnose_ssh_probe("ssh://root@10.0.0.5", RuntimeAdapter::Auto, Ok(snap9));
        assert!(!out9.ok);
        assert!(out9.diagnostics.fix_commands.iter().any(|f| f.command.contains("get.docker.com")));

        // 10. SSH failed without username in DOCKER_HOST -> fail + ssh://root@... suggestion
        let out10 = diagnose_ssh_probe(
            "ssh://10.240.125.113",
            RuntimeAdapter::Auto,
            Err("Permission denied (publickey).".to_string()),
        );
        assert!(!out10.ok);
        assert!(out10.diagnostics.fix_commands.iter().any(|f| f.command == "ssh://root@10.240.125.113"));

        // 11. Explicit docker_socket on host supporting only ssh_cli_podman -> fail + recommends switch
        let out11 = diagnose_ssh_probe("ssh://poduser@10.0.0.3", RuntimeAdapter::DockerSocket, Ok(snap6));
        assert!(!out11.ok);
        assert!(out11.message.contains("ssh_cli_podman"));
        assert_eq!(out11.diagnostics.recommended_adapter.as_deref(), Some("ssh_cli_podman"));
        assert!(out11.diagnostics.effective_adapter.is_none());
    }

    #[test]
    fn test_build_ssh_cli_ephemeral_auth_script_isolation_and_cleanup() {
        let push_args = vec!["push".to_string(), "reg.example.com/team/app:v1".to_string()];
        let docker_script = build_ssh_cli_ephemeral_auth_script(
            RuntimeAdapter::SshCliDocker,
            "reg.example.com",
            "ci-bot",
            &push_args,
        )
        .unwrap();
        assert!(docker_script.contains("chmod 700 \"$TMP_CFG\""));
        assert!(docker_script.contains("trap 'sudo -n rm -rf \"$TMP_CFG\" 2>/dev/null || rm -rf \"$TMP_CFG\"' EXIT"));
        assert!(docker_script.contains("docker --config \"$TMP_CFG\" login -u 'ci-bot' --password-stdin 'reg.example.com'"));
        assert!(docker_script.contains("docker --config \"$TMP_CFG\" 'push' 'reg.example.com/team/app:v1'"));

        let sudo_podman_script = build_ssh_cli_ephemeral_auth_script(
            RuntimeAdapter::SshCliSudoPodman,
            "reg.example.com",
            "ci-bot",
            &["pull".to_string(), "reg.example.com/team/app:v1".to_string()],
        )
        .unwrap();
        assert!(sudo_podman_script.contains("sudo -n podman login --authfile \"$TMP_CFG/auth.json\" -u 'ci-bot' --password-stdin 'reg.example.com'"));
        assert!(sudo_podman_script.contains("sudo -n podman 'pull' --authfile \"$TMP_CFG/auth.json\" 'reg.example.com/team/app:v1'"));

        assert!(build_ssh_cli_ephemeral_auth_script(
            RuntimeAdapter::DockerSocket,
            "reg.example.com",
            "ci-bot",
            &push_args,
        )
        .is_err());
    }
}
