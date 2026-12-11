//! 原生 Helm 部署步骤（临时拉起多版本 Helm 容器）
//!
//! - 支持多版本 Helm 镜像（按步骤 `helm_version` / `helm_image` 与 Nacos 热更新映射表解析）
//! - 支持跨命名空间（加密 `kubeconfig` 凭证临时只读挂载，或同集群 ServiceAccount）
//! - 支持代码仓本地 Chart、SunMao 平台托管模板、HTTP Helm Repo 与 OCI Registry（如 SWR OCI）
//! - 支持 `upgrade`（`upgrade --install`）、`rollback`、`uninstall`、`template`
//! - 敏感参数与凭据仅通过临时 Secret / 0600 临时文件传入，日志严格脱敏，执行后无条件清理

use crate::clients::docker::{DockerAuthContext, RuntimeChoice};
use crate::clients::kubernetes::{
    apply_chart_secret_to_pod, apply_workspace_mount_to_pod, attach_build_id_label,
    build_helm_pod, KubeClient, PodPhase,
};
use crate::log_capture::LogCapture;
use std::collections::BTreeMap;
use std::path::PathBuf;
use sunmao_shared::pipeline::HelmAction;
use tokio::process::Command;
use tracing::warn;
use uuid::Uuid;

/// 临时 Secret 挂载目录（容器内）
const POD_SECRET_DIR: &str = "/var/run/sunmao-helm";

/// Helm 执行参数（已完成变量替换、平台模板物化与凭据解密）
pub struct HelmDeployParams {
    pub build_id: Uuid,
    pub action: HelmAction,
    pub release: String,
    pub namespace: String,
    /// 代码仓相对路径、物化后的平台模板路径、HTTP Repo chart 名或 oci://...
    pub chart: Option<String>,
    pub repo_url: Option<String>,
    pub version: Option<String>,
    pub helm_image: String,
    pub values_files: Vec<String>,
    pub values_inline: Option<String>,
    pub set: BTreeMap<String, String>,
    pub set_string: BTreeMap<String, String>,
    pub set_secrets: BTreeMap<String, String>,
    pub dependency_update: bool,
    pub kubeconfig: Option<String>,
    /// (registry_host, username, password) 用于 OCI 或 HTTP Repo 认证
    pub registry_auth: Option<(Option<String>, String, String)>,
    pub service_account: Option<String>,
    pub create_namespace: bool,
    pub atomic: bool,
    pub wait: bool,
    pub dry_run: bool,
    pub keep_history: bool,
    pub revision: Option<u32>,
    pub timeout_secs: u64,
    pub extra_args: Vec<String>,
    pub cpu: String,
    pub memory: String,
    pub build_namespace: String,
    pub workspace_host_path: Option<String>,
    pub workspace_mount: Option<crate::workspace::KubeWorkspaceMount>,
    pub chart_files: Option<BTreeMap<String, String>>,
    pub ca_cert: Option<String>,
    pub tls_verify: bool,
    pub image_pull_secret: Option<String>,
    pub node_name: Option<String>,
}

/// POSIX shell 单引号安全转义
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    let escaped = s.replace('\'', "'\"'\"'");
    format!("'{escaped}'")
}

/// 将点分 key 的敏感值映射转换为嵌套 YAML（写入临时挂载文件，避免明文出现在命令行或 Pod args 中）
pub fn build_secrets_values_yaml(set_secrets: &BTreeMap<String, String>) -> anyhow::Result<String> {
    let mut root = serde_json::Map::new();
    for (dotted_key, val) in set_secrets {
        let parts: Vec<&str> = dotted_key
            .split('.')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            continue;
        }
        insert_nested_json(&mut root, &parts, serde_json::Value::String(val.clone()));
    }
    let yaml = serde_yaml::to_string(&serde_json::Value::Object(root))?;
    Ok(yaml)
}

fn insert_nested_json(
    map: &mut serde_json::Map<String, serde_json::Value>,
    parts: &[&str],
    value: serde_json::Value,
) {
    if parts.len() == 1 {
        map.insert(parts[0].to_string(), value);
        return;
    }
    let entry = map
        .entry(parts[0].to_string())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if !entry.is_object() {
        *entry = serde_json::Value::Object(serde_json::Map::new());
    }
    if let Some(sub) = entry.as_object_mut() {
        insert_nested_json(sub, &parts[1..], value);
    }
}

