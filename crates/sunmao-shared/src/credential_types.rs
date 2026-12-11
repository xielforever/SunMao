//! 凭证类型元模型（Schema）、能力标签与数据校验模块
//!
//! 内置凭证类型与管理员创建的自定义凭证类型同构存储于 `credential_types` 表。
//! 本模块负责：
//! 1. 定义 `CredentialType` / `CredentialFieldDef` 结构与校验规则；
//! 2. 按 Schema + `visible_when` + 更新留空保留规则校验并规范化凭证 `data`；
//! 3. 推导显式 `secret_keys` 与严格默认关闭的 `plain_fields`（脱敏回显白名单）。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use std::collections::{BTreeSet, HashSet};

use crate::error::{AppError, AppResult};

pub const VALID_CATEGORIES: &[&str] = &["git", "registry", "infra", "generic", "custom"];
pub const VALID_TONES: &[&str] = &[
    "indigo", "teal", "sky", "amber", "emerald", "slate", "rose", "violet",
];
pub const VALID_INPUT_TYPES: &[&str] = &[
    "text", "password", "textarea", "select", "boolean", "file", "kv",
];

/// 系统内部维护、由平台根据仓库/凭证生成或填充的非用户输入元数据键（不作为普通字段展示）
pub const INTERNAL_CREDENTIAL_DATA_KEYS: &[&str] = &["account_url"];

/// 下拉字段选项
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldOption {
    pub value: String,
    pub label: String,
}

/// 字段联动显示条件：当 `field` 当前值属于 `values` 时该字段激活并参与校验
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldVisibility {
    pub field: String,
    pub values: Vec<String>,
}

/// 凭证字段 Schema 定义
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CredentialFieldDef {
    pub key: String,
    pub label: String,
    pub input_type: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub secret: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<FieldOption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_when: Option<FieldVisibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename_field: Option<String>,
}

/// 数据库表 `credential_types` 模型
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct CredentialType {
    pub type_key: String,
    pub label: String,
    pub category: String,
    pub tone: String,
    pub description: String,
    pub capabilities: Vec<String>,
    pub schema_version: i16,
    pub fields: serde_json::Value,
    pub injection_defaults: serde_json::Value,
    pub test_driver: Option<String>,
    pub is_builtin: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl CredentialType {
    /// 解析 `fields` JSONB 为结构化字段定义列表
    pub fn parsed_fields(&self) -> AppResult<Vec<CredentialFieldDef>> {
        serde_json::from_value(self.fields.clone()).map_err(|e| {
            AppError::Internal(format!(
                "invalid schema fields on credential type '{}': {e}",
                self.type_key
            ))
        })
    }
}

/// 校验凭证类型 `type_key` 格式：`^[a-z][a-z0-9_]{1,47}$`
pub fn validate_type_key(key: &str) -> AppResult<()> {
    let trimmed = key.trim();
    let len = trimmed.len();
    if !(2..=48).contains(&len) {
        return Err(AppError::Validation(
            "type_key 长度必须在 2 到 48 个字符之间".into(),
        ));
    }
    let mut chars = trimmed.chars();
    let first = chars.next().unwrap_or('_');
    if !first.is_ascii_lowercase() {
        return Err(AppError::Validation(
            "type_key 必须以小写英文字母开头，仅允许小写字母、数字和下划线".into(),
        ));
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
        return Err(AppError::Validation(
            "type_key 只能包含小写字母、数字和下划线".into(),
        ));
    }
    Ok(())
}

pub fn validate_category(category: &str) -> AppResult<String> {
    let norm = category.trim().to_ascii_lowercase();
    if !VALID_CATEGORIES.contains(&norm.as_str()) {
        return Err(AppError::Validation(format!(
            "category 必须是以下值之一: {}",
            VALID_CATEGORIES.join(", ")
        )));
    }
    Ok(norm)
}

pub fn validate_tone(tone: &str) -> AppResult<String> {
    let norm = tone.trim().to_ascii_lowercase();
    if !VALID_TONES.contains(&norm.as_str()) {
        return Err(AppError::Validation(format!(
            "tone 必须是以下值之一: {}",
            VALID_TONES.join(", ")
        )));
    }
    Ok(norm)
}

/// 校验字段键名：不允许保留系统键或空白，非 `kv` 必须符合标识符规则
fn validate_field_key(key: &str) -> AppResult<()> {
    let trimmed = key.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(AppError::Validation(format!(
            "字段 key '{}' 长度必须在 1~64 之间",
            key
        )));
    }
    if INTERNAL_CREDENTIAL_DATA_KEYS.contains(&trimmed) {
        return Err(AppError::Validation(format!(
            "字段 key '{}' 为系统保留名称",
            trimmed
        )));
    }
    let mut chars = trimmed.chars();
    let first = chars.next().unwrap_or('_');
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(AppError::Validation(format!(
            "字段 key '{}' 必须以字母或下划线开头",
            trimmed
        )));
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(AppError::Validation(format!(
            "字段 key '{}' 只能包含字母、数字和下划线",
            trimmed
        )));
    }
    Ok(())
}

