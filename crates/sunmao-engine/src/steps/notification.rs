//! Notification 步骤
//!
//! 向指定 URL 发送 POST webhook 通知。

use crate::log_capture::LogCapture;

/// 执行 notification 步骤
///
/// 向 `url` POST 一个 JSON body（`payload`，默认空对象）。
/// 2xx 视为成功，否则返回错误。
pub async fn execute(url: &str, payload: Option<&str>, log: &mut LogCapture) -> anyhow::Result<()> {
    log.append(&format!("[notification] POST {}\n", url));

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;

    let body = payload.unwrap_or("{}").to_string();
    let resp = client
        .post(url)
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("notification request failed: {}", e))?;

    let status = resp.status();
    log.append(&format!("[notification] Response status: {}\n", status));

    if status.is_success() {
        log.append("[notification] Notification sent successfully.\n");
        Ok(())
    } else {
        Err(anyhow::anyhow!("notification returned non-success status: {}", status))
    }
}