/// 从 kubeconfig YAML 文本中提取需要脱敏的敏感字段值（token/password/client-key-data 等）
pub fn collect_kubeconfig_secrets(kc: &str) -> Vec<String> {
    let mut targets = Vec::new();
    for line in kc.lines() {
        let trimmed = line.trim();
        for prefix in [
            "token:",
            "password:",
            "client-key-data:",
            "client-certificate-data:",
        ] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                let secret = rest.trim().trim_matches('"').trim_matches('\'');
                if secret.len() >= 6 {
                    targets.push(secret.to_string());
                }
            }
        }
    }
    targets.sort_by(|a, b| b.len().cmp(&a.len()));
    targets.dedup();
    targets
}

/// 收集需要从日志中脱敏的敏感字符串（按长度降序，避免短串破坏长串替换）
pub fn collect_redaction_targets(params: &HelmDeployParams) -> Vec<String> {
    let mut targets = Vec::new();
    for v in params.set_secrets.values() {
        if v.len() >= 3 {
            targets.push(v.clone());
        }
    }
    if let Some((_, _, pass)) = &params.registry_auth {
        if pass.len() >= 3 {
            targets.push(pass.clone());
        }
    }
    if let Some(kc) = &params.kubeconfig {
        targets.extend(collect_kubeconfig_secrets(kc));
    }
    targets.sort_by(|a, b| b.len().cmp(&a.len()));
    targets.dedup();
    targets
}

/// 对日志文本执行敏感值脱敏
pub fn redact_secrets(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "***REDACTED***");
        }
    }
    out
}