/// 校验管理员提交的凭证字段 Schema 列表
pub fn validate_field_defs(fields: &[CredentialFieldDef]) -> AppResult<()> {
    if fields.is_empty() {
        return Err(AppError::Validation("凭证类型至少需要定义一个字段".into()));
    }
    let has_kv = fields.iter().any(|f| f.input_type == "kv");
    if has_kv && fields.len() > 1 {
        return Err(AppError::Validation(
            "kv 动态键值对字段不能与固定字段混用".into(),
        ));
    }
    let mut seen = HashSet::new();
    for f in fields {
        if f.label.trim().is_empty() {
            return Err(AppError::Validation(format!(
                "字段 '{}' 缺少显示名称 label",
                f.key
            )));
        }
        if !VALID_INPUT_TYPES.contains(&f.input_type.as_str()) {
            return Err(AppError::Validation(format!(
                "字段 '{}' 的 input_type '{}' 无效",
                f.key, f.input_type
            )));
        }
        if f.input_type != "kv" {
            validate_field_key(&f.key)?;
        }
        if !seen.insert(f.key.trim().to_string()) {
            return Err(AppError::Validation(format!(
                "存在重复字段 key '{}'",
                f.key
            )));
        }
        if f.input_type == "select" {
            let empty_opts = f.options.as_ref().map_or(true, |o| o.is_empty());
            if empty_opts {
                return Err(AppError::Validation(format!(
                    "下拉字段 '{}' 至少需要一个选项",
                    f.key
                )));
            }
        }
    }
    Ok(())
}

/// 根据字段列表推导自定义凭证类型的能力标签
pub fn derive_custom_capabilities(fields: &[CredentialFieldDef]) -> Vec<String> {
    let mut caps = vec!["pipeline_env".to_string()];
    if fields.iter().any(|f| f.input_type == "file") {
        caps.push("pipeline_file".to_string());
    }
    caps
}

pub fn is_kv_type(fields: &[CredentialFieldDef]) -> bool {
    fields.len() == 1 && fields[0].input_type == "kv"
}

fn value_as_match_str(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.trim().to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn is_field_visible(field: &CredentialFieldDef, data: &serde_json::Map<String, serde_json::Value>) -> bool {
    let Some(cond) = &field.visible_when else {
        return true;
    };
    let current = data
        .get(&cond.field)
        .and_then(value_as_match_str)
        .unwrap_or_default();
    cond.values.iter().any(|allowed| allowed == &current)
}

fn is_empty_value(v: Option<&serde_json::Value>) -> bool {
    match v {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::String(s)) => s.trim().is_empty(),
        _ => false,
    }
}

