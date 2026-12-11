//! 不依赖数据库、Docker 或 Kubernetes 的流水线判断。
//!
//! 执行环境选择、检出日志脱敏、打印用的参数替换，以及 if/while 的比较条件。

use std::collections::HashMap;

pub mod image;
pub use image::*;

/// 容器集群种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvKind {
    InClusterKubernetes,
    Kubernetes,
    DockerHost,
}

/// 容器节点认证模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerAuthMode {
    Local,
    None,
    Tls,
    Ssh,
    SshHost,
}

impl DockerAuthMode {
    pub fn is_ssh(self) -> bool {
        matches!(self, Self::Ssh | Self::SshHost)
    }
}

/// 容器主机执行传输适配器白名单。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RuntimeAdapter {
    #[default]
    Auto,
    DockerSocket,
    SshCliDocker,
    SshCliPodman,
    SshCliSudoDocker,
    SshCliSudoPodman,
}

impl RuntimeAdapter {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::DockerSocket => "docker_socket",
            Self::SshCliDocker => "ssh_cli_docker",
            Self::SshCliPodman => "ssh_cli_podman",
            Self::SshCliSudoDocker => "ssh_cli_sudo_docker",
            Self::SshCliSudoPodman => "ssh_cli_sudo_podman",
        }
    }

    pub fn is_ssh_cli(&self) -> bool {
        matches!(
            self,
            Self::SshCliDocker | Self::SshCliPodman | Self::SshCliSudoDocker | Self::SshCliSudoPodman
        )
    }

    pub fn ssh_cli_prefix(&self) -> Option<&'static [&'static str]> {
        match self {
            Self::SshCliDocker => Some(&["docker"]),
            Self::SshCliPodman => Some(&["podman"]),
            Self::SshCliSudoDocker => Some(&["sudo", "-n", "docker"]),
            Self::SshCliSudoPodman => Some(&["sudo", "-n", "podman"]),
            Self::Auto | Self::DockerSocket => None,
        }
    }

    /// 结合显式配置、最近探测推荐及认证模式解析最终生效适配器。
    pub fn resolve_effective(
        configured: RuntimeAdapter,
        recommended: Option<RuntimeAdapter>,
        auth_mode: DockerAuthMode,
    ) -> RuntimeAdapter {
        if configured != Self::Auto {
            if configured.is_ssh_cli() && !auth_mode.is_ssh() {
                return Self::DockerSocket;
            }
            return configured;
        }
        if !auth_mode.is_ssh() {
            return Self::DockerSocket;
        }
        match recommended {
            Some(rec) if rec != Self::Auto => rec,
            _ => Self::DockerSocket,
        }
    }
}

/// 解析数据库或请求中的 runtime_adapter 白名单。
pub fn parse_runtime_adapter(raw: &str) -> Result<RuntimeAdapter, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => Ok(RuntimeAdapter::Auto),
        "docker_socket" => Ok(RuntimeAdapter::DockerSocket),
        "ssh_cli_docker" => Ok(RuntimeAdapter::SshCliDocker),
        "ssh_cli_podman" => Ok(RuntimeAdapter::SshCliPodman),
        "ssh_cli_sudo_docker" => Ok(RuntimeAdapter::SshCliSudoDocker),
        "ssh_cli_sudo_podman" => Ok(RuntimeAdapter::SshCliSudoPodman),
        other => Err(format!(
            "unknown runtime_adapter '{other}': must be auto, docker_socket, ssh_cli_docker, ssh_cli_podman, ssh_cli_sudo_docker or ssh_cli_sudo_podman"
        )),
    }
}

/// 已登记的容器集群 / 算力节点（规划输入）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionEnvironment {
    pub name: String,
    pub kind: EnvKind,
    pub docker_host: Option<String>,
    pub auth_mode: DockerAuthMode,
    pub runtime_adapter: RuntimeAdapter,
    pub recommended_adapter: Option<RuntimeAdapter>,
    pub credential_id: Option<String>,
    pub ssh_host_id: Option<String>,
    pub k8s_namespace: Option<String>,
    pub roles: Vec<String>,
    pub allowed_namespaces: Vec<String>,
    pub workspace_mode: String,
    pub enabled: bool,
    pub is_default: bool,
}

pub type ContainerClusterPlan = ExecutionEnvironment;

impl ExecutionEnvironment {
    pub fn has_role(&self, role: &str) -> bool {
        self.roles.is_empty() || self.roles.iter().any(|r| r == role)
    }

    pub fn is_k8s(&self) -> bool {
        matches!(self.kind, EnvKind::InClusterKubernetes | EnvKind::Kubernetes)
    }
}

/// 一次容器操作命令计划。`docker_host` 为 None 时使用本机 Docker。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerRunPlan {
    pub docker_host: Option<String>,
    pub adapter: RuntimeAdapter,
    pub args: Vec<String>,
}

/// 解析数据库里的 kind 文本。
pub fn parse_kind(kind: &str) -> Result<EnvKind, String> {
    match kind {
        "in_cluster_kubernetes" => Ok(EnvKind::InClusterKubernetes),
        "kubernetes" => Ok(EnvKind::Kubernetes),
        "docker_host" | "local_docker" | "remote_docker" => Ok(EnvKind::DockerHost),
        other => Err(format!("unknown container cluster kind: {other}")),
    }
}