/// 从 `oci://registry.example.com/org/chart` 提取 registry host
pub fn extract_oci_host(chart_ref: &str) -> Option<String> {
    let rest = chart_ref.strip_prefix("oci://")?;
    let host = rest.split('/').next()?.trim();
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

/// 生成供临时 Helm 容器执行的 `/bin/sh -e` 脚本（绝不包含任何明文密码或密钥）
pub fn build_helm_script(params: &HelmDeployParams, secret_dir: &str) -> anyhow::Result<String> {
    let mut lines: Vec<String> = vec![
        "set -e".to_string(),
        "mkdir -p \"${HELM_CACHE_HOME:-/tmp/.helm/cache}\" \"${HELM_CONFIG_HOME:-/tmp/.helm/config}\" \"${HELM_DATA_HOME:-/tmp/.helm/data}\"".to_string(),
        "echo \"[helm] $(helm version --short)\"".to_string(),
    ];

    let has_ca_file = params.ca_cert.as_deref().is_some_and(|s| !s.trim().is_empty());
    if params.chart_files.is_some() {
        lines.push("rm -rf /tmp/sunmao-chart && cp -R /var/run/sunmao-chart /tmp/sunmao-chart".to_string());
    }
    let chart_ref_owned = if params.chart_files.is_some() {
        Some("/tmp/sunmao-chart".to_string())
    } else {
        params.chart.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
    };
    let chart_ref = chart_ref_owned.as_deref();

    // 1. OCI Registry 登录（密码从只读 Secret 文件通过 stdin 送入）
    if let Some(chart) = chart_ref {
        if chart.starts_with("oci://") {
            if let Some((cred_host, _, _)) = &params.registry_auth {
                let host = extract_oci_host(chart)
                    .or_else(|| cred_host.clone())
                    .ok_or_else(|| anyhow::anyhow!("cannot determine OCI registry host from '{chart}'"))?;
                let mut login_cmd = format!(
                    "cat {dir}/registry-pass | helm registry login {host} --username \"$(cat {dir}/registry-user)\" --password-stdin",
                    dir = shell_quote(secret_dir),
                    host = shell_quote(&host),
                );
                if !params.tls_verify {
                    login_cmd.push_str(" --insecure");
                } else if has_ca_file {
                    login_cmd.push_str(&format!(" --ca-file {}/ca.crt", shell_quote(secret_dir)));
                }
                lines.push(login_cmd);
            }
        }
    }

    // 2. 远程 HTTP Helm 仓库添加与更新
    let effective_chart = if let Some(repo_url) = params
        .repo_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut add_cmd = if params.registry_auth.is_some() {
            format!(
                "cat {dir}/registry-pass | helm repo add sunmao-repo {url} --force-update --username \"$(cat {dir}/registry-user)\" --password-stdin",
                dir = shell_quote(secret_dir),
                url = shell_quote(repo_url),
            )
        } else {
            format!("helm repo add sunmao-repo {} --force-update", shell_quote(repo_url))
        };
        if !params.tls_verify {
            add_cmd.push_str(" --insecure-skip-tls-verify");
        } else if has_ca_file {
            add_cmd.push_str(&format!(" --ca-file {}/ca.crt", shell_quote(secret_dir)));
        }
        lines.push(add_cmd);
        lines.push("helm repo update sunmao-repo".to_string());
        chart_ref.map(|c| {
            if c.contains('/') {
                c.to_string()
            } else {
                format!("sunmao-repo/{c}")
            }
        })
    } else {
        chart_ref.map(str::to_string)
    };

    // 2.5 本地 Chart 按需更新子依赖（仅对非 oci:// 且无 repo_url 的本地 Chart 执行）
    if params.dependency_update
        && matches!(params.action, HelmAction::Upgrade | HelmAction::Template)
        && params
            .repo_url
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    {
        if let Some(target) = effective_chart.as_deref() {
            if !target.starts_with("oci://") {
                lines.push(format!("helm dependency update {}", shell_quote(target)));
            }
        }
    }

    // 3. 拼装核心 Helm 命令
    let mut cmd: Vec<String> = vec!["helm".to_string()];
    match params.action {
        HelmAction::Upgrade => {
            let target = effective_chart
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("helm upgrade requires a chart or chart_template"))?;
            cmd.push("upgrade".to_string());
            cmd.push("--install".to_string());
            cmd.push(shell_quote(&params.release));
            cmd.push(shell_quote(target));
            cmd.push("--namespace".to_string());
            cmd.push(shell_quote(&params.namespace));
            if params.create_namespace {
                cmd.push("--create-namespace".to_string());
            }
            if let Some(ver) = params.version.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                cmd.push("--version".to_string());
                cmd.push(shell_quote(ver));
            }
            append_helm_values_args(&mut cmd, params, secret_dir);
            if params.atomic {
                cmd.push("--atomic".to_string());
            }
            if params.wait {
                cmd.push("--wait".to_string());
            }
            cmd.push("--timeout".to_string());
            cmd.push(format!("{}s", params.timeout_secs.max(30)));
            if params.dry_run {
                cmd.push("--dry-run".to_string());
            }
        }
        HelmAction::Rollback => {
            cmd.push("rollback".to_string());
            cmd.push(shell_quote(&params.release));
            if let Some(rev) = params.revision {
                if rev > 0 {
                    cmd.push(rev.to_string());
                }
            }
            cmd.push("--namespace".to_string());
            cmd.push(shell_quote(&params.namespace));
            if params.wait {
                cmd.push("--wait".to_string());
            }
            cmd.push("--timeout".to_string());
            cmd.push(format!("{}s", params.timeout_secs.max(30)));
            if params.dry_run {
                cmd.push("--dry-run".to_string());
            }
        }
        HelmAction::Uninstall => {
            cmd.push("uninstall".to_string());
            cmd.push(shell_quote(&params.release));
            cmd.push("--namespace".to_string());
            cmd.push(shell_quote(&params.namespace));
            if params.keep_history {
                cmd.push("--keep-history".to_string());
            }
            if params.wait {
                cmd.push("--wait".to_string());
            }
            cmd.push("--timeout".to_string());
            cmd.push(format!("{}s", params.timeout_secs.max(30)));
            if params.dry_run {
                cmd.push("--dry-run".to_string());
            }
        }
        HelmAction::Template => {
            let target = effective_chart
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("helm template requires a chart or chart_template"))?;
            cmd.push("template".to_string());
            cmd.push(shell_quote(&params.release));
            cmd.push(shell_quote(target));
            cmd.push("--namespace".to_string());
            cmd.push(shell_quote(&params.namespace));
            if let Some(ver) = params.version.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                cmd.push("--version".to_string());
                cmd.push(shell_quote(ver));
            }
            append_helm_values_args(&mut cmd, params, secret_dir);
        }
    }

    for arg in &params.extra_args {
        if !arg.trim().is_empty() {
            cmd.push(shell_quote(arg.trim()));
        }
    }

    lines.push(cmd.join(" "));
    Ok(lines.join("\n"))
}

/// 拼装 values 与覆盖参数：保证 `set_secrets` 优先级最高（抑制同 key 的普通 `set`/`set_string` 防止覆盖且不泄漏明文）
fn append_helm_values_args(cmd: &mut Vec<String>, params: &HelmDeployParams, secret_dir: &str) {
    for vf in &params.values_files {
        if !vf.trim().is_empty() {
            cmd.push("-f".to_string());
            cmd.push(shell_quote(vf.trim()));
        }
    }
    if params
        .values_inline
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
    {
        cmd.push("-f".to_string());
        cmd.push(shell_quote(&format!("{secret_dir}/inline-values.yaml")));
    }
    for (k, v) in &params.set {
        if params.set_secrets.contains_key(k) {
            continue;
        }
        cmd.push("--set".to_string());
        cmd.push(shell_quote(&format!("{k}={v}")));
    }
    for (k, v) in &params.set_string {
        if params.set_secrets.contains_key(k) {
            continue;
        }
        cmd.push("--set-string".to_string());
        cmd.push(shell_quote(&format!("{k}={v}")));
    }
    if !params.set_secrets.is_empty() {
        cmd.push("-f".to_string());
        cmd.push(shell_quote(&format!("{secret_dir}/secrets-values.yaml")));
    }
}

