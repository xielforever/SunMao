//! 纯 Rust AWS Signature V4 (S3 / MinIO) 客户端与预签名 URL 生成器
//!
//! 零额外外部 crate 依赖，直接使用工作区已有的 `hmac` / `sha2` / `chrono` / `reqwest`，
//! 支持自定义 CA 证书、`tls_verify = false` 以及 Path-Style / Virtual-Hosted 寻址。

use anyhow::Context;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::Duration;

type HmacSha256 = Hmac<Sha256>;

fn to_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    to_hex_lower(&hasher.finalize())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC can take key of any size");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        let keep = matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'~' | b'.')
            || (!encode_slash && b == b'/');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// S3 / MinIO 连接配置
#[derive(Debug, Clone)]
pub struct S3ClientConfig {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub force_path_style: bool,
    pub tls_verify: bool,
    pub ca_cert: Option<String>,
}

/// 基于 AWS SigV4 的轻量级对象存储客户端
#[derive(Debug, Clone)]
pub struct S3Client {
    cfg: S3ClientConfig,
    http: reqwest::Client,
}

impl S3Client {
    pub fn new(cfg: S3ClientConfig) -> anyhow::Result<Self> {
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .danger_accept_invalid_certs(!cfg.tls_verify);

        if let Some(ca_pem) = cfg.ca_cert.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let cert = reqwest::Certificate::from_pem(ca_pem.as_bytes())
                .context("Invalid S3 CA certificate PEM")?;
            builder = builder.add_root_certificate(cert);
        }

