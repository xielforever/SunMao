//! SSH Deploy 步骤
//!
//! 面向 VM/裸机的批量滚动部署：scp 产物 + 钩子命令 + 逐台健康门禁 + 失败回滚。
//! 在 server 宿主通过系统 ssh/scp 二进制执行，私钥写入 0600 临时文件、用后即删。

use crate::log_capture::LogCapture;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use sunmao_shared::pipeline::{OnFailure, RollbackDef, RollbackScope, RollingStrategy, SshArtifact, SshHealthCheck, SshHooks};
use tokio::process::Command;
use tokio::sync::watch;

/// 单台目标主机连接配置（支持资产化主机独立端口/用户/私钥，也兼容旧共享模式）
#[derive(Debug, Clone)]
pub struct SshTargetHost {
    pub display_name: String,
    pub address: String,
    pub port: u16,
    pub user: String,
    pub private_key: String,
}

/// SSH 部署参数（字段均为已解析的全局值，per-host 变量在内部注入）
pub struct SshDeployParams {
    /// 资产化解析后的多主机目标列表（优先使用）
    pub targets: Vec<SshTargetHost>,
    /// 兼容旧模式：解密后的共享私钥内容
    pub private_key: String,
    /// 兼容旧模式：SSH 用户
    pub user: String,
    /// 兼容旧模式：目标主机列表（已展开逗号串）
    pub hosts: Vec<String>,
    pub strategy: RollingStrategy,
    pub artifact: SshArtifact,
    pub hooks: SshHooks,
    pub health_check: Option<SshHealthCheck>,
    pub on_failure: OnFailure,
    pub rollback: Option<RollbackDef>,
    /// 全局 env（用于 ${VAR} 替换，不含 per-host 变量）
    pub env: HashMap<String, String>,
    /// per-build 工作目录（artifact.src 的解析基准）
    pub work_dir: String,
}

/// 简单 ${VAR} 替换（复用与 runner 一致的规则）
fn subst(s: &str, env: &HashMap<String, String>) -> String {
    crate::dsl::expr::substitute_env(s, env)
}

/// 私钥临时文件（Drop 时删除）
struct KeyFile {
    path: std::path::PathBuf,
}

impl KeyFile {
    fn new(private_key: &str) -> anyhow::Result<Self> {
        use std::io::Write;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("sunmao-ssh-{}.key", nanos));
        let mut f = std::fs::File::create(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perm = f.metadata()?.permissions();
            perm.set_mode(0o600);
            f.set_permissions(perm)?;
        }
        let mut key = private_key.to_string();
        if !key.ends_with('\n') {
            key.push('\n');
        }
        f.write_all(key.as_bytes())?;
        Ok(Self { path })
    }

    fn path_str(&self) -> String {
        self.path.to_string_lossy().to_string()
    }
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// 常用 ssh 选项（支持独立端口，跳过 host key 校验以适配动态主机）
fn ssh_common_opts(key_path: &str, port: u16, for_scp: bool) -> Vec<String> {
    vec![
        "-i".to_string(),
        key_path.to_string(),
        if for_scp { "-P" } else { "-p" }.to_string(),
        port.to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=no".to_string(),
        "-o".to_string(),
        "UserKnownHostsFile=/dev/null".to_string(),
        "-o".to_string(),
        "ConnectTimeout=10".to_string(),
    ]
}

/// 在远程主机执行命令
async fn ssh_exec(key_path: &str, port: u16, user: &str, host: &str, cmd: &str) -> anyhow::Result<String> {
    let mut args = ssh_common_opts(key_path, port, false);
    args.push(format!("{}@{}", user, host));
    args.push(cmd.to_string());
    let output = Command::new("ssh").args(&args).output().await?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(anyhow::anyhow!(
            "ssh {}@{}:{} command failed (code {:?}): {}{}",
            user, host, port, output.status.code(), stdout, stderr
        ))
    }
}

