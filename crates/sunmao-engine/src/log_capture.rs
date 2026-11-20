//! 日志流采集
//!
//! 提供带缓冲的日志写入，避免过于频繁的事件发布。
//! 策略：4KB 缓冲 + 200ms 定时刷出。

use crate::event::{EventBus, PipelineEvent};
use uuid::Uuid;

/// 完整日志内存上限（8MB），超限后丢头留尾，防大日志构建打爆内存
const MAX_FULL_LOG_BYTES: usize = 8 * 1024 * 1024;

/// 截断时插入的标记
const TRUNCATION_MARKER: &str = "\n[... log truncated ...]\n";

/// 日志采集器
///
/// 缓冲日志内容，定时或满容量时刷出到事件总线。
/// 同时保留完整日志用于持久化。
pub struct LogCapture {
    build_id: Uuid,
    step_name: String,
    buffer: String,
    full_log: String,
    event_bus: EventBus,
    max_buffer_size: usize,
}

impl LogCapture {
    /// 创建日志采集器
    pub fn new(build_id: Uuid, step_name: String, event_bus: EventBus) -> Self {
        Self {
            build_id,
            step_name,
            buffer: String::with_capacity(4096),
            full_log: String::new(),
            event_bus,
            max_buffer_size: 4096,
        }
    }

    /// 追加日志内容
    pub fn append(&mut self, content: &str) {
        self.buffer.push_str(content);
        self.full_log.push_str(content);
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