/// 按类型 Schema 校验并规范化凭证实例 `data`，并推导出显式 `secret_keys`。
///
/// - 新建时 `existing_data = None`；
/// - 更新/轮换时传入 `existing_data` 与 `existing_secret_keys`：
///   若敏感字段留空 (`""`) 或未提交，则保留原有密文/值，实现“不重输即可保留旧密钥”。
pub fn validate_and_prepare_credential_data(
    schema: &CredentialType,
    raw_data: &serde_json::Value,
    requested_secret_keys: Option<&[String]>,
    existing_data: Option<&serde_json::Value>,
    existing_secret_keys: Option<&[String]>,
) -> AppResult<(serde_json::Value, Vec<String>)> {
    let Some(raw_obj) = raw_data.as_object() else {
        return Err(AppError::Validation("凭证 data 必须是 JSON 对象".into()));
    };
    let fields = schema.parsed_fields()?;

    if is_kv_type(&fields) {
        return prepare_kv_credential_data(
            raw_obj,
            requested_secret_keys,
            existing_data.and_then(|v| v.as_object()),
            existing_secret_keys,
        );
    }

    let existing_obj = existing_data.and_then(|v| v.as_object());
    let mut out = serde_json::Map::new();

    // 保留非用户输入但由系统维护的字段（如 git_token 的 account_url）
    for sys_key in INTERNAL_CREDENTIAL_DATA_KEYS {
        if let Some(v) = existing_obj.and_then(|m| m.get(*sys_key)) {
            out.insert((*sys_key).to_string(), v.clone());
        }
        if let Some(v) = raw_obj.get(*sys_key) {
            if !is_empty_value(Some(v)) {
                out.insert((*sys_key).to_string(), v.clone());
            }
        }
    }

    // 第一遍：先填入基础/默认值（用于判断 visible_when 条件）
    for f in &fields {
        let submitted = raw_obj.get(&f.key);
        let existing_val = existing_obj.and_then(|m| m.get(&f.key));

        let val = if f.secret {
            match submitted {
                Some(v) if !is_empty_value(Some(v)) => v.clone(),
                _ => {
                    if let Some(prev) = existing_val {
                        prev.clone()
                    } else if let Some(def) = &f.default {
                        def.clone()
                    } else {
                        serde_json::Value::Null
                    }
                }
            }
        } else {
            match submitted {
                Some(serde_json::Value::Null) => {
                    f.default.clone().unwrap_or(serde_json::Value::Null)
                }
                Some(v) => v.clone(),
                None => existing_val
                    .cloned()
                    .or_else(|| f.default.clone())
                    .unwrap_or(serde_json::Value::Null),
            }
        };

        if !matches!(val, serde_json::Value::Null) {
            out.insert(f.key.clone(), val);
        }
    }

    // 第二遍：按 visible_when 与类型特定业务规则做校验，并推导 secret_keys
    let mut secret_keys_set: BTreeSet<String> = BTreeSet::new();
    for f in &fields {
        if f.secret {
            secret_keys_set.insert(f.key.clone());
        }
        let visible = is_field_visible(f, &out);
        let val = out.get(&f.key);

        if !visible {
            // 条件隐藏的字段移除或清空，避免残留旧认证方式的数据
            out.remove(&f.key);
            continue;
        }

        if f.required && is_empty_value(val) {
            return Err(AppError::Validation(format!(
                "缺少必填字段 '{}' ({})",
                f.label, f.key
            )));
        }

        if let Some(v) = val {
            match f.input_type.as_str() {
                "boolean" => {
                    if !v.is_boolean() {
                        return Err(AppError::Validation(format!(
                            "字段 '{}' ({}) 必须是布尔值",
                            f.label, f.key
                        )));
                    }
                }
                "select" => {
                    if let Some(s) = v.as_str() {
                        if let Some(opts) = &f.options {
                            if !opts.iter().any(|o| o.value == s) {
                                return Err(AppError::Validation(format!(
                                    "字段 '{}' ({}) 的值 '{}' 不在允许选项中",
                                    f.label, f.key, s
                                )));
                            }
                        }
                    } else {
                        return Err(AppError::Validation(format!(
                            "字段 '{}' ({}) 必须是字符串选项",
                            f.label, f.key
                        )));
                    }
                }
                _ => {
                    if !v.is_string() {
                        return Err(AppError::Validation(format!(
                            "字段 '{}' ({}) 必须是文本值",
                            f.label, f.key
                        )));
                    }
                }
            }
        }
    }

    // registry 特殊关联必填规则：auth_mode == "basic" 时强制要求 username + password
    if schema.type_key == "registry" {
        let auth_mode = out
            .get("auth_mode")
            .and_then(|v| v.as_str())
            .unwrap_or("basic");
        if auth_mode == "basic" {
            if is_empty_value(out.get("username")) {
                return Err(AppError::Validation(
                    "镜像仓库选择账号密码认证时必须填写 username".into(),
                ));
            }
            if is_empty_value(out.get("password")) {
                return Err(AppError::Validation(
                    "镜像仓库选择账号密码认证时必须填写 password".into(),
                ));
            }
        }
    }

    // 保留所有 schema_fields 中声明了 secret=true 且在 out 中出现的键（即便是默认 secret_keys）
    let secret_keys: Vec<String> = secret_keys_set.into_iter().collect();
    Ok((serde_json::Value::Object(out), secret_keys))
}

