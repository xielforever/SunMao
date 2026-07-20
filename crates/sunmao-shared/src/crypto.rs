//! 凭证加密模块
//!
//! 使用 AES-256-GCM 对敏感凭证数据进行加密/解密。
//! 加密密钥从环境变量 `SUNMAO_ENCRYPTION_KEY` 读取（64 字符 hex = 32 字节）。

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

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

/// 从环境变量加载加密密钥
///
/// 返回 32 字节密钥，如果环境变量未设置则返回 None（表示不启用加密）。
pub fn load_encryption_key() -> Option<[u8; 32]> {
    let key_hex = std::env::var("SUNMAO_ENCRYPTION_KEY").ok()?;
    hex_to_bytes_32(&key_hex)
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

    // 生成随机 12 字节 nonce
    let nonce_bytes: [u8; 12] = {
        let mut buf = [0u8; 12];
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let seed_u64 = seed.as_nanos() as u64;
        for (i, b) in buf.iter_mut().enumerate() {
            let val = seed_u64
                .wrapping_mul(6364136223846793005)
                .wrapping_add((i as u64).wrapping_mul(1442695040888963407));
            *b = (val >> 16) as u8;
        }
        buf
    };

    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|_| CryptoError::EncryptionFailed)?;

    // nonce || ciphertext
    let mut combined = Vec::with_capacity(12 + ciphertext.len());
    combined.extend_from_slice(&nonce_bytes);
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

/// 加密 JSON 中的敏感字段（password, token, secret）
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
        let hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let bytes = hex_to_bytes_32(hex).unwrap();
        assert_eq!(bytes[0], 0);
        assert_eq!(bytes[31], 31);
        assert!(hex_to_bytes_32("short").is_none());
    }
}
