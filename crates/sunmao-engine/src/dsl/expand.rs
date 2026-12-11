//! `for_each` 展开 Pass
//!
//! 在 Pipeline 载入后、runner 执行前，把 `ForEach { items, steps, ... }`
//! 递归展开为 N 份具体步骤。展开产物是普通 `StepDef` 列表，
//! runner 与 suspend/resume 状态机不感知循环存在。
//!
//! 限制：
//! - 单循环 items 上限 [`super::MAX_ITEMS_PER_LOOP`]
//! - 嵌套深度上限 [`super::MAX_LOOP_DEPTH`]
//! - 循环体内禁止出现 `ManualApproval`（简化恢复语义）

use std::collections::HashMap;

use sunmao_shared::pipeline::StepDef;

use super::render;
use super::{MAX_ITEMS_PER_LOOP, MAX_LOOP_DEPTH};

/// 把 items 表达式求值为字符串数组。
/// 表达式以 `${VAR}` 形式取 env 中的数组（逗号分隔），或 JSON/YAML 列表表达式。
pub fn evaluate_items(
    items_expr: &str,
    env: &HashMap<String, String>,
) -> anyhow::Result<Vec<String>> {
    let trimmed = items_expr.trim();

    // 优先：直接是逗号分隔字符串字面量（不含表达式符号）
    if !trimmed.contains('$')
        && !trimmed.contains("from_json")
        && !trimmed.contains("from_yaml")
        && !trimmed.contains('(')
        && !trimmed.starts_with('[')
    {
        let parts: Vec<String> = trimmed
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        return Ok(parts);
    }

    // 否则走 minijinja 求值，结果应为列表
    let value = render::eval_value(trimmed, env)?;
    let json: serde_json::Value = minijinja_value_to_json(value)?;
    let arr = json
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("items expression did not evaluate to a list"))?;
    let mut out = Vec::with_capacity(arr.len());
    for v in arr {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            other => out.push(other.to_string()),
        }
    }
    Ok(out)
}

/// 把 Pipeline 步骤列表中所有 `ForEach` 递归展开为普通步骤
pub fn expand_for_each(steps: Vec<StepDef>, env: &HashMap<String, String>) -> anyhow::Result<Vec<StepDef>> {
    expand_with_depth(steps, env, 0)
}

