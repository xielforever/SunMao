//! Render Template 步骤
//!
//! 读取工作区内的模板 → 用白名单 minijinja 环境渲染 → 写回目标路径。
//! 取代裸 shell 的 `sed -i 's/${A}/${B}/g'` 之类变量替换写法。

use crate::dsl::render;
use crate::log_capture::LogCapture;
use std::collections::HashMap;
use std::path::Path;

/// 执行 Render Template
pub async fn execute(
    work_dir: &str,
    template_path: &str,
    output_path: &str,
    extra_vars: Option<&HashMap<String, String>>,
    env: &HashMap<String, String>,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let work_path = Path::new(work_dir);

    log.append(&format!(
        "[render_template] template={} output={}\n",
        template_path, output_path
    ));

    // 合并 env + extra_vars（extra_vars 优先，便于覆盖）
    let mut merged = env.clone();
    if let Some(vars) = extra_vars {
        for (k, v) in vars {
            merged.insert(k.clone(), v.clone());
        }
    }

    render::render_file(work_path, template_path, output_path, &merged).await?;
    log.append("[render_template] rendered successfully.\n");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_simple() {
        let mut env = HashMap::new();
        env.insert("NAME".into(), "world".into());
        let out = render::render_str("hello {{ NAME }}", &env).unwrap();
        assert_eq!(out, "hello world");
    }

    #[test]
    fn render_with_filter() {
        let mut env = HashMap::new();
        env.insert("X".into(), "abc".into());
        let out = render::render_str("{{ X | upper }}", &env).unwrap();
        assert_eq!(out, "ABC");
    }

    #[test]
    fn render_with_default() {
        let env = HashMap::new();
        let out = render::render_str("{{ MISSING | default('fallback') }}", &env).unwrap();
        assert_eq!(out, "fallback");
    }
}