fn prepare_kv_credential_data(
    raw_obj: &serde_json::Map<String, serde_json::Value>,
    requested_secret_keys: Option<&[String]>,
    existing_obj: Option<&serde_json::Map<String, serde_json::Value>>,
    existing_secret_keys: Option<&[String]>,
) -> AppResult<(serde_json::Value, Vec<String>)> {
    let existing_sec_set: HashSet<&str> = existing_secret_keys
        .unwrap_or(&[])
        .iter()
        .map(String::as_str)
        .collect();
    let req_sec_set: Option<HashSet<String>> = requested_secret_keys
        .map(|keys| keys.iter().map(|k| k.trim().to_string()).collect());

    let mut out = serde_json::Map::new();
    let mut final_secrets = BTreeSet::new();

    for (raw_k, raw_v) in raw_obj {
        let k = raw_k.trim();
        if k.is_empty() {
            return Err(AppError::Validation("键值对中存在空键名".into()));
        }
        if INTERNAL_CREDENTIAL_DATA_KEYS.contains(&k) {
            continue;
        }
        // key 仅允许常见环境变量字符，防止注入非法 shell 变量名
        if !k
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Err(AppError::Validation(format!(
                "键值对键名 '{}' 仅允许字母、数字、下划线、连字符或点",
                k
            )));
        }

        let is_secret = match &req_sec_set {
            Some(set) => set.contains(k),
            None => {
                if let Some(prev_sec) = existing_secret_keys {
                    let _ = prev_sec;
                    existing_sec_set.contains(k) || !existing_obj.map_or(false, |m| m.contains_key(k))
                } else {
                    true // 新建未传 secret_keys 时默认全量敏感（安全关闭）
                }
            }
        };

        let val_str = match raw_v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            _ => {
                return Err(AppError::Validation(format!(
                    "键 '{}' 的值必须是字符串或标量",
                    k
                )));
            }
        };

        let final_val = if is_secret && val_str.is_empty() {
            if let Some(prev) = existing_obj.and_then(|m| m.get(k)) {
                prev.clone()
            } else {
                serde_json::Value::String(String::new())
            }
        } else {
            serde_json::Value::String(val_str)
        };

        if final_val
            .as_str()
            .is_some_and(|s| s.is_empty() && !is_secret)
        {
            // 非敏感空串允许保存
        }

        out.insert(k.to_string(), final_val);
        if is_secret {
            final_secrets.insert(k.to_string());
        }
    }

    if out.is_empty() {
        return Err(AppError::Validation("键值密钥组至少需要包含一条记录".into()));
    }

    Ok((
        serde_json::Value::Object(out),
        final_secrets.into_iter().collect(),
    ))
}