fn expand_with_depth(
    steps: Vec<StepDef>,
    env: &HashMap<String, String>,
    depth: usize,
) -> anyhow::Result<Vec<StepDef>> {
    if depth > MAX_LOOP_DEPTH {
        return Err(anyhow::anyhow!(
            "for_each nested depth exceeds {}",
            MAX_LOOP_DEPTH
        ));
    }
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        match step {
            StepDef::ForEach { name, items, var, steps: inner, common } => {
                if inner.is_empty() {
                    return Err(anyhow::anyhow!(
                        "for_each step '{}' has no inner steps",
                        name
                    ));
                }
                // 禁止循环内 manual_approval
                for inner_step in &inner {
                    if matches!(inner_step, StepDef::ManualApproval { .. }) {
                        return Err(anyhow::anyhow!(
                            "for_each step '{}' cannot contain manual_approval",
                            name
                        ));
                    }
                }
                let var_name = var.unwrap_or_else(|| "item".to_string());
                let items_list = evaluate_items(&items, env)?;
                if items_list.len() > MAX_ITEMS_PER_LOOP {
                    return Err(anyhow::anyhow!(
                        "for_each '{}' expands to {} steps, exceeds limit {}",
                        name,
                        items_list.len(),
                        MAX_ITEMS_PER_LOOP
                    ));
                }
                for (idx, item) in items_list.into_iter().enumerate() {
                    // 构造循环局部作用域
                    let mut local_env = env.clone();
                    local_env.insert(var_name.clone(), item.clone());
                    local_env.insert("loop_index".to_string(), idx.to_string());
                    // 递归展开内层步骤（允许嵌套 for_each）
                    let expanded = expand_with_depth(inner.clone(), &local_env, depth + 1)?;
                    for mut child in expanded {
                        // 给步骤名加后缀，避免重复
                        child = rename_step_suffix(child, &format!("{}[{}={}]", name, var_name, item));
                        out.push(child);
                    }
                }
                // common fields unused in v1 iteration; reserved for future per-step overrides
                let _ = common;
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

/// 给步骤名追加后缀（保持唯一性）。支持所有变体
fn rename_step_suffix(step: StepDef, suffix: &str) -> StepDef {
    match step {
        StepDef::GitClone { mut name, url, branch, credential, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::GitClone { name, url, branch, credential, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::KanikoBuild { mut name, dockerfile, context, destination, credential, resources, timeout_secs, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::KanikoBuild { name, dockerfile, context, destination, credential, resources, timeout_secs, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::Deploy { mut name, namespace, deployment, image_overrides, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::Deploy { name, namespace, deployment, image_overrides, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::HealthCheck { mut name, namespace, deployment, kubeconfig_credential, http_url, timeout_secs, poll_interval_secs, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::HealthCheck { name, namespace, deployment, kubeconfig_credential, http_url, timeout_secs, poll_interval_secs, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::Notification { mut name, url, channel, title, message, secret, payload, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::Notification { name, url, channel, title, message, secret, payload, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::HttpRequest { mut name, url, method, headers, body, expect_status, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::HttpRequest { name, url, method, headers, body, expect_status, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::Wait { mut name, duration_secs, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::Wait { name, duration_secs, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::Shell { mut name, script, image, kubeconfig_credential, registry_credential, env, credentials, resources, timeout_secs, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::Shell { name, script, image, kubeconfig_credential, registry_credential, env, credentials, resources, timeout_secs, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::ManualApproval { mut name, prompt, approvers, timeout_secs, notify_url, notify_channel, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::ManualApproval { name, prompt, approvers, timeout_secs, notify_url, notify_channel, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::SshDeploy { mut name, credential, user, hosts, strategy, artifact, hooks, health_check, on_failure, rollback, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::SshDeploy { name, credential, user, hosts, strategy, artifact, hooks, health_check, on_failure, rollback, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::RenderTemplate { mut name, template, output, vars, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{}-{}", name, suffix);
            StepDef::RenderTemplate { name, template, output, vars, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::ForEach { name, items, var, steps: inner, common } => {
            // 嵌套 for_each 仍保留原始名（外层会再加后缀）
            let _ = name;
            StepDef::ForEach { name: format!("loop-{}", common_label(&common)), items, var, steps: inner, common }
        }
        StepDef::Print { mut name, message, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs } => {
            name = format!("{name}-{suffix}");
            StepDef::Print { name, message, when, continue_on_error, workspace, parallel_group, retries, retry_delay_secs }
        }
        StepDef::If { mut name, condition, then_steps, else_steps, common } => {
            name = format!("{name}-{suffix}");
            StepDef::If { name, condition, then_steps, else_steps, common }
        }
        StepDef::While { mut name, condition, steps, common } => {
            name = format!("{name}-{suffix}");
            StepDef::While { name, condition, steps, common }
        }
        StepDef::ContainerDeploy {
            mut name,
            image,
            container_name,
            ports,
            env,
            volumes,
            network,
            restart_policy,
            pull_policy,
            registry_credential,
            extra_args,
            health_check_secs,
            when,
            continue_on_error,
            workspace,
            parallel_group,
            retries,
            retry_delay_secs,
        } => {
            name = format!("{name}-{suffix}");
            StepDef::ContainerDeploy {
                name,
                image,
                container_name,
                ports,
                env,
                volumes,
                network,
                restart_policy,
                pull_policy,
                registry_credential,
                extra_args,
                health_check_secs,
                when,
                continue_on_error,
                workspace,
                parallel_group,
                retries,
                retry_delay_secs,
            }
        }
        StepDef::HelmDeploy {
            mut name,
            action,
            release,
            namespace,
            chart,
            chart_template,
            repo_url,
            version,
            helm_version,
            helm_image,
            values_files,
            values_inline,
            set,
            set_string,
            set_secrets,
            dependency_update,
            kubeconfig_credential,
            registry_credential,
            service_account,
            create_namespace,
            atomic,
            wait,
            dry_run,
            keep_history,
            revision,
            timeout_secs,
            extra_args,
            resources,
            when,
            continue_on_error,
            workspace,
            parallel_group,
            retries,
            retry_delay_secs,
        } => {
            name = format!("{name}-{suffix}");
            StepDef::HelmDeploy {
                name,
                action,
                release,
                namespace,
                chart,
                chart_template,
                repo_url,
                version,
                helm_version,
                helm_image,
                values_files,
                values_inline,
                set,
                set_string,
                set_secrets,
                dependency_update,
                kubeconfig_credential,
                registry_credential,
                service_account,
                create_namespace,
                atomic,
                wait,
                dry_run,
                keep_history,
                revision,
                timeout_secs,
                extra_args,
                resources,
                when,
                continue_on_error,
                workspace,
                parallel_group,
                retries,
                retry_delay_secs,
            }
        }
    }
}

fn common_label(common: &sunmao_shared::pipeline::StepCommon) -> String {
    format!("{:?}", common)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunmao_shared::pipeline::{ParamType, StepCommon, StepDef};

    #[test]
    fn expand_csv_items() {
        let inner: Vec<StepDef> = vec![StepDef::Wait {
            name: "wait-host".into(),
            duration_secs: 1,
            when: None,
            continue_on_error: false,
            workspace: false,
            parallel_group: None,
            retries: 0,
            retry_delay_secs: None,
        }];
        let steps = vec![StepDef::ForEach {
            name: "loop-hosts".into(),
            items: "10.0.0.1,10.0.0.2,10.0.0.3".into(),
            var: Some("host".into()),
            steps: inner,
            common: StepCommon::default(),
        }];
        let mut env = HashMap::new();
        env.insert("EXTRA".into(), "x".into());
        let expanded = expand_for_each(steps, &env).unwrap();
        assert_eq!(expanded.len(), 3);
        for (i, s) in expanded.iter().enumerate() {
            let name = s.name();
            assert!(name.contains("wait-host-loop-hosts"));
            assert!(name.contains(&format!("host=10.0.0.{}", i + 1)));
        }
    }

    #[test]
    fn expand_rejects_manual_approval() {
        let inner: Vec<StepDef> = vec![StepDef::ManualApproval {
            name: "approve".into(),
            prompt: None,
            approvers: None,
            timeout_secs: None,
            notify_url: None,
            notify_channel: sunmao_shared::pipeline::NotificationChannel::Auto,
            when: None,
            continue_on_error: false,
            workspace: false,
            parallel_group: None,
            retries: 0,
            retry_delay_secs: None,
        }];
        let steps = vec![StepDef::ForEach {
            name: "loop".into(),
            items: "a,b".into(),
            var: None,
            steps: inner,
            common: StepCommon::default(),
        }];
        let env = HashMap::new();
        let err = expand_for_each(steps, &env).unwrap_err();
        assert!(err.to_string().contains("manual_approval"));
    }

    #[test]
    fn expand_yaml_items() {
        let inner: Vec<StepDef> = vec![StepDef::Wait {
            name: "w".into(),
            duration_secs: 1,
            when: None,
            continue_on_error: false,
            workspace: false,
            parallel_group: None,
            retries: 0,
            retry_delay_secs: None,
        }];
        let steps = vec![StepDef::ForEach {
            name: "loop".into(),
            items: "from_yaml(\"[1, 2]\")".into(),
            var: None,
            steps: inner,
            common: StepCommon::default(),
        }];
        let env = HashMap::new();
        let expanded = expand_for_each(steps, &env).unwrap();
        assert_eq!(expanded.len(), 2);
    }

    #[test]
    fn limit_exceeded() {
        let inner: Vec<StepDef> = vec![StepDef::Wait {
            name: "w".into(),
            duration_secs: 1,
            when: None,
            continue_on_error: false,
            workspace: false,
            parallel_group: None,
            retries: 0,
            retry_delay_secs: None,
        }];
        let big_list: Vec<String> = (0..200).map(|i| i.to_string()).collect();
        let items_expr = big_list.join(",");
        let steps = vec![StepDef::ForEach {
            name: "loop".into(),
            items: items_expr,
            var: None,
            steps: inner,
            common: StepCommon::default(),
        }];
        let env = HashMap::new();
        let err = expand_for_each(steps, &env).unwrap_err();
        assert!(err.to_string().contains("exceeds limit"));
    }

    #[test]
    fn validate_pipeline_with_new_steps() {
        let yaml = r#"
name: new-types
steps:
  - type: render_template
    name: render-cfg
    template: tpl/app.conf.j2
    output: out/app.conf
  - type: for_each
    name: loop-hosts
    items: "h1,h2"
    var: host
    steps:
      - type: wait
        name: w
        duration_secs: 1
"#;
        let p = sunmao_shared::pipeline::PipelineDef::from_yaml(yaml).unwrap();
        assert!(p.validate().is_ok());
        // for_each 内含 manual_approval 应被拒绝
        let bad = r#"
name: bad
steps:
  - type: for_each
    name: loop
    items: "a,b"
    steps:
      - type: manual_approval
        name: approve
"#;
        let p2 = sunmao_shared::pipeline::PipelineDef::from_yaml(bad).unwrap();
        assert!(p2.validate().is_err());
        // ParamType::Bool 仅防止编译告警，无副作用
        let _ = ParamType::Bool;
    }
}

/// 把 minijinja::value::Value 转 serde_json::Value
fn minijinja_value_to_json(v: minijinja::value::Value) -> anyhow::Result<serde_json::Value> {
    let s = v.to_string();
    let trimmed = s.trim();
    if trimmed == "true" || trimmed == "false" {
        return Ok(serde_json::Value::Bool(trimmed == "true"));
    }
    if trimmed == "null" || trimmed == "None" {
        return Ok(serde_json::Value::Null);
    }
    if let Ok(i) = trimmed.parse::<i64>() {
        return Ok(serde_json::Value::from(i));
    }
    if let Ok(f) = trimmed.parse::<f64>() {
        return Ok(serde_json::json!(f));
    }
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        return Ok(serde_json::Value::String(
            trimmed[1..trimmed.len() - 1].to_string(),
        ));
    }
    serde_json::from_str(&s)
        .map_err(|e| anyhow::anyhow!("value not serializable: {} ({})", s, e))
}