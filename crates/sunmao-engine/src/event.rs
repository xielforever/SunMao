//! Pipeline 事件系统
//!
//! 使用 tokio broadcast channel 实现进程内事件分发。
//! 用于将构建进度实时推送给 SSE 日志流。

use tokio::sync::broadcast;
use uuid::Uuid;

/// Pipeline 执行事件
#[derive(Debug, Clone)]
pub enum PipelineEvent {
    /// 构建开始
    BuildStarted { build_id: Uuid },
    /// 步骤开始
    StepStarted {
        build_id: Uuid,
        step_name: String,
        step_order: i16,
    },
    /// 日志输出
    LogOutput {
        build_id: Uuid,
        step_name: String,
        content: String,
    },
    /// 步骤完成
    StepFinished {
        build_id: Uuid,
        step_name: String,
        success: bool,
    },
    /// 步骤等待人工审批（suspend-to-DB）
    StepWaiting {
        build_id: Uuid,
        step_name: String,
        step_order: i16,
        prompt: Option<String>,
    },
    /// 步骤被跳过（when 条件为假）
    StepSkipped {
        build_id: Uuid,
        step_name: String,
        step_order: i16,
    },
    /// 构建完成
    BuildFinished {
        build_id: Uuid,
        success: bool,
    },
}

impl PipelineEvent {
    /// 获取关联的 build_id
    pub fn build_id(&self) -> Uuid {
        match self {
            Self::BuildStarted { build_id } => *build_id,
            Self::StepStarted { build_id, .. } => *build_id,
            Self::LogOutput { build_id, .. } => *build_id,
            Self::StepFinished { build_id, .. } => *build_id,
            Self::StepWaiting { build_id, .. } => *build_id,
            Self::StepSkipped { build_id, .. } => *build_id,
            Self::BuildFinished { build_id, .. } => *build_id,
        }
    }
}

/// 事件总线
///
/// 基于 tokio broadcast channel，支持多个订阅者。
#[derive(Clone)]
pub struct EventBus {
    sender: broadcast::Sender<PipelineEvent>,
}

impl EventBus {
    /// 创建新的事件总线
    ///
    /// `capacity` 为 channel 缓冲区大小，超出后旧消息被丢弃。
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self { sender }
    }

    /// 发布事件
    pub fn publish(&self, event: PipelineEvent) {
        // 如果没有订阅者，忽略发送失败
        let _ = self.sender.send(event);
    }

    /// 订阅事件流
    pub fn subscribe(&self) -> broadcast::Receiver<PipelineEvent> {
        self.sender.subscribe()
    }

    /// 当前订阅者数量
    pub fn receiver_count(&self) -> usize {
        self.sender.receiver_count()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(1024)
    }
}