/// scp 本地文件到远程
async fn scp_upload(key_path: &str, port: u16, user: &str, host: &str, src: &str, dest: &str) -> anyhow::Result<()> {
    if let Some(parent) = std::path::Path::new(dest).parent() {
        let _ = ssh_exec(key_path, port, user, host, &format!("mkdir -p {}", parent.to_string_lossy())).await;
    }
    let mut args = ssh_common_opts(key_path, port, true);
    args.push(src.to_string());
    args.push(format!("{}@{}:{}", user, host, dest));
    let output = Command::new("scp").args(&args).output().await?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(anyhow::anyhow!("scp to {}@{}:{} failed: {}", user, host, port, stderr))
    }
}

/// 读取远程 current 软链所指向的构建号（用于回滚）
async fn read_prev_build_number(key_path: &str, port: u16, user: &str, host: &str, artifact_dest: &str) -> String {
    let _ = artifact_dest;
    match ssh_exec(key_path, port, user, host, "readlink -f /opt/app/current 2>/dev/null | xargs -r basename").await {
        Ok(out) => out.trim().to_string(),
        Err(_) => String::new(),
    }
}

/// 远程 HTTP 健康检查（在本地对 URL 轮询，URL 内 ${HOST} 已替换）
async fn health_check_host(
    hc: &SshHealthCheck,
    host_env: &HashMap<String, String>,
    log: &Arc<Mutex<Vec<String>>>,
) -> anyhow::Result<()> {
    let url = subst(&hc.url, host_env);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;
    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(hc.timeout_secs);
    let interval = tokio::time::Duration::from_secs(hc.interval_secs.max(1));
    let mut last = String::new();
    loop {
        if tokio::time::Instant::now() > deadline {
            return Err(anyhow::anyhow!("health check timeout for {}: {}", url, last));
        }
        match client.get(&url).send().await {
            Ok(resp) if resp.status().as_u16() == hc.expect_status => {
                push_log(log, format!("[ssh_deploy] health OK: {} ({})\n", url, hc.expect_status));
                return Ok(());
            }
            Ok(resp) => last = format!("status {}", resp.status()),
            Err(e) => last = e.to_string(),
        }
        tokio::time::sleep(interval).await;
    }
}

fn push_log(log: &Arc<Mutex<Vec<String>>>, line: String) {
    if let Ok(mut v) = log.lock() {
        v.push(line);
    }
}

/// 部署单台主机：scp -> pre_stop -> deploy -> post_start -> health_check
async fn deploy_one_host(
    target: SshTargetHost,
    artifact: SshArtifact,
    hooks: SshHooks,
    health_check: Option<SshHealthCheck>,
    base_env: HashMap<String, String>,
    prev_build_number: String,
    work_dir: String,
    log: Arc<Mutex<Vec<String>>>,
) -> (String, anyhow::Result<()>) {
    let host_label = target.address.clone();
    let mut host_env = base_env.clone();
    host_env.insert("HOST".to_string(), target.address.clone());
    host_env.insert("HOST_NAME".to_string(), target.display_name.clone());
    host_env.insert("PREV_BUILD_NUMBER".to_string(), prev_build_number);

    let result: anyhow::Result<()> = async {
        let key_file = KeyFile::new(&target.private_key)?;
        let key_path = key_file.path_str();

        let src_raw = subst(&artifact.src, &host_env);
        let src = if std::path::Path::new(&src_raw).is_absolute() {
            src_raw.clone()
        } else {
            format!("{}/{}", work_dir.trim_end_matches('/'), src_raw)
        };
        let dest = subst(&artifact.dest, &host_env);
        push_log(&log, format!("[ssh_deploy] [{}] scp {} -> {}\n", host_label, src, dest));
        scp_upload(&key_path, target.port, &target.user, &target.address, &src, &dest).await?;

        if let Some(pre) = &hooks.pre_stop {
            let cmd = subst(pre, &host_env);
            push_log(&log, format!("[ssh_deploy] [{}] pre_stop\n", host_label));
            ssh_exec(&key_path, target.port, &target.user, &target.address, &cmd).await?;
        }
        if let Some(dep) = &hooks.deploy {
            let cmd = subst(dep, &host_env);
            push_log(&log, format!("[ssh_deploy] [{}] deploy\n", host_label));
            ssh_exec(&key_path, target.port, &target.user, &target.address, &cmd).await?;
        }
        if let Some(post) = &hooks.post_start {
            let cmd = subst(post, &host_env);
            push_log(&log, format!("[ssh_deploy] [{}] post_start\n", host_label));
            ssh_exec(&key_path, target.port, &target.user, &target.address, &cmd).await?;
        }

        if let Some(hc) = &health_check {
            push_log(&log, format!("[ssh_deploy] [{}] health check...\n", host_label));
            health_check_host(hc, &host_env, &log).await?;
        }
        Ok(())
    }
    .await;

    (host_label, result)
}

