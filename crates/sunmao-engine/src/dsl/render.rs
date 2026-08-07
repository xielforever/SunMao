//! 模板渲染：`render_template` step 的渲染逻辑
//!
//! 读取工作区内的模板文件 → 用白名单 minijinja 环境渲染 → 写回。
//! 路径限定在 `work_dir/{build_id}`，禁止路径穿越。

use minijinja::value::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::engine;

/// 校验目标路径在工作区内且不存在 `..` 路径穿越
pub fn safe_join(work_dir: &Path, rel: &str) -> anyhow::Result<PathBuf> {
    let rel = rel.trim_start_matches('/');
    if rel.contains("..") {
        return Err(anyhow::anyhow!(
            "path traversal not allowed: '{}'",
            rel
        ));
    }
    let target = work_dir.join(rel);
    let target_display = target.display().to_string();
    let canonical_work = work_dir
        .canonicalize()
        .unwrap_or_else(|_| work_dir.to_path_buf());
    // 若目标文件还不存在，用父目录规范化判断
    let probe = if target.exists() {
        target.canonicalize()?
    } else {
        target
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .map(|parent| parent.join(target.file_name().unwrap_or_default()))
            .unwrap_or(target)
    };
    if !probe.starts_with(&canonical_work) {
        return Err(anyhow::anyhow!(
            "output path escapes work_dir: '{}'",
            target_display
        ));
    }
    Ok(probe)
}

/// 渲染字符串模板（供 step / `for_each` items 共用）
pub fn render_str(
    template: &str,
    env: &HashMap<String, String>,
) -> anyhow::Result<String> {
    let mj_env = engine::build_env();
    let ctx_value = engine::env_to_value(env);
    let out = mj_env
        .render_str(template, (*ctx_value).clone())
        .map_err(|e| anyhow::anyhow!("template render error: {}", e))?;
    Ok(engine::truncate_output(out))
}

/// 读取文件 → 渲染 → 写回
pub async fn render_file(
    work_dir: &Path,
    template_path: &str,
    output_path: &str,
    env: &HashMap<String, String>,
) -> anyhow::Result<()> {
    let tpl_full = safe_join(work_dir, template_path)?;
    let out_full = safe_join(work_dir, output_path)?;

    let template_src = tokio::fs::read_to_string(&tpl_full).await.map_err(|e| {
        anyhow::anyhow!(
            "failed to read template '{}': {}",
            tpl_full.display(),
            e
        )
    })?;

    let rendered = render_str(&template_src, env)?;

    if let Some(parent) = out_full.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&out_full, rendered.as_bytes()).await?;
    Ok(())
}

/// 字符串模板求值：返回任意 Value（数组 / 字符串 / 数字），供 `for_each.items` 使用
pub fn eval_value(
    expr: &str,
    env: &HashMap<String, String>,
) -> anyhow::Result<Value> {
    let mj_env = engine::build_env();
    let ctx_value = engine::env_to_value(env);
    let out = mj_env
        .render_str(&format!("{{{{ {} }}}}", expr), (*ctx_value).clone())
        .map_err(|e| anyhow::anyhow!("expression eval error: {}", e))?;
    Ok(Value::from(out))
}