        let http = builder.build().context("Failed to build S3 HTTP client")?;
        Ok(Self { cfg, http })
    }

    fn parse_endpoint(&self) -> anyhow::Result<(&str, &str, String)> {
        let raw = self.cfg.endpoint.trim().trim_end_matches('/');
        let (scheme, rest) = if let Some(r) = raw.strip_prefix("https://") {
            ("https", r)
        } else if let Some(r) = raw.strip_prefix("http://") {
            ("http", r)
        } else {
            ("https", raw)
        };
        let (host_port, base_path) = match rest.split_once('/') {
            Some((h, p)) => (h, format!("/{}", p.trim_matches('/'))),
            None => (rest, String::new()),
        };
        if host_port.trim().is_empty() {
            anyhow::bail!("S3 endpoint host cannot be empty");
        }
        Ok((scheme, host_port, base_path))
    }

    fn build_target(&self, object_key: Option<&str>) -> anyhow::Result<(String, String, String)> {
        let (scheme, host_port, base_path) = self.parse_endpoint()?;
        let bucket = self.cfg.bucket.trim().trim_matches('/');
        if bucket.is_empty() {
            anyhow::bail!("S3 bucket cannot be empty");
        }
        let clean_key = object_key.map(|k| k.trim_start_matches('/')).unwrap_or("");

        let (host_header, raw_path) = if self.cfg.force_path_style {
            let mut p = String::new();
            if !base_path.is_empty() {
                p.push_str(&base_path);
            }
            p.push('/');
            p.push_str(bucket);
            if !clean_key.is_empty() {
                p.push('/');
                p.push_str(clean_key);
            }
            (host_port.to_string(), p)
        } else {
            let vhost = format!("{bucket}.{host_port}");
            let mut p = if base_path.is_empty() {
                String::new()
            } else {
                base_path
            };
            p.push('/');
            if !clean_key.is_empty() {
                p.push_str(clean_key);
            }
            (vhost, p)
        };

        let encoded_path = uri_encode(&raw_path, false);
        let url = format!("{scheme}://{host_header}{encoded_path}");
        Ok((url, host_header, encoded_path))
    }

    fn signing_key(&self, date_stamp: &str) -> Vec<u8> {
        let region = if self.cfg.region.trim().is_empty() {
            "us-east-1"
        } else {
            self.cfg.region.trim()
        };
        let k_secret = format!("AWS4{}", self.cfg.secret_key);
        let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
        let k_region = hmac_sha256(&k_date, region.as_bytes());
        let k_service = hmac_sha256(&k_region, b"s3");
        hmac_sha256(&k_service, b"aws4_request")
    }

    fn sign_headers(
        &self,
        method: &str,
        host_header: &str,
        canonical_uri: &str,
        query: &BTreeMap<String, String>,
        payload: &[u8],
        now: DateTime<Utc>,
    ) -> anyhow::Result<HeaderMap> {
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let region = if self.cfg.region.trim().is_empty() {
            "us-east-1"
        } else {
            self.cfg.region.trim()
        };
        let payload_hash = sha256_hex(payload);

        let canonical_query = query
            .iter()
            .map(|(k, v)| format!("{}={}", uri_encode(k, true), uri_encode(v, true)))
            .collect::<Vec<_>>()
            .join("&");

        let canonical_headers = format!(
            "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n",
            host_header.to_ascii_lowercase(),
            payload_hash,
            amz_date
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );
        let credential_scope = format!("{date_stamp}/{region}/s3/aws4_request");
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );

        let sig_key = self.signing_key(&date_stamp);
        let signature = to_hex_lower(&hmac_sha256(&sig_key, string_to_sign.as_bytes()));
        let auth_header = format!(
            "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
            self.cfg.access_key.trim(),
            credential_scope,
            signed_headers,
            signature
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("x-amz-date"),
            HeaderValue::from_str(&amz_date)?,
        );
        headers.insert(
            HeaderName::from_static("x-amz-content-sha256"),
            HeaderValue::from_str(&payload_hash)?,
        );
        headers.insert(
            reqwest::header::AUTHORIZATION,
            HeaderValue::from_str(&auth_header)?,
        );
        Ok(headers)
    }

    pub async fn head_bucket(&self) -> anyhow::Result<()> {
        let (url, host_header, canonical_uri) = self.build_target(None)?;
        let now = Utc::now();
        let headers = self.sign_headers("HEAD", &host_header, &canonical_uri, &BTreeMap::new(), &[], now)?;
        let resp = self.http.head(&url).headers(headers).send().await?;
        if !resp.status().is_success() {
            anyhow::bail!("S3 HeadBucket failed with HTTP {}", resp.status());
        }
        Ok(())
    }

    pub async fn put_object(&self, object_key: &str, body: Vec<u8>) -> anyhow::Result<()> {
        let (url, host_header, canonical_uri) = self.build_target(Some(object_key))?;
        let now = Utc::now();
        let headers = self.sign_headers("PUT", &host_header, &canonical_uri, &BTreeMap::new(), &body, now)?;
        let resp = self.http.put(&url).headers(headers).body(body).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            anyhow::bail!("S3 PutObject failed with HTTP {}: {}", status, text);
        }
        Ok(())
    }

    pub async fn get_object(&self, object_key: &str) -> anyhow::Result<Vec<u8>> {
        let (url, host_header, canonical_uri) = self.build_target(Some(object_key))?;
        let now = Utc::now();
        let headers = self.sign_headers("GET", &host_header, &canonical_uri, &BTreeMap::new(), &[], now)?;
        let resp = self.http.get(&url).headers(headers).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            anyhow::bail!("S3 GetObject failed with HTTP {}: {}", status, text);
        }
        Ok(resp.bytes().await?.to_vec())
    }

    pub async fn delete_object(&self, object_key: &str) -> anyhow::Result<()> {
        let (url, host_header, canonical_uri) = self.build_target(Some(object_key))?;
        let now = Utc::now();
        let headers = self.sign_headers("DELETE", &host_header, &canonical_uri, &BTreeMap::new(), &[], now)?;
        let resp = self.http.delete(&url).headers(headers).send().await?;
        if !resp.status().is_success() && resp.status().as_u16() != 404 {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            anyhow::bail!("S3 DeleteObject failed with HTTP {}: {}", status, text);
        }
        Ok(())
    }

    /// 生成短时效 AWS SigV4 预签名 GET URL（供 Pod initContainer 拉取工作区档案）
    pub fn presigned_get_url(&self, object_key: &str, expires_secs: u64) -> anyhow::Result<String> {
        let (base_url, host_header, canonical_uri) = self.build_target(Some(object_key))?;
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let region = if self.cfg.region.trim().is_empty() {
            "us-east-1"
        } else {
            self.cfg.region.trim()
        };
        let credential_scope = format!("{date_stamp}/{region}/s3/aws4_request");
        let credential = format!("{}/{}", self.cfg.access_key.trim(), credential_scope);

        let mut query = BTreeMap::new();
        query.insert("X-Amz-Algorithm".to_string(), "AWS4-HMAC-SHA256".to_string());
        query.insert("X-Amz-Credential".to_string(), credential);
        query.insert("X-Amz-Date".to_string(), amz_date.clone());
        query.insert("X-Amz-Expires".to_string(), expires_secs.clamp(60, 86400).to_string());
        query.insert("X-Amz-SignedHeaders".to_string(), "host".to_string());

        let canonical_query = query
            .iter()
            .map(|(k, v)| format!("{}={}", uri_encode(k, true), uri_encode(v, true)))
            .collect::<Vec<_>>()
            .join("&");

        let canonical_headers = format!("host:{}\n", host_header.to_ascii_lowercase());
        let canonical_request = format!(
            "GET\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\nhost\nUNSIGNED-PAYLOAD"
        );
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );

        let sig_key = self.signing_key(&date_stamp);
        let signature = to_hex_lower(&hmac_sha256(&sig_key, string_to_sign.as_bytes()));
        Ok(format!("{base_url}?{canonical_query}&X-Amz-Signature={signature}"))
    }

    /// 校验桶访问与 Put/Get/Delete 完整读写删权限
    pub async fn probe_read_write_delete(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        let mut details = Vec::new();
        self.head_bucket().await?;
        details.push(format!("HeadBucket '{}' 成功", self.cfg.bucket));

        let clean_prefix = prefix.trim().trim_matches('/');
        let probe_key = if clean_prefix.is_empty() {
            format!(".sunmao-probe-{}.txt", uuid::Uuid::new_v4())
        } else {
            format!("{clean_prefix}/.sunmao-probe-{}.txt", uuid::Uuid::new_v4())
        };
        let payload = b"sunmao-workspace-probe".to_vec();
        self.put_object(&probe_key, payload.clone()).await?;
        details.push(format!("PutObject '{}' 成功", probe_key));

        let fetched = self.get_object(&probe_key).await?;
        if fetched != payload {
            anyhow::bail!("S3 GetObject content mismatch for probe key");
        }
        details.push("GetObject 内容校验成功".to_string());

        self.delete_object(&probe_key).await?;
        details.push("DeleteObject 清理成功".to_string());
        Ok(details)
    }
}