/// 解析数据库里的 auth_mode 文本。
pub fn parse_auth_mode(mode: &str) -> Result<DockerAuthMode, String> {
    match mode {
        "local" => Ok(DockerAuthMode::Local),
        "none" | "" | "kubeconfig" | "service_account" => Ok(DockerAuthMode::None),
        "tls" => Ok(DockerAuthMode::Tls),
        "ssh" => Ok(DockerAuthMode::Ssh),
        "ssh_host" => Ok(DockerAuthMode::SshHost),
        other => Err(format!("unknown container cluster auth_mode: {other}")),
    }
}

/// SunMao 进程当前能用的运行位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeploymentCapabilities {
    pub kubernetes: bool,
    pub local_docker: bool,
}

/// 一步实际使用的执行位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeChoice {
    Kubernetes {
        name: Option<String>,
        credential_id: Option<String>,
        namespace: Option<String>,
    },
    LocalDocker,
    RemoteDocker {
        name: String,
        docker_host: String,
        auth_mode: DockerAuthMode,
        runtime_adapter: RuntimeAdapter,
        credential_id: Option<String>,
    },
    Host,
}

/// 按流水线点名（build_cluster）和 SunMao 自身部署环境选出构建执行位置。
pub fn select_runtime(
    requested: Option<&str>,
    environments: &[ExecutionEnvironment],
    capabilities: DeploymentCapabilities,
) -> Result<RuntimeChoice, String> {
    let requested = requested.map(str::trim).filter(|name| !name.is_empty());
    if let Some(name) = requested {
        if let Some(env) = environments.iter().find(|env| env.name == name) {
            if !env.enabled {
                return Err(format!("container cluster '{name}' is disabled"));
            }
            if !env.has_role("build_runner") {
                return Err(format!(
                    "container cluster '{name}' does not have 'build_runner' role"
                ));
            }
            if env.kind == EnvKind::InClusterKubernetes && !capabilities.kubernetes {
                return Err(format!(
                    "container cluster '{name}' (in_cluster_kubernetes) 要求控制面运行在 Kubernetes 集群内"
                ));
            }
            if env.kind == EnvKind::DockerHost
                && env.auth_mode == DockerAuthMode::Local
                && !capabilities.local_docker
            {
                return Err(format!(
                    "container cluster '{name}' (local docker) 未检测到可用本机 Docker"
                ));
            }
            return runtime_from_registered(env);
        }
        return match name {
            "host" => Ok(RuntimeChoice::Host),
            _ => Err(format!(
                "container cluster '{name}' not found — 请先前往「基础设施 → 容器集群」完成登记"
            )),
        };
    }

    if let Some(default_k8s) = environments
        .iter()
        .find(|env| env.enabled && env.is_default && env.is_k8s() && env.has_role("build_runner"))
    {
        if default_k8s.kind == EnvKind::InClusterKubernetes && !capabilities.kubernetes {
            return Err(format!(
                "默认构建集群 '{}' (in_cluster_kubernetes) 要求控制面运行在 Kubernetes 集群内",
                default_k8s.name
            ));
        }
        return runtime_from_registered(default_k8s);
    }
    if let Some(default_docker) = environments
        .iter()
        .find(|env| env.enabled && env.is_default && !env.is_k8s() && env.has_role("build_runner"))
    {
        if default_docker.auth_mode == DockerAuthMode::Local && !capabilities.local_docker {
            return Err(format!(
                "默认构建集群 '{}' (local docker) 未检测到可用本机 Docker",
                default_docker.name
            ));
        }
        return runtime_from_registered(default_docker);
    }
    Err("未配置默认构建集群：请先前往「基础设施 → 容器集群」登记集群，并勾选 build_runner 角色且设为默认构建集群".to_string())
}

fn runtime_from_registered(env: &ExecutionEnvironment) -> Result<RuntimeChoice, String> {
    match env.kind {
        EnvKind::DockerHost if env.auth_mode == DockerAuthMode::Local => {
            Ok(RuntimeChoice::LocalDocker)
        }
        EnvKind::DockerHost => {
            let docker_host = env
                .docker_host
                .as_deref()
                .map(str::trim)
                .filter(|host| !host.is_empty())
                .ok_or_else(|| {
                    format!(
                        "docker_host cluster '{}' has no docker_host endpoint",
                        env.name
                    )
                })?
                .to_string();
            let runtime_adapter = RuntimeAdapter::resolve_effective(
                env.runtime_adapter,
                env.recommended_adapter,
                env.auth_mode,
            );
            Ok(RuntimeChoice::RemoteDocker {
                name: env.name.clone(),
                docker_host,
                auth_mode: env.auth_mode,
                runtime_adapter,
                credential_id: env.credential_id.clone(),
            })
        }
        EnvKind::InClusterKubernetes => Ok(RuntimeChoice::Kubernetes {
            name: Some(env.name.clone()),
            credential_id: None,
            namespace: env.k8s_namespace.clone(),
        }),
        EnvKind::Kubernetes => {
            let cred_id = env
                .credential_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    format!(
                        "kubernetes cluster '{}' has no kubeconfig credential",
                        env.name
                    )
                })?
                .to_string();
            Ok(RuntimeChoice::Kubernetes {
                name: Some(env.name.clone()),
                credential_id: Some(cred_id),
                namespace: env.k8s_namespace.clone(),
            })
        }
    }
}

