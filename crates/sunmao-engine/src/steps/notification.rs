//! Notification 步骤与多平台 IM 卡片适配器
//!
//! 支持自动识别或显式指定飞书（Feishu/Lark）、钉钉（DingTalk）、企业微信（WeCom）、
//! Slack 与通用 JSON Webhook，并内置飞书/钉钉 HMAC-SHA256 加签逻辑。

use base64::Engine;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use sunmao_shared::pipeline::NotificationChannel;

use crate::log_capture::LogCapture;

type HmacSha256 = Hmac<Sha256>;

/// 通知发送参数
pub struct NotificationParams<'a> {
    pub url: &'a str,
    pub channel: NotificationChannel,
    pub title: Option<&'a str>,
    pub message: Option<&'a str>,
    pub secret: Option<&'a str>,
    pub raw_payload: Option<&'a str>,
}

/// 根据显式配置或 Webhook URL 自动识别目标 IM 渠道
pub fn detect_channel(channel: NotificationChannel, url: &str) -> NotificationChannel {
    if channel != NotificationChannel::Auto {
        return channel;
    }
    let lower = url.trim().to_ascii_lowercase();
    if lower.contains("open.feishu.cn") || lower.contains("open.larksuite.com") {
        NotificationChannel::Feishu
    } else if lower.contains("oapi.dingtalk.com") {
        NotificationChannel::Dingtalk
    } else if lower.contains("qyapi.weixin.qq.com") {
        NotificationChannel::Wecom
    } else if lower.contains("hooks.slack.com") {
        NotificationChannel::Slack
    } else {
        NotificationChannel::Generic
    }
}

/// 飞书机器人签名：key = "{timestamp_secs}\n{secret}", message = ""
pub fn sign_feishu(timestamp_secs: i64, secret: &str) -> String {
    let key = format!("{timestamp_secs}\n{secret}");
    let mut mac =
        HmacSha256::new_from_slice(key.as_bytes()).expect("HMAC-SHA256 accepts any key size");
    mac.update(b"");
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

/// 钉钉机器人签名：key = secret, message = "{timestamp_ms}\n{secret}"，URL 编码后追加到 query
pub fn sign_dingtalk_url(url: &str, timestamp_ms: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp_ms}\n{secret}");
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC-SHA256 accepts any key size");
    mac.update(string_to_sign.as_bytes());
    let b64 = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    let encoded_sign = percent_encode_query(&b64);
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}timestamp={timestamp_ms}&sign={encoded_sign}")
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            other => {
                out.push_str(&format!("%{:02X}", other));
            }
        }
    }
    out
}

/// 构造特定渠道的目标 URL 与 JSON 请求体
pub fn build_notification_request(
    channel: NotificationChannel,
    url: &str,
    title: Option<&str>,
    message: Option<&str>,
    secret: Option<&str>,
    raw_payload: Option<&str>,
    now: DateTime<Utc>,
) -> (String, String) {
    let resolved = detect_channel(channel, url);
    let clean_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("SunMao CI/CD Notification");
    let clean_message = message
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(clean_title);
    let clean_secret = secret.map(str::trim).filter(|s| !s.is_empty());

    match resolved {
        NotificationChannel::Feishu => {
            let mut body = serde_json::json!({
                "msg_type": "interactive",
                "card": {
                    "header": {
                        "template": "blue",
                        "title": {
                            "tag": "plain_text",
                            "content": clean_title,
                        }
                    },
                    "elements": [
                        {
                            "tag": "markdown",
                            "content": clean_message,
                        }
                    ]
                }
            });
            if let Some(sec) = clean_secret {
                let ts = now.timestamp();
                let sign = sign_feishu(ts, sec);
                if let Some(obj) = body.as_object_mut() {
                    obj.insert("timestamp".to_string(), serde_json::json!(ts.to_string()));
                    obj.insert("sign".to_string(), serde_json::json!(sign));
                }
            }
            (url.to_string(), body.to_string())
        }
        NotificationChannel::Dingtalk => {
            let target_url = if let Some(sec) = clean_secret {
                sign_dingtalk_url(url, now.timestamp_millis(), sec)
            } else {
                url.to_string()
            };
            let body = serde_json::json!({
                "msgtype": "markdown",
                "markdown": {
                    "title": clean_title,
                    "text": format!("### {}\n\n{}", clean_title, clean_message),
                }
            });
            (target_url, body.to_string())
        }
        NotificationChannel::Wecom => {
            let body = serde_json::json!({
                "msgtype": "markdown",
                "markdown": {
                    "content": format!("### {}\n{}", clean_title, clean_message),
                }
            });
            (url.to_string(), body.to_string())
        }
        NotificationChannel::Slack => {
            let body = serde_json::json!({
                "text": format!("{}: {}", clean_title, clean_message),
                "blocks": [
                    {
                        "type": "header",
                        "text": {
                            "type": "plain_text",
                            "text": clean_title,
                        }
                    },
                    {
                        "type": "section",
                        "text": {
                            "type": "mrkdwn",
                            "text": clean_message,
                        }
                    }
                ]
            });
            (url.to_string(), body.to_string())
        }
        NotificationChannel::Generic | NotificationChannel::Auto => {
            let body = raw_payload
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    serde_json::json!({
                        "title": clean_title,
                        "message": clean_message,
                    })
                    .to_string()
                });
            (url.to_string(), body)
        }
    }
}