/// 构建临时 Secret / 临时目录中的文件条目（仅包含需要的敏感与内联文件）
fn build_secret_files(params: &HelmDeployParams) -> anyhow::Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    if let Some(kc) = params.kubeconfig.as_deref().filter(|s| !s.trim().is_empty()) {
        files.insert("kubeconfig".to_string(), kc.as_bytes().to_vec());
    }
    if let Some(inline) = params
        .values_inline
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        files.insert("inline-values.yaml".to_string(), inline.as_bytes().to_vec());
    }
    if !params.set_secrets.is_empty() {
        let yaml = build_secrets_values_yaml(&params.set_secrets)?;
        files.insert("secrets-values.yaml".to_string(), yaml.into_bytes());
    }
    if let Some((_, user, pass)) = &params.registry_auth {
        files.insert("registry-user".to_string(), user.as_bytes().to_vec());
        files.insert("registry-pass".to_string(), pass.as_bytes().to_vec());
    }
    if let Some(ca_pem) = params.ca_cert.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        files.insert("ca.crt".to_string(), ca_pem.as_bytes().to_vec());
    }
    Ok(files)
}

/// 在 Kubernetes 集群中临时拉起指定版本的 Helm Pod 执行，支持响应取消并在结束时无条件清理 Pod 与临时 Secret
pub async fn execute_in_kubernetes(
    kube: &KubeClient,
    params: &HelmDeployParams,
    cancel_rx: Option<&tokio::sync::watch::Receiver<bool>>,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let suffix = rand_suffix();
    let short_build = &params.build_id.to_string()[..8];
    let pod_name = format!("helm-{short_build}-{suffix}");
    let secret_files = build_secret_files(params)?;
    let secret_name = if secret_files.is_empty() {
        None
    } else {
        Some(format!("helm-sec-{short_build}-{suffix}"))
    };
    let redactions = collect_redaction_targets(params);

    let script = build_helm_script(params, POD_SECRET_DIR)?;
    log.append(&format!(
        "[helm_deploy] Creating temporary pod: {} (image: {}, action: {:?}, release: {}/{})\n",
        pod_name, params.helm_image, params.action, params.namespace, params.release
    ));

    if let Some(sec_name) = &secret_name {
        kube.create_opaque_secret_for_build(&params.build_namespace, sec_name, Some(params.build_id), secret_files)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create temporary helm secret: {}", e))?;
    }

    let mut chart_secret_name: Option<String> = None;
    let mut chart_items: Vec<(String, String)> = Vec::new();
    if let Some(files) = &params.chart_files {
        let csec = format!("helm-chart-{short_build}-{suffix}");
        match kube
            .create_chart_files_secret(&params.build_namespace, params.build_id, &csec, files)
            .await
        {
            Ok(items) => {
                chart_secret_name = Some(csec);
                chart_items = items;
            }
            Err(e) => {
                if let Some(sec_name) = &secret_name {
                    let _ = kube.delete_secret(&params.build_namespace, sec_name).await;
                }
                return Err(anyhow::anyhow!("Failed to create temporary helm chart secret: {}", e));
            }
        }
    }

    let mut sync_secret_name: Option<String> = None;
    if let Some(crate::workspace::KubeWorkspaceMount::ObjectStoreInit {
        presigned_url,
        ca_cert,
        secret_name: sname,
        ..
    }) = &params.workspace_mount
    {
        let mut entries = BTreeMap::from([("url".to_string(), presigned_url.as_bytes().to_vec())]);
        if let Some(ca) = ca_cert.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            entries.insert("ca.crt".to_string(), ca.as_bytes().to_vec());
        }
        if let Err(e) = kube
            .create_opaque_secret_for_build(&params.build_namespace, sname, Some(params.build_id), entries)
            .await
        {
            if let Some(sec_name) = &secret_name {
                let _ = kube.delete_secret(&params.build_namespace, sec_name).await;
            }
            if let Some(csec) = &chart_secret_name {
                let _ = kube.delete_secret(&params.build_namespace, csec).await;
            }
            return Err(anyhow::anyhow!("Failed to create workspace sync secret: {}", e));
        }
        sync_secret_name = Some(sname.clone());
    }

    let has_kubeconfig = params.kubeconfig.as_deref().is_some_and(|s| !s.trim().is_empty());
    let sa = if has_kubeconfig {
        None
    } else {
        Some(
            params
                .service_account
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("sunmao-server"),
        )
    };

    let mut pod = build_helm_pod(
        &pod_name,
        &params.build_namespace,
        &params.helm_image,
        &script,
        &params.cpu,
        &params.memory,
        if params.workspace_mount.is_some() {
            None
        } else {
            params.workspace_host_path.as_deref()
        },
        secret_name.as_deref(),
        has_kubeconfig,
        sa,
        params.image_pull_secret.as_deref(),
        params.node_name.as_deref(),
    );
    if let Some(ref wm) = params.workspace_mount {
        apply_workspace_mount_to_pod(&mut pod, wm);
    }
    if let Some(ref csec) = chart_secret_name {
        apply_chart_secret_to_pod(&mut pod, csec, &chart_items);
    }
    attach_build_id_label(&mut pod, params.build_id);

    if let Err(e) = kube.create_pod(&params.build_namespace, &pod).await {
        if let Some(sec_name) = &secret_name {
            let _ = kube.delete_secret(&params.build_namespace, sec_name).await;
        }
        if let Some(csec) = &chart_secret_name {
            let _ = kube.delete_secret(&params.build_namespace, csec).await;
        }
        if let Some(ssec) = &sync_secret_name {
            let _ = kube.delete_secret(&params.build_namespace, ssec).await;
        }
        return Err(anyhow::anyhow!("Failed to create helm pod: {}", e));
    }

    // Pod 等待超时比 helm --timeout 多留 60 秒以容纳镜像拉取与 atomic 回滚完成，并响应构建取消信号
    let mut cancelled = false;
    let phase = if let Some(rx) = cancel_rx {
        if *rx.borrow() {
            cancelled = true;
            log.append("[helm_deploy] Build cancelled; cleaning up temporary Helm pod...\n");
            Ok(PodPhase::Failed {
                reason: "Cancelled".to_string(),
                message: "build cancelled".to_string(),
            })
        } else {
            let mut rx_clone = rx.clone();
            tokio::select! {
                res = kube.wait_pod_completion(&params.build_namespace, &pod_name, params.timeout_secs + 60) => res,
                _ = async {
                    loop {
                        if rx_clone.changed().await.is_err() {
                            std::future::pending::<()>().await;
                        }
                        if *rx_clone.borrow() {
                            break;
                        }
                    }
                } => {
                    cancelled = true;
                    log.append("[helm_deploy] Build cancelled; cleaning up temporary Helm pod...\n");
                    Ok(PodPhase::Failed {
                        reason: "Cancelled".to_string(),
                        message: "build cancelled".to_string(),
                    })
                }
            }
        }
    } else {
        kube.wait_pod_completion(&params.build_namespace, &pod_name, params.timeout_secs + 60)
            .await
    };

    match kube.get_pod_logs(&params.build_namespace, &pod_name).await {
        Ok(raw_logs) => {
            let safe_logs = redact_secrets(&raw_logs, &redactions);
            log.append("--- Helm Output ---\n");
            log.append(&safe_logs);
            if !safe_logs.ends_with('\n') {
                log.append("\n");
            }
            log.append("--- End Helm Output ---\n");
        }
        Err(e) => {
            warn!("Failed to get helm pod logs: {}", e);
            log.append(&format!(
                "[helm_deploy] Warning: could not retrieve pod logs: {}\n",
                e
            ));
        }
    }

    // 无条件清理临时 Pod 与临时 Secret
    if let Err(e) = kube.delete_pod(&params.build_namespace, &pod_name).await {
        warn!("Failed to cleanup helm pod {}: {}", pod_name, e);
    }
    if let Some(sec_name) = &secret_name {
        if let Err(e) = kube.delete_secret(&params.build_namespace, sec_name).await {
            warn!("Failed to cleanup temporary helm secret {}: {}", sec_name, e);
        }
    }
    if let Some(csec) = &chart_secret_name {
        if let Err(e) = kube.delete_secret(&params.build_namespace, csec).await {
            warn!("Failed to cleanup temporary helm chart secret {}: {}", csec, e);
        }
    }
    if let Some(ssec) = &sync_secret_name {
        if let Err(e) = kube.delete_secret(&params.build_namespace, ssec).await {
            warn!("Failed to cleanup workspace sync secret {}: {}", ssec, e);
        }
    }

    if cancelled {
        return Err(anyhow::anyhow!("helm_deploy cancelled"));
    }

    match phase {
        Ok(PodPhase::Succeeded) => {
            log.append("[helm_deploy] Completed successfully!\n");
            Ok(())
        }
        Ok(PodPhase::Failed { reason, message }) => {
            let safe_msg = redact_secrets(&format!("{reason} - {message}"), &redactions);
            log.append(&format!("[helm_deploy] FAILED: {}\n", safe_msg));
            Err(anyhow::anyhow!("helm_deploy failed: {}", safe_msg))
        }
        Err(e) => {
            let safe_err = redact_secrets(&e.to_string(), &redactions);
            log.append(&format!("[helm_deploy] Error: {}\n", safe_err));
            Err(anyhow::anyhow!(safe_err))
        }
    }
}