fn docker_target_from_choice(
    choice: &RuntimeChoice,
    non_docker_msg: &str,
) -> Result<(Option<String>, RuntimeAdapter), String> {
    match choice {
        RuntimeChoice::LocalDocker => Ok((None, RuntimeAdapter::DockerSocket)),
        RuntimeChoice::RemoteDocker {
            docker_host,
            runtime_adapter,
            ..
        } => Ok((Some(docker_host.clone()), *runtime_adapter)),
        RuntimeChoice::Kubernetes { .. } | RuntimeChoice::Host => {
            Err(non_docker_msg.to_string())
        }
    }
}

/// Shell 步骤自定义敏感文件只读挂载规格
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellMountSpec {
    pub host_path: String,
    pub container_path: String,
}

/// 为 shell 步骤生成容器执行计划（支持传入 `--env-file` 与只读文件挂载，杜绝 `-e KEY=SECRET` 暴露在命令行）
pub fn plan_shell_run_with_secrets(
    choice: &RuntimeChoice,
    image: &str,
    script: &str,
    workspace_host_path: Option<&str>,
    env_file_path: Option<&str>,
    file_mounts: &[ShellMountSpec],
) -> Result<DockerRunPlan, String> {
    let (docker_host, adapter) =
        docker_target_from_choice(choice, "docker plan requested for a non-docker runtime")?;

    let mut args = vec!["run".to_string(), "--rm".to_string()];
    if let Some(env_file) = env_file_path.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--env-file".to_string());
        args.push(env_file.to_string());
    }
    if matches!(choice, RuntimeChoice::LocalDocker) {
        if let Some(path) = workspace_host_path {
            args.push("-v".to_string());
            args.push(format!("{path}:/workspace"));
            args.push("-w".to_string());
            args.push("/workspace".to_string());
        }
        for fm in file_mounts {
            args.push("-v".to_string());
            args.push(format!("{}:{}:ro", fm.host_path, fm.container_path));
        }
    }
    args.push(image.to_string());
    args.push("sh".to_string());
    args.push("-c".to_string());
    args.push(script.to_string());

    Ok(DockerRunPlan {
        docker_host,
        adapter,
        args,
    })
}

/// 为 shell 步骤生成容器执行计划。远程环境必须带 docker_host。
pub fn plan_shell_run(
    choice: &RuntimeChoice,
    image: &str,
    script: &str,
    workspace_host_path: Option<&str>,
) -> Result<DockerRunPlan, String> {
    plan_shell_run_with_secrets(choice, image, script, workspace_host_path, None, &[])
}

/// 幂等容器部署规格
#[derive(Debug, Clone)]
pub struct ContainerDeploySpec {
    pub image: String,
    pub container_name: String,
    pub ports: Vec<String>,
    pub env: HashMap<String, String>,
    pub volumes: Vec<String>,
    pub network: Option<String>,
    pub restart_policy: String,
    pub pull_policy: String,
    pub extra_args: Vec<String>,
}

/// 幂等容器部署有序命令计划
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerDeployPlans {
    pub pull: DockerRunPlan,
    pub image_inspect: DockerRunPlan,
    pub remove_old: DockerRunPlan,
    pub run: DockerRunPlan,
    pub inspect: DockerRunPlan,
    pub logs: DockerRunPlan,
}

