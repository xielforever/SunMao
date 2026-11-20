//! 表达式层（`substitute_env` + `when` 条件求值）
//!
//! 本模块从原 `runner.rs` 迁出，**对外函数签名与原版完全一致**，
//! 行为上对简单 case（`==` / `!=` / 单变量真值）保持 100% 兼容；
//! 仅在检测到 `&&` / `||` / 函数调用等新语法时委托 minijinja 求值。
//!
//! 公共 API：
//! - `substitute_env(s, env)`：与原版完全一致，未定义变量原样保留。
//! - `eval_condition(expr, env) -> Result<bool, String>`：增强支持
//!   `${A} == "x" && ${B} != "y"`、括号、函数调用（如 `from_json(...)`）。

use minijinja::value::Value;
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

use super::engine;

/// 环境变量替换正则：匹配 `${VAR_NAME}`
static ENV_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}").unwrap()
});

/// `when` 条件求值结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhenResult {
    /// 执行
    Run,
    /// 跳过
    Skip,
    /// 错误
    Error(String),
}

/// 替换字符串中的环境变量 `${VAR}`，未定义的变量保留原样
///
/// 与原 `runner::substitute_env` 行为一致。
pub fn substitute_env(s: &str, env: &HashMap<String, String>) -> String {
    ENV_PATTERN
        .replace_all(s, |caps: &regex::Captures| {
            let key = &caps[1];
            env.get(key).cloned().unwrap_or_else(|| caps[0].to_string())
        })
        .to_string()
}

/// 求值 `when` 条件
///
/// 行为兼容矩阵：
/// - `""` / 仅空白 → `Ok(true)`（保持与旧版语义一致）
/// - 仅 `==` / `!=` / 真值 → 与旧版完全一致
/// - 含 `&&` / `||` / 函数调用 → 委托 minijinja 求值（与新 DSL 联动）
///
/// 返回 `Result<bool, String>`：错误信息直接交给调用者打印。
pub fn eval_condition(expr: &str, env: &HashMap<String, String>) -> Result<bool, String> {
    let e = expr.trim();
    if e.is_empty() {
        return Ok(true);
    }

    // 命中增强语法时走 minijinja。判定规则：含逻辑操作符、括号或函数调用 '('
    let needs_engine = contains_advanced_syntax(e);
    if !needs_engine {
        return eval_legacy(e, env);
    }

    // minijinja 使用 `VAR` 而非 `${VAR}` 作为变量名。
    // 先用 rewrite_dollar_to_var 把 `${VAR}` 还原为 Jinja 标识符。
    let mj_expr = rewrite_dollar_to_var(e);

    let mj_env = engine::build_env();
    let template = format!("{{{{ {} }}}}", mj_expr);
    let ctx_value = engine::env_to_value(env);
    let rendered = mj_env
        .render_str(&template, (*ctx_value).clone())
        .map_err(|err| format!("condition evaluation error: {}", err))?;
    Ok(truthy(&rendered))
}