/// 在本地 Docker 中临时拉起指定版本的 Helm 容器执行（远程 Docker 暂不支持本地临时凭据与工作区挂载）
pub async fn execute_in_docker(
    choice: &RuntimeChoice,
    auth: Option<&DockerAuthContext>,
    params: &HelmDeployParams,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    if let RuntimeChoice::RemoteDocker {
        runtime_adapter, ..
    } = choice
    {
        anyhow::bail!(
            "helm_deploy 暂不支持远程 Docker 模式（{}，控制面临时凭据与工作区无法直接挂载到远端容器主机），请改用 Kubernetes 或 local_docker 执行环境",
            runtime_adapter.as_str()
        );
    }

    let secret_files = build_secret_files(params)?;
    let redactions = collect_redaction_targets(params);
    let temp_dir = write_temp_secret_dir(params.build_id, &secret_files)?;
    let _cleanup = TempDirGuard(temp_dir.clone());

    let script = build_helm_script(params, POD_SECRET_DIR)?;
    let has_kubeconfig = params.kubeconfig.as_deref().is_some_and(|s| !s.trim().is_empty());

    let mut args = vec![
        "run".to_string(),
        "--rm".to_string(),
        "--entrypoint".to_string(),
        "/bin/sh".to_string(),
        "-e".to_string(),
        "HELM_CACHE_HOME=/tmp/.helm/cache".to_string(),
        "-e".to_string(),
        "HELM_CONFIG_HOME=/tmp/.helm/config".to_string(),
        "-e".to_string(),
        "HELM_DATA_HOME=/tmp/.helm/data".to_string(),
    ];
    if has_kubeconfig {
        args.push("-e".to_string());
        args.push(format!("KUBECONFIG={POD_SECRET_DIR}/kubeconfig"));
    }
    if let Some(ws) = &params.workspace_host_path {
        args.push("-v".to_string());
        args.push(format!("{ws}:/workspace"));
        args.push("-w".to_string());
        args.push("/workspace".to_string());
    }
    if !secret_files.is_empty() {
        args.push("-v".to_string());
        args.push(format!("{}:{}:ro", temp_dir.display(), POD_SECRET_DIR));
    }
    if let Some(files) = &params.chart_files {
        let chart_dir = temp_dir.join("sunmao-chart");
        for (rel, content) in files {
            let dest = chart_dir.join(rel.trim_start_matches('/'));
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dest, content.as_bytes())?;
        }
        args.push("-v".to_string());
        args.push(format!("{}:/var/run/sunmao-chart:ro", chart_dir.display()));
    }
    args.push(params.helm_image.clone());
    args.push("-c".to_string());
    args.push(script);

    let mut cmd = Command::new("docker");
    cmd.env_remove("DOCKER_HOST");
    if let Some(ctx) = auth {
        ctx.apply_to_command(&mut cmd);
    }
    log.append(&format!(
        "[helm_deploy] Running temporary docker container (image: {}, release: {}/{})\n",
        params.helm_image, params.namespace, params.release
    ));
    let output = cmd
        .args(&args)
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to run helm docker container: {}", e))?;

    append_redacted_output(&output, &redactions, log);
    if output.status.success() {
        log.append("[helm_deploy] Completed successfully!\n");
        Ok(())
    } else {
        Err(anyhow::anyhow!(
            "helm_deploy docker container failed with status {}",
            output.status
        ))
    }
}