/// 生成幂等容器部署计划（先拉取、再清理同名旧容器、再带完整配置启动与状态验活）。只适用于 Docker 档。
pub fn plan_container_deploy(
    choice: &RuntimeChoice,
    spec: &ContainerDeploySpec,
) -> Result<ContainerDeployPlans, String> {
    let (docker_host, adapter) =
        docker_target_from_choice(choice, "container deploy requires the docker tier")?;
    if spec.image.trim().is_empty() {
        return Err("container_deploy requires a non-empty image".to_string());
    }
    if spec.container_name.trim().is_empty() {
        return Err("container_deploy requires a non-empty container_name".to_string());
    }
    let restart = if spec.restart_policy.trim().is_empty() {
        "unless-stopped"
    } else {
        spec.restart_policy.trim()
    };
    if !matches!(restart, "no" | "on-failure" | "always" | "unless-stopped") {
        return Err(format!("invalid restart_policy '{restart}'"));
    }
    let pull_policy = if spec.pull_policy.trim().is_empty() {
        "always"
    } else {
        spec.pull_policy.trim()
    };
    if !matches!(pull_policy, "always" | "if_not_present" | "never") {
        return Err(format!("invalid pull_policy '{pull_policy}'"));
    }

    let mut run_args = vec![
        "run".to_string(),
        "-d".to_string(),
        "--name".to_string(),
        spec.container_name.clone(),
        "--restart".to_string(),
        restart.to_string(),
    ];
    for p in &spec.ports {
        let t = p.trim();
        if !t.is_empty() {
            run_args.push("-p".to_string());
            run_args.push(t.to_string());
        }
    }
    let mut env_keys: Vec<&String> = spec.env.keys().collect();
    env_keys.sort();
    for k in env_keys {
        let val = &spec.env[k];
        run_args.push("-e".to_string());
        run_args.push(format!("{k}={val}"));
    }
    for v in &spec.volumes {
        let t = v.trim();
        if !t.is_empty() {
            run_args.push("-v".to_string());
            run_args.push(t.to_string());
        }
    }
    if let Some(net) = spec.network.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        run_args.push("--network".to_string());
        run_args.push(net.to_string());
    }
    for arg in &spec.extra_args {
        let t = arg.trim();
        if !t.is_empty() {
            run_args.push(t.to_string());
        }
    }
    run_args.push(spec.image.clone());

    Ok(ContainerDeployPlans {
        pull: DockerRunPlan {
            docker_host: docker_host.clone(),
            adapter,
            args: vec!["pull".to_string(), spec.image.clone()],
        },
        image_inspect: DockerRunPlan {
            docker_host: docker_host.clone(),
            adapter,
            args: vec!["image".to_string(), "inspect".to_string(), spec.image.clone()],
        },
        remove_old: DockerRunPlan {
            docker_host: docker_host.clone(),
            adapter,
            args: vec!["rm".to_string(), "-f".to_string(), spec.container_name.clone()],
        },
        run: DockerRunPlan {
            docker_host: docker_host.clone(),
            adapter,
            args: run_args,
        },
        inspect: DockerRunPlan {
            docker_host: docker_host.clone(),
            adapter,
            args: vec![
                "inspect".to_string(),
                "-f".to_string(),
                "{{.State.Running}} {{.State.ExitCode}}".to_string(),
                spec.container_name.clone(),
            ],
        },
        logs: DockerRunPlan {
            docker_host,
            adapter,
            args: vec![
                "logs".to_string(),
                "--tail".to_string(),
                "50".to_string(),
                spec.container_name.clone(),
            ],
        },
    })
}

/// 把镜像作为长期容器启动。只适用于 Docker 档。
pub fn plan_container_run(
    choice: &RuntimeChoice,
    image: &str,
    container_name: &str,
) -> Result<DockerRunPlan, String> {
    let (docker_host, adapter) =
        docker_target_from_choice(choice, "container deploy requires the docker tier")?;
    Ok(DockerRunPlan {
        docker_host,
        adapter,
        args: vec![
            "run".to_string(),
            "-d".to_string(),
            "--name".to_string(),
            container_name.to_string(),
            image.to_string(),
        ],
    })
}

/// 在 Docker 档里构建并推送镜像。返回 build 与 push 两条命令。
pub fn plan_image_build(
    choice: &RuntimeChoice,
    dockerfile: &str,
    context: &str,
    destination: &str,
) -> Result<(DockerRunPlan, DockerRunPlan), String> {
    let (docker_host, adapter) =
        docker_target_from_choice(choice, "image build requires the docker tier or kubernetes")?;
    if adapter.is_ssh_cli() {
        return Err(format!(
            "image_build 暂不支持 {} 模式（需要传输本地构建上下文），请改用 Kubernetes (Kaniko) 或将执行环境升级为 docker_socket 模式",
            adapter.as_str()
        ));
    }
    let build = DockerRunPlan {
        docker_host: docker_host.clone(),
        adapter,
        args: vec![
            "build".to_string(),
            "-f".to_string(),
            dockerfile.to_string(),
            "-t".to_string(),
            destination.to_string(),
            context.to_string(),
        ],
    };
    let push = DockerRunPlan {
        docker_host,
        adapter,
        args: vec!["push".to_string(), destination.to_string()],
    };
    Ok((build, push))
}

/// 登录命令从标准输入读口令，参数里不放口令。
pub fn plan_docker_login(
    choice: &RuntimeChoice,
    registry: &str,
    username: &str,
) -> Result<DockerRunPlan, String> {
    let (docker_host, adapter) =
        docker_target_from_choice(choice, "docker login requires the docker tier")?;
    Ok(DockerRunPlan {
        docker_host,
        adapter,
        args: vec![
            "login".to_string(),
            registry.to_string(),
            "-u".to_string(),
            username.to_string(),
            "--password-stdin".to_string(),
        ],
    })
}

/// 从 `registry/org/app:tag` 取出仓库主机。Docker Hub 的短名返回 None。
pub fn registry_of_image(destination: &str) -> Option<&str> {
    let host = destination.split('/').next()?;
    if host.contains('.') || host.contains(':') || host == "localhost" {
        Some(host)
    } else {
        None
    }
}

pub fn redact_docker_host(host: &str) -> String {
    if let Some(scheme_end) = host.find("://") {
        let rest = &host[scheme_end + 3..];
        if let Some(at) = rest.find('@') {
            return format!("{}://{}", &host[..scheme_end], &rest[at + 1..]);
        }
    }
    host.to_string()
}

/// 去掉 `https://user:token@host/...` 里的用户信息，避免检出日志带出凭证。
/// `git clone` 检出指定分支的参数。调用方负责凭证注入和日志脱敏。
pub fn git_clone_args(url: &str, branch: &str, target_dir: &str) -> Vec<String> {
    vec![
        "clone".to_string(),
        "--depth".to_string(),
        "1".to_string(),
        "--branch".to_string(),
        branch.to_string(),
        "--single-branch".to_string(),
        url.to_string(),
        target_dir.to_string(),
    ]
}

