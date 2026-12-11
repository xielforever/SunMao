//! 日志流采集
//!
//! 提供带缓冲的日志写入，避免过于频繁的事件发布。
//! 策略：4KB 缓冲 + 200ms 定时刷出。

use crate::event::{EventBus, PipelineEvent};
use std::collections::HashSet;
use std::sync::{Arc, RwLock};
use uuid::Uuid;

/// 完整日志内存上限（8MB），超限后丢头留尾，防大日志构建打爆内存
const MAX_FULL_LOG_BYTES: usize = 8 * 1024 * 1024;

/// 截断时插入的标记
const TRUNCATION_MARKER: &str = "\n[... log truncated ...]\n";

/// 敏感字段键名关键词（仅对这些键注册脱敏，避免误伤常规元数据）
const SENSITIVE_FIELD_KEYS: &[&str] = &[
    "password",
    "token",
    "secret",
    "private_key",
    "passphrase",
    "client_key",
    "client_private_key",
    "content",
    "kubeconfig",
    "access_key",
    "secret_key",
    "api_key",
    "webhook_secret",
];

/// 非敏感元数据键名（即使父级/上下文含敏感词也跳过）
const NON_SECRET_KEYS: &[&str] = &[
    "username",
    "registry",
    "account_url",
    "repo_url",
    "region",
    "organization",
    "ca_cert",
    "client_cert",
];

/// 构建级全局敏感信息掩码器（线程安全，支持在并行步骤间共享）
#[derive(Clone, Default, Debug)]
pub struct SecretMasker {
    secrets: Arc<RwLock<Vec<String>>>,
}

impl SecretMasker {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册单个敏感值（自动跳过长度 < 4 的短串防误伤，并注册多行密文的非空行）
    pub fn register(&self, secret: &str) {
        let mut additions: Vec<String> = Vec::new();
        if secret.len() >= 4 {
            additions.push(secret.to_string());
        }
        if secret.contains('\n') || secret.contains('\r') {
            for line in secret.lines() {
                let trimmed = line.trim();
                if trimmed.len() >= 6 {
                    additions.push(trimmed.to_string());
                }
            }
        }
        if additions.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.secrets.write() {
            let mut seen: HashSet<String> = guard.iter().cloned().collect();
            let mut changed = false;
            for item in additions {
                if seen.insert(item.clone()) {
                    guard.push(item);
                    changed = true;
                }
            }
            if changed {
                // 按字节长度降序排序，确保长串先于子串被替换
                guard.sort_by(|a, b| b.len().cmp(&a.len()));
            }
        }
    }

    /// 按显式 `secret_keys` 列表将凭证 JSON 中的敏感字段注册进日志脱敏掩码器。
    ///
    /// - 若 `secret_keys` 非空：精确注册清单内每个键的字符串值（不再漏过 `sk` / `dsn` / `cert_pem` / `value` 等自定义字段名）；
    /// - 若 `secret_keys` 为空：回退到 `register_json_secrets` 关键词匹配。
    pub fn register_json_secrets_with_keys(
        &self,
        value: &serde_json::Value,
        secret_keys: &[String],
    ) {
        if secret_keys.is_empty() {
            self.register_json_secrets(value);
            return;
        }
        if let Some(obj) = value.as_object() {
            for k in secret_keys {
                if let Some(v) = obj.get(k) {
                    if let Some(s) = v.as_str() {
                        self.register(s);
                    } else {
                        self.register_json_secrets(v);
                    }
                }
            }
        }
    }

    /// 递归遍历凭证 JSON，将敏感字段值注册进掩码器
    pub fn register_json_secrets(&self, value: &serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    let lower = k.to_ascii_lowercase();
                    if NON_SECRET_KEYS.contains(&lower.as_str()) {
                        continue;
                    }
                    let is_sensitive = SENSITIVE_FIELD_KEYS
                        .iter()
                        .any(|needle| lower == *needle || lower.contains(needle));
                    if is_sensitive {
                        if let Some(s) = v.as_str() {
                            self.register(s);
                        } else {
                            self.register_json_secrets(v);
                        }
                    } else if v.is_object() || v.is_array() {
                        self.register_json_secrets(v);
                    }
                }
            }
            serde_json::Value::Array(arr) => {
                for item in arr {
                    self.register_json_secrets(item);
                }
            }
            _ => {}
        }
    }

    /// 对日志文本执行脱敏替换
    pub fn mask(&self, input: &str) -> String {
        let Ok(guard) = self.secrets.read() else {
            return input.to_string();
        };
        if guard.is_empty() {
            return input.to_string();
        }
        let mut out = input.to_string();
        for secret in guard.iter() {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), "***");
            }
        }
        out
    }
}

/// 日志采集器
///
/// 缓冲日志内容，定时或满容量时刷出到事件总线。
/// 同时保留完整日志用于持久化，并在写入前通过 `SecretMasker` 全局脱敏。
pub struct LogCapture {
    build_id: Uuid,
    step_name: String,
    buffer: String,
    full_log: String,
    event_bus: EventBus,
    max_buffer_size: usize,
    masker: SecretMasker,
}

