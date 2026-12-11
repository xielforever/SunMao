//! 凭证加密模块
//!
//! 使用 AES-256-GCM 对敏感凭证数据进行加密/解密。
//! 支持从运行期配置（如 Nacos `auth.encryption_key`）或环境变量 `SUNMAO_ENCRYPTION_KEY`
//! 加载 64 字符 hex（32 字节）密钥。

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use std::sync::{OnceLock, RwLock};

static RUNTIME_ENCRYPTION_KEY: OnceLock<RwLock<Option<[u8; 32]>>> = OnceLock::new();

fn runtime_key_slot() -> &'static RwLock<Option<[u8; 32]>> {
    RUNTIME_ENCRYPTION_KEY.get_or_init(|| RwLock::new(None))
}

/// 加密错误
#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("Invalid encryption key: must be 64 hex chars (32 bytes)")]
    InvalidKey,
    #[error("Encryption failed")]
    EncryptionFailed,
    #[error("Decryption failed: invalid ciphertext or wrong key")]
    DecryptionFailed,
    #[error("Invalid base64 encoding")]
    InvalidBase64,
}

/// 解析 64 字符 hex 加密密钥（自动忽略首尾空白）
pub fn parse_encryption_key(key_hex: &str) -> Option<[u8; 32]> {
    hex_to_bytes_32(key_hex.trim())
}

/// 更新进程内运行时加密密钥（由配置加载与 Nacos 热更新调用）
pub fn set_runtime_encryption_key(key: Option<[u8; 32]>) {
    if let Ok(mut guard) = runtime_key_slot().write() {
        *guard = key;
    }
}

/// 加载当前生效的加密密钥
///
/// 优先使用运行期配置写入的密钥（如 Nacos 配置 / 热更新后密钥），
/// 未设置时回退读取环境变量 `SUNMAO_ENCRYPTION_KEY`。
pub fn load_encryption_key() -> Option<[u8; 32]> {
    if let Ok(guard) = runtime_key_slot().read() {
        if let Some(key) = *guard {
            return Some(key);
        }
    }
    let key_hex = std::env::var("SUNMAO_ENCRYPTION_KEY").ok()?;
    parse_encryption_key(&key_hex)
}