/// while 在每次判断前写入 `loop_index`。返回实际执行的序号；条件变假后停止。
pub fn while_run_indices(
    condition: &str,
    base: &HashMap<String, String>,
    max: usize,
) -> Result<Vec<usize>, String> {
    let mut index = 0usize;
    let mut ran = Vec::new();
    loop {
        let mut env = base.clone();
        env.insert("loop_index".to_string(), index.to_string());
        if !eval_legacy(condition, &env)? {
            break;
        }
        if index >= max {
            return Err(format!("while exceeded {max} iterations"));
        }
        ran.push(index);
        index += 1;
    }
    Ok(ran)
}

pub fn redact_git_url(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let rest = &url[scheme_end + 3..];
    let Some(at) = rest.find('@') else {
        return url.to_string();
    };
    format!("{}://{}", &url[..scheme_end], &rest[at + 1..])
}

/// 去掉文本里所有 `scheme://userinfo@host` 的 userinfo，并替换明确给出的 token。
pub fn redact_git_text(text: &str, token: Option<&str>) -> String {
    let mut out = text.to_string();
    if let Some(token) = token {
        if !token.is_empty() {
            out = out.replace(token, "***");
        }
    }
    redact_userinfo_text(&out)
}

fn redact_userinfo_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(rel) = text[i..].find("://") {
            let scheme_at = i + rel;
            out.push_str(&text[i..scheme_at + 3]);
            let rest = &text[scheme_at + 3..];
            if let Some(at) = rest.find('@') {
                let host = &rest[at + 1..];
                let end = host.find(char::is_whitespace).unwrap_or(host.len());
                out.push_str(&host[..end]);
                i = scheme_at + 3 + at + 1 + end;
            } else {
                i = scheme_at + 3;
            }
        } else {
            out.push_str(&text[i..]);
            break;
        }
    }
    out
}

