//! 日志流采集
//!
//! 提供带缓冲的日志写入，避免过于频繁的事件发布。
//! 策略：4KB 缓冲 + 200ms 定时刷出。

use crate::event::{EventBus, PipelineEvent};
use uuid::Uuid;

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

        // 缓冲区满时立即刷出
        if self.buffer.len() >= self.max_buffer_size {
            self.flush();
        }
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