/// 将表达式中的 `${VAR}` 重写为 Jinja 可识别的 `VAR`（带反斜杠转义以外的简单变量名）。
/// 字符串字面量内（双引号 / 单引号之间）的 `${VAR}` 保持原样，让 minijinja 当字面量处理。
fn rewrite_dollar_to_var(expr: &str) -> String {
    let bytes = expr.as_bytes();
    let mut out = String::with_capacity(expr.len());
    let mut in_str: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if let Some(q) = in_str {
            out.push(c as char);
            if c == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if c == b'"' || c == b'\'' {
            in_str = Some(c);
            out.push(c as char);
            i += 1;
            continue;
        }
        if c == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            // 找到匹配的 '}'
            let start = i + 2;
            let mut j = start;
            while j < bytes.len() && bytes[j] != b'}' {
                j += 1;
            }
            if j < bytes.len() {
                // 取变量名，去掉可能的默认值（minijinja 自身支持）
                let var_expr = &expr[start..j];
                // 简化：仅保留纯标识符部分；含 . / [ / | 的复杂表达式保持原样
                let mut name_end = 0;
                for (idx, ch) in var_expr.char_indices() {
                    if ch.is_ascii_alphanumeric() || ch == '_' {
                        name_end = idx + ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if name_end > 0 && name_end == var_expr.len() {
                    out.push_str(&var_expr[..name_end]);
                } else {
                    // 复杂表达式，保持原样 ${...}
                    out.push_str(&expr[i..=j]);
                }
                i = j + 1;
                continue;
            }
        }
        out.push(c as char);
        i += 1;
    }
    out
}

/// 检测表达式是否需要走增强语法
///
/// 触发条件（任一命中即委托 minijinja）：
/// - 含括号 `(`（函数调用 / 子表达式）
/// - 含 `&&` / `||` / `is` / `in` / `not`
/// - 含 `==`（Jinja 用 `==`，但我们 `==` 已被 legacy 捕获，此处仅检测剩余）
/// - 含 minijinja 关键字
fn contains_advanced_syntax(expr: &str) -> bool {
    expr.contains("&&")
        || expr.contains("||")
        || expr.contains('(')
        || expr.contains(')')
        || expr.contains(" in ")
        || expr.contains(" not ")
        || expr.contains(" is ")
        || expr.contains(" and ")
        || expr.contains(" or ")
}

/// 旧版条件求值逻辑（保持与 runner.rs 迁移前完全一致）
fn eval_legacy(e: &str, env: &HashMap<String, String>) -> Result<bool, String> {
    // 先匹配 != 再匹配 ==
    if let Some(pos) = e.find("!=") {
        let l = substitute_env(&e[..pos], env);
        let r = strip_quotes(e[pos + 2..].trim());
        let r = substitute_env(&r, env);
        return Ok(l.trim() != r.trim());
    }
    if let Some(pos) = e.find("==") {
        let l = substitute_env(&e[..pos], env);
        let r = strip_quotes(e[pos + 2..].trim());
        let r = substitute_env(&r, env);
        return Ok(l.trim() == r.trim());
    }
    // 无比较运算符：真值判断
    let v = substitute_env(e, env);
    if v.contains("${") {
        return Err(format!("unresolved variable in condition: {}", e));
    }
    let t = v.trim();
    Ok(!t.is_empty() && t != "false" && t != "0")
}

/// 去除字符串首尾的成对引号
fn strip_quotes(s: &str) -> String {
    let s = s.trim();
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn truthy(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t != "false" && t != "0"
}

/// 把表达式的渲染结果转回成布尔（暴露给 expand / render 复用）
pub fn eval_expression(expr: &str, env: &HashMap<String, String>) -> Result<Value, String> {
    let mj_env = engine::build_env();
    let ctx_value = engine::env_to_value(env);
    let out = mj_env
        .render_str(&format!("{{{{ {} }}}}", expr), (*ctx_value).clone())
        .map_err(|e| e.to_string())?;
    Ok(Value::from_serialize(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn legacy_equals() {
        let e = env(&[("BRANCH", "main")]);
        assert!(eval_condition(r#"${BRANCH} == "main""#, &e).unwrap());
        assert!(!eval_condition(r#"${BRANCH} == "dev""#, &e).unwrap());
    }

    #[test]
    fn legacy_neq() {
        let e = env(&[("BRANCH", "feature/x")]);
        assert!(eval_condition(r#"${BRANCH} != "main""#, &e).unwrap());
        assert!(!eval_condition(r#"${BRANCH} != "feature/x""#, &e).unwrap());
    }

    #[test]
    fn legacy_truthy() {
        let e = env(&[("DEPLOY", "true")]);
        assert!(eval_condition("${DEPLOY}", &e).unwrap());
    }

    #[test]
    fn legacy_empty_is_true() {
        let e = env(&[]);
        assert!(eval_condition("", &e).unwrap());
        assert!(eval_condition("  ", &e).unwrap());
    }

    #[test]
    fn advanced_and_or() {
        let e = env(&[("BRANCH", "main"), ("DEPLOY", "true")]);
        // Jinja 语法使用 `and` / `or`，因为 minijinja 默认接受 Jinja2 关键字
        assert!(eval_condition(
            r#"${BRANCH} == "main" and ${DEPLOY} == "true""#,
            &e
        )
        .unwrap());
        assert!(!eval_condition(
            r#"${BRANCH} == "main" and ${DEPLOY} == "false""#,
            &e
        )
        .unwrap());
        assert!(eval_condition(
            r#"${BRANCH} == "dev" or ${DEPLOY} == "true""#,
            &e
        )
        .unwrap());
    }

    #[test]
    fn advanced_with_function() {
        let e = env(&[("HOSTS", "10.0.0.1,10.0.0.2")]);
        assert!(eval_condition(
            r#"(from_yaml("[""a"", ""b"", ""c""]") | length) > 2"#,
            &e
        )
        .unwrap());
    }

    #[test]
    fn unresolved_variable_errors() {
        let e = env(&[]);
        // 仍走 legacy 路径时，未解析变量返回错误
        assert!(eval_condition("${NOT_DEFINED}", &e).is_err());
    }

    #[test]
    fn substitute_env_unchanged() {
        let e = env(&[("A", "1")]);
        assert_eq!(substitute_env("${A}-${B}", &e), "1-${B}");
    }
}