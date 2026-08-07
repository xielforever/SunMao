//! minijinja 环境构造
//!
//! 所有 DSL 构件（expr / render / expand）共享同一份只读白名单环境：
//! - 全局函数：`from_json` / `from_yaml` / `get` / `b64encode` / `b64decode`
//! - 内置过滤器：`upper` / `lower` / `default` / `regex_replace`
//! - **不注册任何文件系统 / 网络全局函数**：防止越权调用。
//! - 渲染输出受 `MAX_RENDER_BYTES` 上限保护。
//!
//! 调用方按上下文（env 变量表 + 局部作用域）构造 `minijinja::Context`，
//! 然后通过 [`render`] / [`eval`] 调用。

use minijinja::value::Value;
use minijinja::{Environment, Error as MjError};
use std::collections::HashMap;
use std::sync::Arc;

use super::MAX_RENDER_BYTES;

/// 构建白名单 minijinja 环境（无副作用全局函数）
pub fn build_env() -> Environment<'static> {
    let mut env = Environment::new();

    // ---- 全局函数 ----
    // from_json: 解析 JSON 字符串为对象，便于访问嵌套字段
    env.add_function("from_json", |s: String| -> Result<Value, MjError> {
        serde_json::from_str::<serde_json::Value>(&s)
            .map(Value::from_serialize)
            .map_err(|e| MjError::new(minijinja::ErrorKind::InvalidOperation, e.to_string()))
    });

    // from_yaml: 解析 YAML 字符串为对象
    env.add_function("from_yaml", |s: String| -> Result<Value, MjError> {
        serde_yaml::from_str::<serde_yaml::Value>(&s)
            .map(Value::from_serialize)
            .map_err(|e| MjError::new(minijinja::ErrorKind::InvalidOperation, e.to_string()))
    });

    // get(obj, "a.b.c"): 路径取值；缺路径返回 Value::Undefined（调用方决定 default）
    env.add_function("get", |obj: Value, path: String| -> Value {
        let mut cur = obj;
        for seg in path.split('.') {
            if seg.is_empty() {
                continue;
            }
            cur = match cur.get_attr(seg) {
                Ok(v) => v,
                Err(_) => return Value::UNDEFINED,
            };
        }
        cur
    });

    // b64encode / b64decode
    env.add_function("b64encode", |s: String| -> String {
        base64_encode(&s)
    });
    env.add_function("b64decode", |s: String| -> Result<String, MjError> {
        base64_decode(&s).map_err(|e| MjError::new(minijinja::ErrorKind::InvalidOperation, e.to_string()))
    });

    // ---- 过滤器 ----
    env.add_filter("upper", |s: String| s.to_uppercase());
    env.add_filter("lower", |s: String| s.to_lowercase());
    env.add_filter("default", |v: Value, default: String| -> String {
        if v.is_undefined() || v.is_none() {
            default
        } else {
            v.to_string()
        }
    });
    env.add_filter(
        "regex_replace",
        |s: String, pattern: String, replacement: String| -> Result<String, MjError> {
            let re = regex::Regex::new(&pattern).map_err(|e| {
                MjError::new(minijinja::ErrorKind::InvalidOperation, format!("bad regex: {}", e))
            })?;
            Ok(re.replace_all(&s, replacement.as_str()).into_owned())
        },
    );

    env
}

/// 把 env 变量表（HashMap）转换为 minijinja 可消费的 Value
pub fn env_to_value(env: &HashMap<String, String>) -> Arc<Value> {
    // 字符串全部保留为 String；minijinja 内部会做 to_string()
    let obj: serde_json::Value =
        serde_json::to_value(env).unwrap_or_else(|_| serde_json::json!({}));
    Arc::new(Value::from_serialize(obj))
}

fn base64_encode(s: &str) -> String {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;
    B64.encode(s.as_bytes())
}

fn base64_decode(s: &str) -> anyhow::Result<String> {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;
    let bytes = B64
        .decode(s.as_bytes())
        .map_err(|e| anyhow::anyhow!("invalid base64: {}", e))?;
    Ok(String::from_utf8(bytes)?)
}

/// 把模板渲染输出截断到 `MAX_RENDER_BYTES`
pub fn truncate_output(s: String) -> String {
    if s.len() <= MAX_RENDER_BYTES {
        s
    } else {
        let mut t = s;
        t.truncate(MAX_RENDER_BYTES);
        t.push_str("\n...[truncated by sunmao dsl]\n");
        t
    }
}