/// 主机环境回退执行（无 K8s 且无 Docker 时）
pub async fn execute_on_host(
    params: &HelmDeployParams,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let secret_files = build_secret_files(params)?;
    let redactions = collect_redaction_targets(params);
    let temp_dir = write_temp_secret_dir(params.build_id, &secret_files)?;
    let _cleanup = TempDirGuard(temp_dir.clone());

    let sec_dir_str = temp_dir.to_string_lossy().to_string();
    let script = build_helm_script(params, &sec_dir_str)?;
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &script]);
    if let Some(ws) = &params.workspace_host_path {
        cmd.current_dir(ws);
    }
    if params.kubeconfig.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        cmd.env("KUBECONFIG", temp_dir.join("kubeconfig"));
    }
    let output = cmd
        .output()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to execute host helm command: {}", e))?;
    append_redacted_output(&output, &redactions, log);
    if output.status.success() {
        log.append("[helm_deploy] Completed successfully!\n");
        Ok(())
    } else {
        Err(anyhow::anyhow!(
            "helm_deploy host command failed with status {}",
            output.status
        ))
    }
}

fn append_redacted_output(
    output: &std::process::Output,
    redactions: &[String],
    log: &mut LogCapture,
) {
    let stdout = redact_secrets(&String::from_utf8_lossy(&output.stdout), redactions);
    let stderr = redact_secrets(&String::from_utf8_lossy(&output.stderr), redactions);
    if !stdout.is_empty() {
        log.append("--- Helm Output ---\n");
        log.append(&stdout);
        if !stdout.ends_with('\n') {
            log.append("\n");
        }
    }
    if !stderr.is_empty() {
        log.append("--- Helm Stderr ---\n");
        log.append(&stderr);
        if !stderr.ends_with('\n') {
            log.append("\n");
        }
    }
}

