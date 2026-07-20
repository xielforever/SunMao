//! SSE 实时日志流
//!
//! 通过 Server-Sent Events 向前端推送构建日志。
//! 客户端连接后，订阅 EventBus 中指定 build_id 的事件。

use axum::extract::{Path, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use std::convert::Infallible;
use std::time::Duration;
use uuid::Uuid;

use crate::app_state::AppState;
use sunmao_engine::event::PipelineEvent;
use sunmao_shared::error::AppResult;

/// GET /api/builds/:id/logs
///
/// SSE 日志流端点。推送该构建的所有事件（日志、步骤状态、构建完成）。
/// 构建完成（BuildFinished）后自动关闭连接。
pub async fn stream_logs(
    State(state): State<AppState>,
    Path(build_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    // 验证构建存在
    let exists: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM builds WHERE id = $1")
        .bind(build_id)
        .fetch_optional(&state.db)
        .await?;

    if exists.is_none() {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "build {} not found",
            build_id
        )));
    }

    // 订阅事件总线
    let mut receiver = state.event_bus.subscribe();

    // 创建 SSE 流
    let stream = async_stream::stream! {
        loop {
            match receiver.recv().await {
                Ok(event) => {
                    // 只推送当前 build 的事件
                    if event.build_id() != build_id {
                        continue;
                    }

                    let (event_type, data) = format_event(&event);
                    yield Ok::<_, Infallible>(Event::default().event(event_type).data(data));

                    // 构建结束时关闭流
                    if matches!(event, PipelineEvent::BuildFinished { .. }) {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    // 订阅者太慢，丢失了 n 条消息，继续
                    tracing::warn!(build_id = %build_id, "SSE subscriber lagged by {} events", n);
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    // channel 关闭
                    break;
                }
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    ))
}

/// 将 PipelineEvent 格式化为 SSE event type + data
fn format_event(event: &PipelineEvent) -> (&'static str, String) {
    match event {
        PipelineEvent::BuildStarted { build_id } => {
            ("build_started", format!("{{\"build_id\":\"{}\"}}", build_id))
        }
        PipelineEvent::StepStarted { build_id, step_name, step_order } => {
            ("step_started", format!(
                "{{\"build_id\":\"{}\",\"step_name\":\"{}\",\"step_order\":{}}}",
                build_id, step_name, step_order
            ))
        }
        PipelineEvent::LogOutput { build_id, step_name, content } => {
            // 转义 JSON 字符串中的特殊字符
            let escaped = serde_json::to_string(content).unwrap_or_default();
            ("log", format!(
                "{{\"build_id\":\"{}\",\"step_name\":\"{}\",\"content\":{}}}",
                build_id, step_name, escaped
            ))
        }
        PipelineEvent::StepFinished { build_id, step_name, success } => {
            ("step_finished", format!(
                "{{\"build_id\":\"{}\",\"step_name\":\"{}\",\"success\":{}}}",
                build_id, step_name, success
            ))
        }
        PipelineEvent::BuildFinished { build_id, success } => {
            ("build_finished", format!(
                "{{\"build_id\":\"{}\",\"success\":{}}}",
                build_id, success
            ))
        }
    }
}