/// 执行 ssh_deploy 步骤
pub async fn execute(
    params: &SshDeployParams,
    cancel_rx: Option<&watch::Receiver<bool>>,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let mut resolved_targets: Vec<SshTargetHost> = if !params.targets.is_empty() {
        params.targets.clone()
    } else {
        let mut list = Vec::new();
        for h in &params.hosts {
            let expanded = subst(h, &params.env);
            for part in expanded.split(',') {
                let p = part.trim();
                if !p.is_empty() {
                    list.push(SshTargetHost {
                        display_name: p.to_string(),
                        address: p.to_string(),
                        port: 22,
                        user: params.user.clone(),
                        private_key: params.private_key.clone(),
                    });
                }
            }
        }
        list
    };
    if resolved_targets.is_empty() {
        return Err(anyhow::anyhow!("ssh_deploy: no target hosts"));
    }

    let host_names_summary: Vec<String> = resolved_targets
        .iter()
        .map(|t| format!("{}({}:{})", t.display_name, t.address, t.port))
        .collect();
    log.append(&format!(
        "[ssh_deploy] Rolling deploy to {} host(s): {}\n",
        resolved_targets.len(),
        host_names_summary.join(", ")
    ));

    let batch_size = params.strategy.resolve_batch_size(resolved_targets.len());
    log.append(&format!(
        "[ssh_deploy] batch_size={}, max_failed_hosts={}\n",
        batch_size, params.strategy.max_failed_hosts
    ));

    let mut prev_map: HashMap<String, String> = HashMap::new();
    for t in &resolved_targets {
        let prev = match KeyFile::new(&t.private_key) {
            Ok(kf) => read_prev_build_number(&kf.path_str(), t.port, &t.user, &t.address, &params.artifact.dest).await,
            Err(_) => String::new(),
        };
        prev_map.insert(t.address.clone(), prev);
    }

    let mut updated_hosts: Vec<SshTargetHost> = Vec::new();
    let mut failed_hosts: Vec<String> = Vec::new();

    let total_batches = resolved_targets.len().div_ceil(batch_size);
    for (bi, batch) in resolved_targets.chunks_mut(batch_size).enumerate() {
        if let Some(rx) = cancel_rx {
            if *rx.borrow() {
                log.append("[ssh_deploy] Cancelled, stopping before next batch.\n");
                return Err(anyhow::anyhow!("ssh_deploy cancelled"));
            }
        }

        log.append(&format!(
            "[ssh_deploy] === Batch {}/{} ({} hosts) ===\n",
            bi + 1, total_batches, batch.len()
        ));

        let shared_log = Arc::new(Mutex::new(Vec::<String>::new()));
        let mut set = tokio::task::JoinSet::new();
        for t in batch.iter() {
            set.spawn(deploy_one_host(
                t.clone(),
                params.artifact.clone(),
                params.hooks.clone(),
                params.health_check.clone(),
                params.env.clone(),
                prev_map.get(&t.address).cloned().unwrap_or_default(),
                params.work_dir.clone(),
                shared_log.clone(),
            ));
        }

        let mut batch_failed: Vec<SshTargetHost> = Vec::new();
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok((host_addr, Ok(()))) => {
                    if let Some(t) = batch.iter().find(|x| x.address == host_addr) {
                        updated_hosts.push(t.clone());
                    }
                    log.append(&format!("[ssh_deploy] [{}] OK\n", host_addr));
                }
                Ok((host_addr, Err(e))) => {
                    log.append(&format!("[ssh_deploy] [{}] FAILED: {}\n", host_addr, e));
                    if let Some(t) = batch.iter().find(|x| x.address == host_addr) {
                        batch_failed.push(t.clone());
                    }
                    failed_hosts.push(host_addr);
                }
                Err(join_err) => {
                    log.append(&format!("[ssh_deploy] task panicked: {}\n", join_err));
                    failed_hosts.push("<unknown>".to_string());
                }
            }
        }

        if let Ok(lines) = shared_log.lock() {
            for l in lines.iter() {
                log.append(l);
            }
        }

        if failed_hosts.len() as u32 > params.strategy.max_failed_hosts {
            log.append(&format!(
                "[ssh_deploy] Failed hosts {} exceeded max_failed_hosts {}, triggering on_failure={:?}\n",
                failed_hosts.len(), params.strategy.max_failed_hosts, params.on_failure
            ));
            match params.on_failure {
                OnFailure::Rollback => {
                    let scope_hosts: Vec<SshTargetHost> = match params.rollback.as_ref().map(|r| r.scope).unwrap_or_default() {
                        RollbackScope::All => {
                            let mut all = updated_hosts.clone();
                            for h in &batch_failed {
                                if !all.iter().any(|x| x.address == h.address) {
                                    all.push(h.clone());
                                }
                            }
                            all
                        }
                        RollbackScope::Batch => batch.to_vec(),
                    };
                    rollback_hosts(params, &scope_hosts, &prev_map, log).await;
                    return Err(anyhow::anyhow!("ssh_deploy failed and rolled back {} host(s)", scope_hosts.len()));
                }
                OnFailure::Stop => {
                    return Err(anyhow::anyhow!("ssh_deploy stopped due to host failures"));
                }
                OnFailure::Continue => {
                    log.append("[ssh_deploy] on_failure=continue, proceeding.\n");
                }
            }
        }

        if bi + 1 < total_batches && params.strategy.pause_between_batches_secs > 0 {
            log.append(&format!("[ssh_deploy] Pausing {}s before next batch...\n", params.strategy.pause_between_batches_secs));
            tokio::time::sleep(std::time::Duration::from_secs(params.strategy.pause_between_batches_secs)).await;
        }
    }

    if failed_hosts.is_empty() {
        log.append(&format!("[ssh_deploy] All {} host(s) deployed successfully!\n", updated_hosts.len()));
        Ok(())
    } else {
        log.append(&format!(
            "[ssh_deploy] Completed with {} failed host(s) (within tolerance).\n",
            failed_hosts.len()
        ));
        Ok(())
    }
}