impl LogCapture {
    /// 创建日志采集器
    pub fn new(build_id: Uuid, step_name: String, event_bus: EventBus) -> Self {
        Self::with_masker(build_id, step_name, event_bus, SecretMasker::default())
    }

    /// 创建绑定全局敏感信息掩码器的日志采集器
    pub fn with_masker(
        build_id: Uuid,
        step_name: String,
        event_bus: EventBus,
        masker: SecretMasker,
    ) -> Self {
        Self {
            build_id,
            step_name,
            buffer: String::with_capacity(4096),
            full_log: String::new(),
            event_bus,
            max_buffer_size: 4096,
            masker,
        }
    }

    /// 追加日志内容（先经过全局脱敏再写入缓冲区与完整日志）
    pub fn append(&mut self, content: &str) {
        let sanitized = self.masker.mask(content);
        self.buffer.push_str(&sanitized);
        self.full_log.push_str(&sanitized);
        self.enforce_full_log_limit();

        // 缓冲区满时立即刷出
        if self.buffer.len() >= self.max_buffer_size {
            self.flush();
        }
    }

    /// 限制 full_log 内存占用：超过上限时丢弃头部、保留尾部，并在开头插入截断标记
    fn enforce_full_log_limit(&mut self) {
        if self.full_log.len() <= MAX_FULL_LOG_BYTES {
            return;
        }

        // 保留尾部 3/4 上限容量，避免每次 append 都触发搜前移
        let keep = MAX_FULL_LOG_BYTES / 4 * 3;
        let mut cut = self.full_log.len() - keep;
        // 对齐到字符边界，避免截断多字节 UTF-8 字符
        while cut < self.full_log.len() && !self.full_log.is_char_boundary(cut) {
            cut += 1;
        }
        let tail = self.full_log.split_off(cut);
        self.full_log = format!("{}{}", TRUNCATION_MARKER, tail);
    }

    /// 刷出缓冲区内容到事件总线
    pub fn flush(&mut self) {
        if self.buffer.is_empty() {
            return;
        }

        let content = std::mem::take(&mut self.buffer);
        self.event_bus.publish(PipelineEvent::LogOutput {
            build_id: self.build_id,
            step_name: self.step_name.clone(),
            content,
        });
    }

    /// 获取当前缓冲区内容（不刷出）
    pub fn buffered(&self) -> &str {
        &self.buffer
    }

    /// 获取完整日志（用于持久化到数据库）
    pub fn full_log(&self) -> &str {
        &self.full_log
    }
}

impl Drop for LogCapture {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_secret_masker_skips_short_and_masks_longest_first() {
        let masker = SecretMasker::new();
        masker.register("ok"); // < 4 字符应忽略
        masker.register("abc"); // < 4 字符应忽略
        masker.register("super-secret");
        masker.register("super-secret-token-xyz");

        let masked = masker.mask("status=ok token=super-secret-token-xyz alt=super-secret");
        assert_eq!(masked, "status=ok token=*** alt=***");
    }

    #[test]
    fn test_secret_masker_json_and_multiline() {
        let masker = SecretMasker::new();
        let cred = serde_json::json!({
            "username": "deployer",
            "registry": "ghcr.io",
            "password": "my-db-password-123",
            "content": "apiVersion: v1\nkind: Config\ntoken: kube-secret-9988\n"
        });
        masker.register_json_secrets(&cred);

        let bus = EventBus::new(16);
        let mut log = LogCapture::with_masker(Uuid::new_v4(), "shell".into(), bus, masker);
        log.append("user=deployer reg=ghcr.io pass=my-db-password-123\nkube=token: kube-secret-9988\n");
        assert!(log.full_log().contains("user=deployer reg=ghcr.io pass=***"));
        assert!(!log.full_log().contains("my-db-password-123"));
        assert!(!log.full_log().contains("kube-secret-9988"));
    }

    #[test]
    fn test_secret_masker_explicit_custom_keys() {
        let masker = SecretMasker::new();
        let cred = serde_json::json!({
            "endpoint": "https://oss-cn-hangzhou.aliyuncs.com",
            "sk": "aliyun-sk-xyz-998877",
            "dsn": "postgres://app:mysecret@10.0.0.2:5432/prod",
            "cert_pem": "-----BEGIN CERT-----\nLINE_SECRET_PEM_ABC\n-----END CERT-----"
        });
        let secret_keys = vec!["sk".into(), "dsn".into(), "cert_pem".into()];
        masker.register_json_secrets_with_keys(&cred, &secret_keys);

        let line = "ep=https://oss-cn-hangzhou.aliyuncs.com sk=aliyun-sk-xyz-998877 dsn=postgres://app:mysecret@10.0.0.2:5432/prod pem=LINE_SECRET_PEM_ABC";
        let masked = masker.mask(line);
        assert!(masked.contains("ep=https://oss-cn-hangzhou.aliyuncs.com"));
        assert!(!masked.contains("aliyun-sk-xyz-998877"));
        assert!(!masked.contains("mysecret"));
        assert!(!masked.contains("LINE_SECRET_PEM_ABC"));
    }
}