fn write_temp_secret_dir(
    build_id: Uuid,
    files: &BTreeMap<String, Vec<u8>>,
) -> anyhow::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("sunmao-helm-{}-{}", &build_id.to_string()[..8], rand_suffix()));
    std::fs::create_dir_all(&dir)?;
    for (name, content) in files {
        let path = dir.join(name);
        std::fs::write(&path, content)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
    Ok(dir)
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn rand_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{:06x}", nanos & 0xffffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_params() -> HelmDeployParams {
        let mut set = BTreeMap::new();
        set.insert("replicaCount".to_string(), "3".to_string());
        set.insert("service.enabled".to_string(), "false".to_string());
        let mut set_string = BTreeMap::new();
        set_string.insert("image.tag".to_string(), "20261208".to_string());
        let mut set_secrets = BTreeMap::new();
        set_secrets.insert("db.password".to_string(), "SuperSecretPg17!".to_string());
        HelmDeployParams {
            build_id: Uuid::new_v4(),
            action: HelmAction::Upgrade,
            release: "demo-app".to_string(),
            namespace: "prod-ns".to_string(),
            chart: Some("deploy/helm/demo".to_string()),
            repo_url: None,
            version: None,
            helm_image: "swr.cn-east-2.myhuaweicloud.com/dx_x2era/alpine-helm:3.17.3".to_string(),
            values_files: vec!["deploy/helm/demo/values-prod.yaml".to_string()],
            values_inline: Some("replicaCount: 2\n".to_string()),
            set,
            set_string,
            set_secrets,
            dependency_update: false,
            kubeconfig: Some("apiVersion: v1\nusers:\n- user:\n    token: secret-k8s-token-999999\n".to_string()),
            registry_auth: None,
            service_account: None,
            create_namespace: true,
            atomic: true,
            wait: true,
            dry_run: false,
            keep_history: false,
            revision: None,
            timeout_secs: 300,
            extra_args: vec![],
            cpu: "500m".to_string(),
            memory: "512Mi".to_string(),
            build_namespace: "sunmao".to_string(),
            workspace_host_path: Some("/tmp/sunmao-builds/test".to_string()),
            workspace_mount: None,
            chart_files: None,
            ca_cert: None,
            tls_verify: true,
            image_pull_secret: Some("swr-pull-secret".to_string()),
            node_name: None,
        }
    }

    #[test]
    fn test_build_secrets_values_yaml_nested() {
        let mut map = BTreeMap::new();
        map.insert("config.nacos.password".to_string(), "p@ss,with=chars".to_string());
        map.insert("config.nacos.username".to_string(), "sunmao".to_string());
        let yaml = build_secrets_values_yaml(&map).unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed["config"]["nacos"]["password"], "p@ss,with=chars");
        assert_eq!(parsed["config"]["nacos"]["username"], "sunmao");
    }

    #[test]
    fn test_build_helm_script_never_embeds_secrets() {
        let params = sample_params();
        let script = build_helm_script(&params, POD_SECRET_DIR).unwrap();
        assert!(script.contains("helm version --short"));
        assert!(script.contains("helm upgrade --install 'demo-app' 'deploy/helm/demo'"));
        assert!(script.contains("--namespace 'prod-ns'"));
        assert!(script.contains("--create-namespace"));
        assert!(script.contains("-f '/var/run/sunmao-helm/secrets-values.yaml'"));
        assert!(script.contains("-f '/var/run/sunmao-helm/inline-values.yaml'"));
        assert!(script.contains("--atomic"));
        assert!(script.contains("--wait"));
        assert!(!script.contains("SuperSecretPg17!"));
        assert!(!script.contains("secret-k8s-token-999999"));
    }

    #[test]
    fn test_build_helm_script_oci_and_rollback_and_uninstall() {
        let mut oci = sample_params();
        oci.chart = Some("oci://swr.cn-east-2.myhuaweicloud.com/dx_x2era/charts/demo".to_string());
        oci.version = Some("1.0.0".to_string());
        oci.registry_auth = Some((
            Some("swr.cn-east-2.myhuaweicloud.com".to_string()),
            "ak-user".to_string(),
            "sk-secret-password".to_string(),
        ));
        let oci_script = build_helm_script(&oci, POD_SECRET_DIR).unwrap();
        assert!(oci_script.contains("helm registry login 'swr.cn-east-2.myhuaweicloud.com'"));
        assert!(oci_script.contains("--password-stdin"));
        assert!(!oci_script.contains("sk-secret-password"));

        let mut rb = sample_params();
        rb.action = HelmAction::Rollback;
        rb.revision = Some(2);
        let rb_script = build_helm_script(&rb, POD_SECRET_DIR).unwrap();
        assert!(rb_script.contains("helm rollback 'demo-app' 2 --namespace 'prod-ns'"));

        let mut un = sample_params();
        un.action = HelmAction::Uninstall;
        un.keep_history = true;
        let un_script = build_helm_script(&un, POD_SECRET_DIR).unwrap();
        assert!(un_script.contains("helm uninstall 'demo-app' --namespace 'prod-ns' --keep-history"));
    }

    #[test]
    fn test_redact_secrets_scrubs_values_and_kubeconfig_tokens() {
        let params = sample_params();
        let targets = collect_redaction_targets(&params);
        let raw = "password=SuperSecretPg17! token=secret-k8s-token-999999 done";
        let scrubbed = redact_secrets(raw, &targets);
        assert!(!scrubbed.contains("SuperSecretPg17!"));
        assert!(!scrubbed.contains("secret-k8s-token-999999"));
        assert!(scrubbed.contains("***REDACTED***"));
    }

    #[test]
    fn test_helm_set_vs_set_string_secret_precedence_and_http_stdin_and_dep_update() {
        let mut params = sample_params();
        // Same key in set/set_string must be suppressed when present in set_secrets
        params.set.insert("db.password".to_string(), "wrong-plain".to_string());
        params.set_string.insert("db.password".to_string(), "wrong-str".to_string());
        params.dependency_update = true;

        let script = build_helm_script(&params, POD_SECRET_DIR).unwrap();
        assert!(script.contains("helm dependency update 'deploy/helm/demo'"), "{script}");
        assert!(script.contains("--set 'replicaCount=3'"), "{script}");
        assert!(script.contains("--set 'service.enabled=false'"), "{script}");
        assert!(script.contains("--set-string 'image.tag=20261208'"), "{script}");
        assert!(!script.contains("wrong-plain"), "{script}");
        assert!(!script.contains("wrong-str"), "{script}");

        // HTTP repo uses --password-stdin and skips dependency update
        let mut http_params = sample_params();
        http_params.chart = Some("my-chart".to_string());
        http_params.repo_url = Some("https://charts.example.com".to_string());
        http_params.registry_auth = Some((None, "repo-u".to_string(), "repo-p".to_string()));
        http_params.dependency_update = true;
        let http_script = build_helm_script(&http_params, POD_SECRET_DIR).unwrap();
        assert!(http_script.contains("--password-stdin"), "{http_script}");
        assert!(!http_script.contains("--password "), "{http_script}");
        assert!(!http_script.contains("helm dependency update"), "{http_script}");
        assert!(!http_script.contains("repo-p"), "{http_script}");
    }

    #[tokio::test]
    async fn test_execute_in_docker_rejects_remote_docker_adapters() {
        let params = sample_params();
        let bus = crate::event::EventBus::new(4);
        let mut log = LogCapture::new(params.build_id, "helm".to_string(), bus);

        for adapter in [
            crate::clients::docker::RuntimeAdapter::DockerSocket,
            crate::clients::docker::RuntimeAdapter::SshCliPodman,
        ] {
            let remote = RuntimeChoice::RemoteDocker {
                name: "113-docker".to_string(),
                docker_host: "ssh://root@10.0.0.1".to_string(),
                auth_mode: crate::clients::docker::DockerAuthMode::Ssh,
                runtime_adapter: adapter,
                credential_id: None,
            };
            let err = execute_in_docker(&remote, None, &params, &mut log)
                .await
                .expect_err("RemoteDocker should be rejected cleanly");
            assert!(err.to_string().contains("暂不支持远程 Docker 模式"), "{err}");
        }
    }
}
