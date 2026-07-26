//! Wait 步骤
//!
//! 等待固定时长；等待期间响应取消信号。

use crate::log_capture::LogCapture;
use tokio::sync::watch;

/// 执行 wait 步骤
///
/// 使用秒级轮询 sleep，以便在等待期间及时响应 `cancel_rx`。
pub async fn execute(
    duration_secs: u64,
    cancel_rx: Option<&watch::Receiver<bool>>,
    log: &mut LogCapture,
) -> anyhow::Result<()> {
    log.append(&format!("[wait] Waiting for {} seconds...\n", duration_secs));

    let mut remaining = duration_secs;
    while remaining > 0 {
        if let Some(rx) = cancel_rx {
            if *rx.borrow() {
                log.append("[wait] Cancelled while waiting.\n");
                return Err(anyhow::anyhow!("wait cancelled"));
            }
        }
        let step = remaining.min(1);
        tokio::time::sleep(std::time::Duration::from_secs(step)).await;
        remaining -= step;
    }

    log.append("[wait] Wait completed.\n");
    Ok(())
}