/// 执行 notification 步骤
///
/// 2xx 视为成功，否则返回错误。
pub async fn execute(params: &NotificationParams<'_>, log: &mut LogCapture) -> anyhow::Result<()> {
    let detected = detect_channel(params.channel, params.url);
    let (target_url, body) = build_notification_request(
        params.channel,
        params.url,
        params.title,
        params.message,
        params.secret,
        params.raw_payload,
        Utc::now(),
    );

    log.append(&format!(
        "[notification] channel={:?} POST {}\n",
        detected, params.url
    ));

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;

    let resp = client
        .post(&target_url)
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
        Err(anyhow::anyhow!(
            "notification returned non-success status: {}",
            status
        ))
    }
}

/// 尽最大努力投递构建/审批通知卡片（不因通知失败阻断主流程）
pub async fn send_card_best_effort(
    url: &str,
    channel: NotificationChannel,
    title: &str,
    message: &str,
    raw_generic_payload: Option<&str>,
) {
    let trimmed_url = url.trim();
    if trimmed_url.is_empty() {
        return;
    }
    let (target_url, body) = build_notification_request(
        channel,
        trimmed_url,
        Some(title),
        Some(message),
        None,
        raw_generic_payload,
        Utc::now(),
    );

    let Ok(client) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
    else {
        return;
    };

    match client
        .post(&target_url)
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await
    {
        Ok(resp) => {
            tracing::info!(url = %trimmed_url, status_code = %resp.status(), "Notification card sent");
        }
        Err(e) => {
            tracing::warn!(url = %trimmed_url, error = %e, "Failed to send notification card");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn test_detect_channel_auto_urls() {
        assert_eq!(
            detect_channel(NotificationChannel::Auto, "https://open.feishu.cn/open-apis/bot/v2/hook/abc"),
            NotificationChannel::Feishu
        );
        assert_eq!(
            detect_channel(NotificationChannel::Auto, "https://open.larksuite.com/open-apis/bot/v2/hook/abc"),
            NotificationChannel::Feishu
        );
        assert_eq!(
            detect_channel(NotificationChannel::Auto, "https://oapi.dingtalk.com/robot/send?access_token=t"),
            NotificationChannel::Dingtalk
        );
        assert_eq!(
            detect_channel(NotificationChannel::Auto, "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k"),
            NotificationChannel::Wecom
        );
        assert_eq!(
            detect_channel(NotificationChannel::Auto, "https://hooks.slack.com/services/T0/B0/XX"),
            NotificationChannel::Slack
        );
        assert_eq!(
            detect_channel(NotificationChannel::Auto, "https://hooks.example.com/notify"),
            NotificationChannel::Generic
        );
        assert_eq!(
            detect_channel(NotificationChannel::Slack, "https://hooks.example.com/notify"),
            NotificationChannel::Slack
        );
    }

    #[test]
    fn test_feishu_card_and_hmac_sign() {
        let now = Utc.timestamp_opt(1700000000, 0).unwrap();
        let (target_url, body_str) = build_notification_request(
            NotificationChannel::Auto,
            "https://open.feishu.cn/open-apis/bot/v2/hook/abc",
            Some("Build #12"),
            Some("Status: success"),
            Some("my-secret"),
            None,
            now,
        );
        assert_eq!(target_url, "https://open.feishu.cn/open-apis/bot/v2/hook/abc");
        let v: serde_json::Value = serde_json::from_str(&body_str).unwrap();
        assert_eq!(v["msg_type"], "interactive");
        assert_eq!(v["card"]["header"]["title"]["content"], "Build #12");
        assert_eq!(v["card"]["elements"][0]["content"], "Status: success");
        assert_eq!(v["timestamp"], "1700000000");
        assert_eq!(v["sign"], sign_feishu(1700000000, "my-secret"));
    }

    #[test]
    fn test_dingtalk_markdown_and_url_sign() {
        let now = Utc.timestamp_millis_opt(1700000000123).unwrap();
        let (target_url, body_str) = build_notification_request(
            NotificationChannel::Auto,
            "https://oapi.dingtalk.com/robot/send?access_token=abc",
            Some("Deploy Alert"),
            Some("Approval needed"),
            Some("SEC_KEY"),
            None,
            now,
        );
        assert!(target_url.contains("access_token=abc&timestamp=1700000000123&sign="));
        assert!(!target_url.contains("&&"));
        let v: serde_json::Value = serde_json::from_str(&body_str).unwrap();
        assert_eq!(v["msgtype"], "markdown");
        assert_eq!(v["markdown"]["title"], "Deploy Alert");
        assert!(v["markdown"]["text"].as_str().unwrap().contains("Approval needed"));
    }

    #[test]
    fn test_wecom_and_slack_card_payloads() {
        let now = Utc.timestamp_opt(1700000000, 0).unwrap();
        let (_, wecom_str) = build_notification_request(
            NotificationChannel::Auto,
            "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k1",
            Some("WeCom Title"),
            Some("Line 1"),
            None,
            None,
            now,
        );
        let wecom: serde_json::Value = serde_json::from_str(&wecom_str).unwrap();
        assert_eq!(wecom["msgtype"], "markdown");
        assert_eq!(wecom["markdown"]["content"], "### WeCom Title\nLine 1");

        let (_, slack_str) = build_notification_request(
            NotificationChannel::Auto,
            "https://hooks.slack.com/services/T/B/X",
            Some("Slack Title"),
            Some("Line 2"),
            None,
            None,
            now,
        );
        let slack: serde_json::Value = serde_json::from_str(&slack_str).unwrap();
        assert_eq!(slack["text"], "Slack Title: Line 2");
        assert_eq!(slack["blocks"][0]["text"]["text"], "Slack Title");
        assert_eq!(slack["blocks"][1]["text"]["text"], "Line 2");
    }
}