/// 将 64 字符 hex 字符串转换为 32 字节数组
fn hex_to_bytes_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut bytes = [0u8; 32];
    for i in 0..32 {
        bytes[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

/// 加密明文字符串
///
/// 返回格式：base64(nonce_12_bytes || ciphertext)
pub fn encrypt(plaintext: &str, key: &[u8; 32]) -> Result<String, CryptoError> {
    let cipher = Aes256Gcm::new(key.into());

    // 生成密码学随机 12 字节 nonce（OsRng）
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ciphertext = cipher
        .encrypt(&nonce, plaintext.as_bytes())
        .map_err(|_| CryptoError::EncryptionFailed)?;

    // nonce || ciphertext
    let mut combined = Vec::with_capacity(12 + ciphertext.len());
    combined.extend_from_slice(&nonce);
    combined.extend_from_slice(&ciphertext);

    Ok(BASE64.encode(&combined))
}

/// 解密密文字符串
///
/// 输入格式：base64(nonce_12_bytes || ciphertext)
pub fn decrypt(encoded: &str, key: &[u8; 32]) -> Result<String, CryptoError> {
    let combined = BASE64
        .decode(encoded)
        .map_err(|_| CryptoError::InvalidBase64)?;

    if combined.len() < 13 {
        return Err(CryptoError::DecryptionFailed);
    }

    let (nonce_bytes, ciphertext) = combined.split_at(12);
    let cipher = Aes256Gcm::new(key.into());
    let nonce = Nonce::from_slice(nonce_bytes);

    let plaintext = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| CryptoError::DecryptionFailed)?;

    String::from_utf8(plaintext).map_err(|_| CryptoError::DecryptionFailed)
}

/// 按显式敏感键名清单加密 JSON 中的敏感字段（不再依赖键名子串猜测）
///
/// 对于 `secret_keys` 中列出的每个键，若其值为非空字符串且未带有 `"enc:"` 前缀，则进行 AES-256-GCM 加密。
pub fn encrypt_fields_by_keys(
    data: &mut serde_json::Value,
    secret_keys: &[String],
    key: &[u8; 32],
) -> Result<(), CryptoError> {
    if let Some(obj) = data.as_object_mut() {
        for secret_key in secret_keys {
            if let Some(v) = obj.get_mut(secret_key) {
                if let Some(plain) = v.as_str() {
                    if !plain.is_empty() && !plain.starts_with("enc:") {
                        let encrypted = encrypt(plain, key)?;
                        *v = serde_json::Value::String(format!("enc:{}", encrypted));
                    }
                }
            }
        }
    }
    Ok(())
}

/// 加密 JSON 中的敏感字段（按常见敏感词匹配，兼容无显式清单的调用方）
///
/// 遍历 JSON 对象，对包含敏感关键词的字符串值进行加密。
pub fn encrypt_sensitive_fields(
    data: &mut serde_json::Value,
    key: &[u8; 32],
) -> Result<(), CryptoError> {
    if let Some(obj) = data.as_object_mut() {
        for (k, v) in obj.iter_mut() {
            let key_lower = k.to_lowercase();
            if key_lower.contains("password")
                || key_lower.contains("token")
                || key_lower.contains("secret")
                || key_lower.contains("private_key")
                || key_lower.contains("client_key")
                || key_lower.contains("tls_key")
                || key_lower.contains("key_pem")
                || key_lower.contains("passphrase")
                || key_lower.contains("kubeconfig")
            {
                if let Some(plain) = v.as_str() {
                    // 跳过已加密的值（以 "enc:" 前缀标识）
                    if !plain.starts_with("enc:") {
                        let encrypted = encrypt(plain, key)?;
                        *v = serde_json::Value::String(format!("enc:{}", encrypted));
                    }
                }
            }
        }
    }
    Ok(())
}

/// 解密 JSON 中的敏感字段
///
/// 遍历 JSON 对象，对带有 "enc:" 前缀的值进行解密。
pub fn decrypt_sensitive_fields(
    data: &mut serde_json::Value,
    key: &[u8; 32],
) -> Result<(), CryptoError> {
    if let Some(obj) = data.as_object_mut() {
        for (_k, v) in obj.iter_mut() {
            if let Some(val) = v.as_str() {
                if let Some(cipher_text) = val.strip_prefix("enc:") {
                    let decrypted = decrypt(cipher_text, key)?;
                    *v = serde_json::Value::String(decrypted);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key() -> [u8; 32] {
        [42u8; 32]
    }

    #[test]
    fn test_encrypt_decrypt_docker_tls_client_key() {
        let key = test_key();
        let mut data = serde_json::json!({
            "ca_cert": "CA-CERT",
            "client_cert": "CLIENT-CERT",
            "client_key": "SUPER-SECRET-KEY",
        });
        encrypt_sensitive_fields(&mut data, &key).unwrap();
        assert_eq!(data["ca_cert"], "CA-CERT");
        assert!(data["client_key"].as_str().unwrap().starts_with("enc:"));
        decrypt_sensitive_fields(&mut data, &key).unwrap();
        assert_eq!(data["client_key"], "SUPER-SECRET-KEY");
    }

    #[test]
    fn test_encrypt_decrypt_roundtrip() {
        let key = test_key();
        let plaintext = "my-secret-password-123";
        let encrypted = encrypt(plaintext, &key).unwrap();
        assert_ne!(encrypted, plaintext);
        let decrypted = decrypt(&encrypted, &key).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn test_decrypt_wrong_key_fails() {
        let key = test_key();
        let wrong_key = [99u8; 32];
        let encrypted = encrypt("secret", &key).unwrap();
        assert!(decrypt(&encrypted, &wrong_key).is_err());
    }

    #[test]
    fn test_encrypt_sensitive_fields() {
        let key = test_key();
        let mut data = serde_json::json!({
            "username": "admin",
            "password": "secret123",
            "registry": "swr.cn-east-2.myhuaweicloud.com"
        });
        encrypt_sensitive_fields(&mut data, &key).unwrap();

        // username 和 registry 不应被加密
        assert_eq!(data["username"], "admin");
        assert_eq!(data["registry"], "swr.cn-east-2.myhuaweicloud.com");
        // password 应被加密
        assert!(data["password"].as_str().unwrap().starts_with("enc:"));

        // 解密后应恢复
        decrypt_sensitive_fields(&mut data, &key).unwrap();
        assert_eq!(data["password"], "secret123");
    }

    #[test]
    fn test_hex_to_bytes() {
        let hex = "000102030405060708090a0b0c0d0e0f10112233445566778899aabbccddeeff";
        let bytes = hex_to_bytes_32(hex).unwrap();
        assert_eq!(bytes[0], 0);
        assert_eq!(bytes[31], 0xff);
        assert!(hex_to_bytes_32("short").is_none());
    }

    #[test]
    fn test_encrypt_fields_by_keys_custom_names() {
        let key = test_key();
        let pre_encrypted = format!("enc:{}", encrypt("keep-me", &key).unwrap());
        let mut data = serde_json::json!({
            "endpoint": "https://oss-cn-hangzhou.aliyuncs.com",
            "ak": "LTAI5tTestKey",
            "sk": "super-secret-value-not-matching-keyword",
            "dsn": "postgres://user:pass@db:5432/app",
            "already": pre_encrypted
        });
        let secret_keys = vec!["sk".to_string(), "dsn".to_string(), "already".to_string()];
        encrypt_fields_by_keys(&mut data, &secret_keys, &key).unwrap();

        assert_eq!(data["endpoint"], "https://oss-cn-hangzhou.aliyuncs.com");
        assert_eq!(data["ak"], "LTAI5tTestKey");
        assert_eq!(data["already"], pre_encrypted);
        assert!(data["sk"].as_str().unwrap().starts_with("enc:"));
        assert!(data["dsn"].as_str().unwrap().starts_with("enc:"));

        decrypt_sensitive_fields(&mut data, &key).unwrap();
        assert_eq!(data["sk"], "super-secret-value-not-matching-keyword");
        assert_eq!(data["dsn"], "postgres://user:pass@db:5432/app");
        assert_eq!(data["already"], "keep-me");
    }

    #[test]
    fn test_runtime_encryption_key_hot_reload() {
        let key1 =
            parse_encryption_key("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff")
                .unwrap();
        let key2 =
            parse_encryption_key("ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100")
                .unwrap();
        set_runtime_encryption_key(Some(key1));
        assert_eq!(load_encryption_key(), Some(key1));
        set_runtime_encryption_key(Some(key2));
        assert_eq!(load_encryption_key(), Some(key2));
        set_runtime_encryption_key(None);
    }
}
