//! 执行环境跟随 SunMao 自己的部署环境。
//!
//! 不点名时：有 Kubernetes 就用当前集群；只有 Docker 时用本机 Docker；
//! 两者都没有时用主机。Kubernetes 和 Docker 同时存在时先用集群。
//! 本地 Docker 与远程 Docker 属于 Docker 档，只在没有集群或流水线点名时使用。

use crate::log_capture::LogCapture;
use tokio::process::Command;

pub use sunmao_plan::{
    parse_kind, plan_container_run, plan_docker_login, plan_image_build, plan_shell_run,
    redact_docker_host, registry_of_image, select_runtime, DeploymentCapabilities, DockerRunPlan,
    EnvKind, ExecutionEnvironment, RuntimeChoice,
};

/// 执行已经计划好的 docker 命令，并把选择的环境写进日志。
pub async fn run_planned(plan: &DockerRunPlan, log: &mut LogCapture) -> anyhow::Result<std::process::Output> {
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
    cmd.args(&plan.args);
    cmd.output()
        .await
        .map_err(|err| anyhow::anyhow!("Failed to execute docker: {err}"))
}

/// 执行 docker 命令，并把机密从标准输入送入。日志不记录机密内容。
pub async fn run_with_secret_stdin(
    plan: &DockerRunPlan,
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
