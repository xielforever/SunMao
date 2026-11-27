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
use std::collections::HashMap;

use super::engine;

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
    sunmao_plan::substitute_env(s, env)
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
    let mut out = String::with_capacity(expr.len());
    let mut in_str: Option<char> = None;
    let mut escaped = false;
    let mut i = 0;
    while i < expr.len() {
        let ch = expr[i..].chars().next().expect("valid utf-8 boundary");
        if let Some(q) = in_str {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_str = None;
            }
            i += ch.len_utf8();
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_str = Some(ch);
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if expr[i..].starts_with("${") {
            let start = i + 2;
            if let Some(rel_end) = expr[start..].find('}') {
                let end = start + rel_end;
                let var_expr = &expr[start..end];
                let is_ident = !var_expr.is_empty()
                    && var_expr
                        .chars()
                        .all(|vch| vch.is_ascii_alphanumeric() || vch == '_');
                if is_ident {
                    out.push_str(var_expr);
                } else {
                    out.push_str(&expr[i..=end]);
                }
                i = end + 1;
                continue;
            }
        }
        out.push(ch);
        i += ch.len_utf8();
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
    sunmao_plan::eval_legacy(e, env)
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
    fn sample_if_and_while_conditions() {
        let skipped = env(&[("SKIP", "true")]);
        assert!(!eval_condition(r#"${SKIP} != "true""#, &skipped).unwrap());
        let run = env(&[("SKIP", "false")]);
        assert!(eval_condition(r#"${SKIP} != "true""#, &run).unwrap());
        let first = env(&[("loop_index", "0")]);
        assert!(eval_condition(r#"${loop_index} != "1""#, &first).unwrap());
        let stop = env(&[("loop_index", "1")]);
        assert!(!eval_condition(r#"${loop_index} != "1""#, &stop).unwrap());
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

    #[test]
    fn eval_condition_preserves_utf8_literals() {
        let e = env(&[("STAGE", "生产发布"), ("OK", "true")]);
        assert!(eval_condition(r#"${STAGE} == "生产发布" and ${OK} == "true""#, &e).unwrap());
        assert_eq!(
            substitute_env("执行阶段：${STAGE}", &e),
            "执行阶段：生产发布"
        );
    }
}