/// 替换 `${VAR}`。支持最多 3 轮嵌套展开（如 `TAG="${COMMIT_SHA_SHORT}-${BUILD_NUMBER}"`），
/// 未定义的变量保留原样，循环引用安全终止。
pub fn substitute_env(input: &str, env: &HashMap<String, String>) -> String {
    const MAX_PASSES: usize = 3;
    let mut current = input.to_string();
    for _ in 0..MAX_PASSES {
        if !current.contains("${") {
            break;
        }
        let next = substitute_env_once(&current, env);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

fn substitute_env_once(input: &str, env: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i..].starts_with("${") {
            if let Some(end) = input[i + 2..].find('}') {
                let name = &input[i + 2..i + 2 + end];
                if is_env_name(name) {
                    if let Some(value) = env.get(name) {
                        out.push_str(value);
                    } else {
                        out.push_str(&input[i..i + 2 + end + 1]);
                    }
                    i += 2 + end + 1;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// if/while 使用的比较和真值判断。不含 `and` / `or` / 函数调用。
pub fn eval_legacy(expr: &str, env: &HashMap<String, String>) -> Result<bool, String> {
    let e = expr.trim();
    if e.is_empty() {
        return Ok(true);
    }
    if let Some(pos) = e.find("!=") {
        let left = substitute_env(&e[..pos], env);
        let right = strip_quotes(e[pos + 2..].trim());
        let right = substitute_env(&right, env);
        return Ok(left.trim() != right.trim());
    }
    if let Some(pos) = e.find("==") {
        let left = substitute_env(&e[..pos], env);
        let right = strip_quotes(e[pos + 2..].trim());
        let right = substitute_env(&right, env);
        return Ok(left.trim() == right.trim());
    }
    let value = substitute_env(e, env);
    if value.contains("${") {
        return Err(format!("unresolved variable in condition: {e}"));
    }
    let text = value.trim();
    Ok(!text.is_empty() && text != "false" && text != "0")
}

fn strip_quotes(value: &str) -> String {
    let value = value.trim();
    if (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
        || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2)
    {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(name: &str, default: bool) -> ExecutionEnvironment {
        ExecutionEnvironment {
            name: name.to_string(),
            kind: EnvKind::DockerHost,
            docker_host: None,
            auth_mode: DockerAuthMode::Local,
            runtime_adapter: RuntimeAdapter::Auto,
            recommended_adapter: None,
            credential_id: None,
            ssh_host_id: None,
            k8s_namespace: None,
            roles: vec!["build_runner".to_string(), "deploy_target".to_string()],
            allowed_namespaces: Vec::new(),
            workspace_mode: "local_hostpath".to_string(),
            enabled: true,
            is_default: default,
        }
    }

    fn remote(name: &str) -> ExecutionEnvironment {
        ExecutionEnvironment {
            name: name.to_string(),
            kind: EnvKind::DockerHost,
            docker_host: Some("tcp://10.0.0.8:2376".to_string()),
            auth_mode: DockerAuthMode::Tls,
            runtime_adapter: RuntimeAdapter::Auto,
            recommended_adapter: None,
            credential_id: Some("cred-tls".to_string()),
            ssh_host_id: None,
            k8s_namespace: None,
            roles: vec!["build_runner".to_string(), "deploy_target".to_string()],
            allowed_namespaces: Vec::new(),
            workspace_mode: "local_hostpath".to_string(),
            enabled: true,
            is_default: false,
        }
    }

    fn kube(name: &str, default: bool) -> ExecutionEnvironment {
        ExecutionEnvironment {
            name: name.to_string(),
            kind: EnvKind::Kubernetes,
            docker_host: None,
            auth_mode: DockerAuthMode::None,
            runtime_adapter: RuntimeAdapter::Auto,
            recommended_adapter: None,
            credential_id: Some("cred-kube".to_string()),
            ssh_host_id: None,
            k8s_namespace: Some("ext-ns".to_string()),
            roles: vec!["build_runner".to_string(), "deploy_target".to_string()],
            allowed_namespaces: Vec::new(),
            workspace_mode: "local_hostpath".to_string(),
            enabled: true,
            is_default: default,
        }
    }

    fn in_cluster(name: &str, default: bool) -> ExecutionEnvironment {
        ExecutionEnvironment {
            name: name.to_string(),
            kind: EnvKind::InClusterKubernetes,
            docker_host: None,
            auth_mode: DockerAuthMode::None,
            runtime_adapter: RuntimeAdapter::Auto,
            recommended_adapter: None,
            credential_id: None,
            ssh_host_id: None,
            k8s_namespace: Some("sunmao".to_string()),
            roles: vec!["build_runner".to_string(), "deploy_target".to_string()],
            allowed_namespaces: Vec::new(),
            workspace_mode: "local_hostpath".to_string(),
            enabled: true,
            is_default: default,
        }
    }

    fn caps(kubernetes: bool, local_docker: bool) -> DeploymentCapabilities {
        DeploymentCapabilities {
            kubernetes,
            local_docker,
        }
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn unnamed_fails_without_registered_default() {
        assert!(select_runtime(None, &[], caps(true, true)).is_err());
        assert!(select_runtime(None, &[], caps(false, true)).is_err());
        assert!(select_runtime(None, &[], caps(false, false)).is_err());
        let non_default = vec![in_cluster("in-cluster", false), local("lab", false)];
        assert!(select_runtime(None, &non_default, caps(true, true)).is_err());
    }

    #[test]
    fn registered_in_cluster_wins_over_default_docker() {
        let envs = vec![local("lab", true), in_cluster("in-cluster", true), remote("edge")];
        let choice = select_runtime(None, &envs, caps(true, true)).unwrap();
        assert_eq!(
            choice,
            RuntimeChoice::Kubernetes {
                name: Some("in-cluster".to_string()),
                credential_id: None,
                namespace: Some("sunmao".to_string()),
            }
        );
        assert!(select_runtime(None, &envs[..2], caps(false, true)).is_err());
    }

    #[test]
    fn named_k8s_and_disabled_env_behave_properly() {
        let mut disabled = remote("disabled-edge");
        disabled.enabled = false;
        let envs = vec![kube("ext-cluster", true), disabled];
        let k8s_choice = select_runtime(Some("ext-cluster"), &envs, caps(true, true)).unwrap();
        assert_eq!(
            k8s_choice,
            RuntimeChoice::Kubernetes {
                name: Some("ext-cluster".to_string()),
                credential_id: Some("cred-kube".to_string()),
                namespace: Some("ext-ns".to_string()),
            }
        );
        let err = select_runtime(Some("disabled-edge"), &envs, caps(true, true)).unwrap_err();
        assert!(err.contains("disabled"));

        // 无本地集群时，使用默认已登记外部 K8s
        let fallback_k8s = select_runtime(None, &envs, caps(false, false)).unwrap();
        assert_eq!(fallback_k8s, k8s_choice);
    }

    #[test]
    fn registered_local_docker_works_when_default() {
        let envs = vec![local("local-docker", true)];
        let choice = select_runtime(None, &envs, caps(false, true)).unwrap();
        assert_eq!(choice, RuntimeChoice::LocalDocker);
        assert!(select_runtime(None, &envs, caps(false, false)).is_err());
    }

    #[test]
    fn explicit_host_works_while_unregistered_magic_names_fail() {
        assert_eq!(
            select_runtime(Some("host"), &[], caps(false, false)).unwrap(),
            RuntimeChoice::Host
        );
        assert!(select_runtime(Some("kubernetes"), &[], caps(true, true)).is_err());
        assert!(select_runtime(Some("local_docker"), &[], caps(false, true)).is_err());
    }

    #[test]
    fn named_remote_is_used_even_when_cluster_exists() {
        let envs = vec![remote("edge")];
        let choice = select_runtime(Some("edge"), &envs, caps(true, true)).unwrap();
        let plan = plan_shell_run(&choice, "alpine:3.19", "echo hi", Some("/tmp/sunmao-builds/one")).unwrap();
        assert_eq!(plan.docker_host.as_deref(), Some("tcp://10.0.0.8:2376"));
        assert!(!plan.args.iter().any(|arg| arg.contains("/tmp/sunmao-builds")));
    }

    #[test]
    fn missing_name_fails() {
        assert!(select_runtime(Some("missing"), &[], caps(true, true)).is_err());
    }

    #[test]
    fn docker_image_build_plans_build_then_push() {
        let choice = RuntimeChoice::LocalDocker;
        let (build, push) = plan_image_build(&choice, "Dockerfile", ".", "example/app:1").unwrap();
        assert!(build.docker_host.is_none());
        assert_eq!(build.args[0], "build");
        assert!(build.args.iter().any(|arg| arg == "example/app:1"));
        assert_eq!(push.args, vec!["push".to_string(), "example/app:1".to_string()]);
    }

    #[test]
    fn login_plan_keeps_password_out_of_args() {
        let plan = plan_docker_login(&RuntimeChoice::LocalDocker, "registry.example", "builder").unwrap();
        assert!(plan.args.iter().any(|arg| arg == "--password-stdin"));
        assert!(!plan.args.iter().any(|arg| arg.contains("s3cret")));
        assert_eq!(registry_of_image("registry.example/app:1"), Some("registry.example"));
        assert_eq!(registry_of_image("library/app:1"), None);
    }

    #[test]
    fn git_url_and_log_drop_credentials() {
        assert_eq!(
            redact_git_url("https://oauth2:supersecret@github.com/x/y.git"),
            "https://github.com/x/y.git"
        );
        let red = redact_git_text("fatal: auth failed for supersecret\n", Some("supersecret"));
        assert!(!red.contains("supersecret"));
        assert!(red.contains("***"));
        let echoed = redact_git_text(
            "fatal: https://oauth2:supersecret@github.com/x/y.git\n",
            None,
        );
        assert!(!echoed.contains("supersecret"));
        assert!(echoed.contains("https://github.com/x/y.git"));
    }

    #[test]
    fn clone_args_pin_the_requested_branch() {
        let args = git_clone_args("https://github.com/xielforever/SunMao.git", "main", "/tmp/ws");
        assert_eq!(
            args,
            vec![
                "clone",
                "--depth",
                "1",
                "--branch",
                "main",
                "--single-branch",
                "https://github.com/xielforever/SunMao.git",
                "/tmp/ws",
            ]
        );
    }

    #[test]
    fn print_substitutes_parameters() {
        let values = env(&[("IMAGE", "registry.example/go:1")]);
        assert_eq!(
            substitute_env("go sample ${IMAGE}", &values),
            "go sample registry.example/go:1"
        );
        assert_eq!(substitute_env("keep ${MISSING}", &values), "keep ${MISSING}");
    }

    #[test]
    fn substitute_env_expands_nested_vars_and_stops_on_cycles() {
        let values = env(&[
            ("REGISTRY", "swr.cn-east-2.myhuaweicloud.com/dx_x2era"),
            ("TAG", "${COMMIT_SHA_SHORT}-${BUILD_NUMBER}"),
            ("COMMIT_SHA_SHORT", "abc12345"),
            ("BUILD_NUMBER", "42"),
        ]);
        assert_eq!(
            substitute_env("${REGISTRY}/dbhub:${TAG}", &values),
            "swr.cn-east-2.myhuaweicloud.com/dx_x2era/dbhub:abc12345-42"
        );

        let cyclic = env(&[("A", "${B}"), ("B", "${A}")]);
        let res = substitute_env("v=${A}", &cyclic);
        assert!(res == "v=${A}" || res == "v=${B}");
    }

    #[test]
    fn while_runs_once_then_stops() {
        let ran = while_run_indices(r#"${loop_index} != "1""#, &HashMap::new(), 100).unwrap();
        assert_eq!(ran, vec![0]);
    }

    #[test]
    fn if_and_while_conditions_stop() {
        assert!(!eval_legacy(r#"${SKIP} != "true""#, &env(&[("SKIP", "true")])).unwrap());
        assert!(eval_legacy(r#"${SKIP} != "true""#, &env(&[("SKIP", "false")])).unwrap());
        assert!(eval_legacy(r#"${loop_index} != "1""#, &env(&[("loop_index", "0")])).unwrap());
        assert!(!eval_legacy(r#"${loop_index} != "1""#, &env(&[("loop_index", "1")])).unwrap());
        assert!(eval_legacy(r#"${BRANCH} == "main""#, &env(&[("BRANCH", "main")])).unwrap());
        assert!(!eval_legacy(r#"${BRANCH} == "dev""#, &env(&[("BRANCH", "main")])).unwrap());
    }

    #[test]
    fn substitute_env_preserves_utf8_chinese() {
        let values = env(&[("BRANCH", "master"), ("MSG", "发布成功")]);
        assert_eq!(
            substitute_env("[branch-check] 当前是主干分支 ${BRANCH}，结果：${MSG}，保留 ${MISSING}", &values),
            "[branch-check] 当前是主干分支 master，结果：发布成功，保留 ${MISSING}"
        );
        assert!(eval_legacy(r#"${MSG} == "发布成功""#, &values).unwrap());
    }

    #[test]
    fn plan_container_deploy_builds_idempotent_ordered_commands() {
        let mut env_map = HashMap::new();
        env_map.insert("Z_KEY".to_string(), "2".to_string());
        env_map.insert("A_KEY".to_string(), "1".to_string());
        let spec = ContainerDeploySpec {
            image: "ghcr.io/example/app:v1".to_string(),
            container_name: "my-app".to_string(),
            ports: vec!["8080:80".to_string()],
            env: env_map,
            volumes: vec!["/data:/app/data:ro".to_string()],
            network: Some("app-net".to_string()),
            restart_policy: "always".to_string(),
            pull_policy: "always".to_string(),
            extra_args: vec!["--memory=512m".to_string()],
        };
        let plans = plan_container_deploy(&RuntimeChoice::LocalDocker, &spec).unwrap();
        assert_eq!(plans.pull.args, vec!["pull", "ghcr.io/example/app:v1"]);
        assert_eq!(plans.remove_old.args, vec!["rm", "-f", "my-app"]);
        assert_eq!(
            plans.run.args,
            vec![
                "run",
                "-d",
                "--name",
                "my-app",
                "--restart",
                "always",
                "-p",
                "8080:80",
                "-e",
                "A_KEY=1",
                "-e",
                "Z_KEY=2",
                "-v",
                "/data:/app/data:ro",
                "--network",
                "app-net",
                "--memory=512m",
                "ghcr.io/example/app:v1",
            ]
        );
        assert_eq!(
            plans.inspect.args,
            vec!["inspect", "-f", "{{.State.Running}} {{.State.ExitCode}}", "my-app"]
        );
        assert_eq!(plans.logs.args, vec!["logs", "--tail", "50", "my-app"]);
    }

    #[test]
    fn plan_container_deploy_rejects_non_docker_and_invalid_policies() {
        let mut spec = ContainerDeploySpec {
            image: "nginx:alpine".to_string(),
            container_name: "web".to_string(),
            ports: vec![],
            env: HashMap::new(),
            volumes: vec![],
            network: None,
            restart_policy: "invalid-policy".to_string(),
            pull_policy: "always".to_string(),
            extra_args: vec![],
        };
        assert!(plan_container_deploy(&RuntimeChoice::LocalDocker, &spec).is_err());
        spec.restart_policy = "unless-stopped".to_string();
        assert!(plan_container_deploy(&RuntimeChoice::Host, &spec).is_err());
    }

    #[test]
    fn runtime_adapter_whitelist_and_fallback_work() {
        assert_eq!(parse_runtime_adapter("").unwrap(), RuntimeAdapter::Auto);
        assert_eq!(parse_runtime_adapter("AUTO").unwrap(), RuntimeAdapter::Auto);
        assert_eq!(
            parse_runtime_adapter("docker_socket").unwrap(),
            RuntimeAdapter::DockerSocket
        );
        assert_eq!(
            parse_runtime_adapter("ssh_cli_docker").unwrap(),
            RuntimeAdapter::SshCliDocker
        );
        assert_eq!(
            parse_runtime_adapter("ssh_cli_podman").unwrap(),
            RuntimeAdapter::SshCliPodman
        );
        assert_eq!(
            parse_runtime_adapter("ssh_cli_sudo_docker").unwrap(),
            RuntimeAdapter::SshCliSudoDocker
        );
        assert_eq!(
            parse_runtime_adapter("ssh_cli_sudo_podman").unwrap(),
            RuntimeAdapter::SshCliSudoPodman
        );
        assert!(parse_runtime_adapter("bash -c id").is_err());
        assert!(parse_runtime_adapter("ssh_cli_podman;rm").is_err());

        assert_eq!(
            RuntimeAdapter::resolve_effective(
                RuntimeAdapter::Auto,
                Some(RuntimeAdapter::SshCliPodman),
                DockerAuthMode::Ssh
            ),
            RuntimeAdapter::SshCliPodman
        );
        // Existing non-SSH env falls back cleanly to docker_socket
        assert_eq!(
            RuntimeAdapter::resolve_effective(
                RuntimeAdapter::Auto,
                Some(RuntimeAdapter::SshCliPodman),
                DockerAuthMode::Tls
            ),
            RuntimeAdapter::DockerSocket
        );
        assert_eq!(
            RuntimeAdapter::resolve_effective(RuntimeAdapter::Auto, None, DockerAuthMode::Ssh),
            RuntimeAdapter::DockerSocket
        );
        // Explicit override wins for SSH
        assert_eq!(
            RuntimeAdapter::resolve_effective(
                RuntimeAdapter::SshCliSudoDocker,
                Some(RuntimeAdapter::DockerSocket),
                DockerAuthMode::Ssh
            ),
            RuntimeAdapter::SshCliSudoDocker
        );
    }

    #[test]
    fn image_build_rejects_ssh_cli_adapters_with_clear_message() {
        let choice = RuntimeChoice::RemoteDocker {
            name: "podman-node".to_string(),
            docker_host: "ssh://ops@10.0.0.2".to_string(),
            auth_mode: DockerAuthMode::Ssh,
            runtime_adapter: RuntimeAdapter::SshCliPodman,
            credential_id: Some("cred-ssh".to_string()),
        };
        let err = plan_image_build(&choice, "Dockerfile", ".", "example/app:v1").unwrap_err();
        assert!(err.contains("ssh_cli_podman"));
        assert!(err.contains("docker_socket"));
    }
}