/// 根据显式 `secret_keys` 与类型 Schema 计算脱敏响应中的 `field_keys` 与 `plain_fields`。
///
/// 采用 **默认安全关闭 (Default-Closed)** 原则：
/// - 只有明确不在 `secret_keys`、不是 `enc:` 密文、且被 Schema 声明 `secret=false`（或属于 `secret_kv` 中未被标为敏感的键）
///   才允许放进 `plain_fields`；其余任何字段一律不回传值，只暴露键名 `field_keys`。
pub fn compute_plain_fields(
    data: &serde_json::Value,
    secret_keys: &[String],
    schema_fields: &[CredentialFieldDef],
) -> (Vec<String>, serde_json::Map<String, serde_json::Value>) {
    let Some(obj) = data.as_object() else {
        return (Vec::new(), serde_json::Map::new());
    };
    let kv_mode = is_kv_type(schema_fields);
    let declared_plain: HashSet<&str> = schema_fields
        .iter()
        .filter(|f| !f.secret)
        .map(|f| f.key.as_str())
        .collect();
    let secret_set: HashSet<&str> = secret_keys.iter().map(String::as_str).collect();

    let mut keys: Vec<String> = obj
        .keys()
        .filter(|k| !INTERNAL_CREDENTIAL_DATA_KEYS.contains(&k.as_str()))
        .cloned()
        .collect();
    keys.sort();

    let mut plain_fields = serde_json::Map::new();
    for k in &keys {
        if secret_set.contains(k.as_str()) {
            continue;
        }
        let Some(v) = obj.get(k) else { continue };
        if v.as_str().is_some_and(|s| s.starts_with("enc:")) {
            continue;
        }
        if kv_mode || declared_plain.contains(k.as_str()) {
            plain_fields.insert(k.clone(), v.clone());
        }
    }

    (keys, plain_fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_git_schema() -> CredentialType {
        CredentialType {
            type_key: "git_token".into(),
            label: "Git 访问令牌".into(),
            category: "git".into(),
            tone: "indigo".into(),
            description: String::new(),
            capabilities: vec!["git_clone".into(), "git_api".into(), "pipeline_env".into(), "testable".into()],
            schema_version: 1,
            fields: serde_json::json!([
                {"key":"provider","label":"平台","input_type":"select","required":true,"secret":false,"default":"gitlab","options":[{"value":"github","label":"GitHub"},{"value":"gitee","label":"Gitee"},{"value":"gitlab","label":"GitLab"},{"value":"generic","label":"Generic"}]},
                {"key":"base_url","label":"URL","input_type":"text","required":false,"secret":false,"visible_when":{"field":"provider","values":["gitlab","generic"]}},
                {"key":"username","label":"用户名","input_type":"text","required":false,"secret":false},
                {"key":"token","label":"令牌","input_type":"password","required":true,"secret":true}
            ]),
            injection_defaults: serde_json::json!({}),
            test_driver: Some("git_host".into()),
            is_builtin: true,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn sample_kv_schema() -> CredentialType {
        CredentialType {
            type_key: "secret_kv".into(),
            label: "键值密钥组".into(),
            category: "generic".into(),
            tone: "violet".into(),
            description: String::new(),
            capabilities: vec!["pipeline_env".into()],
            schema_version: 1,
            fields: serde_json::json!([
                {"key":"*","label":"键值对","input_type":"kv","required":true,"secret":true}
            ]),
            injection_defaults: serde_json::json!({}),
            test_driver: None,
            is_builtin: true,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn test_validate_type_key_rules() {
        assert!(validate_type_key("aliyun_oss").is_ok());
        assert!(validate_type_key("a1").is_ok());
        assert!(validate_type_key("a").is_err());
        assert!(validate_type_key("1abc").is_err());
        assert!(validate_type_key("Aliyun").is_err());
        assert!(validate_type_key("my-type").is_err());
    }

    #[test]
    fn test_rotation_preserves_existing_secret_when_empty() {
        let schema = sample_git_schema();
        let existing = serde_json::json!({
            "provider": "gitlab",
            "base_url": "https://git.corp.local",
            "username": "oauth2",
            "token": "enc:OLD_CIPHER",
            "account_url": "https://git.corp.local/dev"
        });
        let existing_secrets = vec!["token".to_string()];

        let update_payload = serde_json::json!({
            "provider": "gitlab",
            "base_url": "https://git.corp.local",
            "username": "ci-bot",
            "token": ""
        });
        let (prepared, sec_keys) = validate_and_prepare_credential_data(
            &schema,
            &update_payload,
            None,
            Some(&existing),
            Some(&existing_secrets),
        )
        .unwrap();
        assert_eq!(prepared["token"], "enc:OLD_CIPHER");
        assert_eq!(prepared["username"], "ci-bot");
        assert_eq!(prepared["account_url"], "https://git.corp.local/dev");
        assert_eq!(sec_keys, vec!["token".to_string()]);
    }

    #[test]
    fn test_compute_plain_fields_default_closed() {
        let schema = sample_git_schema();
        let fields = schema.parsed_fields().unwrap();
        let data = serde_json::json!({
            "provider": "github",
            "username": "x-access-token",
            "token": "enc:SECRET",
            "undecrypt_extra": "should-never-leak",
            "account_url": "https://github.com/test"
        });
        let (keys, plain) = compute_plain_fields(&data, &["token".into()], &fields);
        assert!(keys.contains(&"provider".to_string()));
        assert!(keys.contains(&"token".to_string()));
        assert!(!keys.contains(&"account_url".to_string()));
        assert_eq!(plain.get("provider").and_then(|v| v.as_str()), Some("github"));
        assert!(!plain.contains_key("token"));
        assert!(!plain.contains_key("undecrypt_extra"));
    }

    #[test]
    fn test_kv_per_key_secret_selection_and_rotation() {
        let schema = sample_kv_schema();
        let (data, sec) = validate_and_prepare_credential_data(
            &schema,
            &serde_json::json!({"DB_HOST": "10.0.0.5", "DB_PASS": "s3cr3t"}),
            Some(&["DB_PASS".to_string()]),
            None,
            None,
        )
        .unwrap();
        assert_eq!(sec, vec!["DB_PASS".to_string()]);
        let fields = schema.parsed_fields().unwrap();
        let (_keys, plain) = compute_plain_fields(&data, &sec, &fields);
        assert_eq!(plain.get("DB_HOST").and_then(|v| v.as_str()), Some("10.0.0.5"));
        assert!(!plain.contains_key("DB_PASS"));
    }
}
