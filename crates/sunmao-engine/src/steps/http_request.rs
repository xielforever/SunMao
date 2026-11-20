//! HTTP Request 步骤
//!
//! 发送可配置方法/头/请求体的 HTTP 请求，校验期望状态码。

use crate::log_capture::LogCapture;
use std::collections::HashMap;

/// 执行 http_request 步骤
///
/// 支持 method（默认 GET）/headers/body；若指定 expect_status，则响应码必须匹配。
pub async fn execute(
    url: &str,
    method: Option<&str>,
    headers: Option<&HashMap<String, String>>,
    body: Option<&str>,
    expect_status: Option<u16>,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    let method_str = method.unwrap_or("GET").to_uppercase();
    log.append(&format!("[http_request] {} {}\n", method_str, url));

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;

    let reqwest_method = reqwest::Method::from_bytes(method_str.as_bytes())
        .map_err(|_| anyhow::anyhow!("invalid HTTP method: {}", method_str))?;

    let mut req = client.request(reqwest_method, url);

    if let Some(hs) = headers {
        for (k, v) in hs {
            req = req.header(k, v);
        }
    }
    if let Some(b) = body {
        req = req.body(b.to_string());
    }

    let resp = req
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("http request failed: {}", e))?;

    let status = resp.status();
    log.append(&format!("[http_request] Response status: {}\n", status));

    match expect_status {
        Some(expected) => {
            if status.as_u16() == expected {
                log.append(&format!("[http_request] Status matched expected {}.\n", expected));
                Ok(())
            } else {
                Err(anyhow::anyhow!(
                    "http request expected status {} but got {}",
                    expected, status
                ))
            }
        }
        None => {
            if status.is_success() {
                Ok(())
            } else {
                Err(anyhow::anyhow!("http request returned non-success status: {}", status))
            }
        }
    }
}