/// 对指定主机执行回滚脚本（注入 HOST / PREV_BUILD_NUMBER）
async fn rollback_hosts(
    params: &SshDeployParams,
    hosts: &[SshTargetHost],
    prev_map: &HashMap<String, String>,
    log: &mut LogCapture,
) {
    let rollback = match &params.rollback {
        Some(r) => r,
        None => {
            log.append("[ssh_deploy] on_failure=rollback but no rollback script defined; skipping.\n");
            return;
        }
    };
    for t in hosts {
        let mut host_env = params.env.clone();
        host_env.insert("HOST".to_string(), t.address.clone());
        host_env.insert("HOST_NAME".to_string(), t.display_name.clone());
        host_env.insert(
            "PREV_BUILD_NUMBER".to_string(),
            prev_map.get(&t.address).cloned().unwrap_or_default(),
        );
        let cmd = subst(&rollback.script, &host_env);
        log.append(&format!("[ssh_deploy] [{}] rollback\n", t.address));
        match KeyFile::new(&t.private_key) {
            Ok(kf) => match ssh_exec(&kf.path_str(), t.port, &t.user, &t.address, &cmd).await {
                Ok(_) => log.append(&format!("[ssh_deploy] [{}] rollback OK\n", t.address)),
                Err(e) => log.append(&format!("[ssh_deploy] [{}] rollback FAILED: {}\n", t.address, e)),
            },
            Err(e) => log.append(&format!("[ssh_deploy] [{}] rollback FAILED: {}\n", t.address, e)),
        }
    }
}
