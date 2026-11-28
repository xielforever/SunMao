//! SSE 实时日志流
//!
//! 通过 Server-Sent Events 向前端推送构建日志。
//! 客户端连接后，订阅 EventBus 中指定 build_id 的事件。

use axum::extract::{Path, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::Extension;
use futures_util::stream::BoxStream;
use std::convert::Infallible;
use std::time::Duration;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::auth::AuthUser;
use crate::middleware::rbac::require_build;
use sunmao_engine::event::PipelineEvent;
use sunmao_shared::error::AppResult;

/// GET /api/builds/:id/logs
///
/// SSE 日志流端点。推送该构建的所有事件（日志、步骤状态、构建完成）。
/// 如果构建已完成，直接推送历史日志后关闭。
/// 构建完成（BuildFinished）后自动关闭连接。
pub async fn stream_logs(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(build_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    require_build(&state.db, auth.as_ref().map(|e| &e.0), build_id, "project.read").await?;
    // 验证构建存在并获取状态
    let build_row: Option<(String,)> = sqlx::query_as("SELECT status FROM builds WHERE id = $1")
        .bind(build_id)
        .fetch_optional(&state.db)
        .await?;

    let build_status = match build_row {
        Some((status,)) => status,
        None => {
            return Err(sunmao_shared::AppError::NotFound(format!(
                "build {} not found",
                build_id
            )));
        }
    };

    // 如果构建已完成，从数据库读取历史日志
    let is_terminal = matches!(build_status.as_str(), "success" | "failed" | "cancelled");

    let stream: BoxStream<'static, Result<Event, Infallible>> = if is_terminal {
        let steps = sqlx::query_as::<_, (String, String, String, i16, bool)>(
            "SELECT step_name, status, log_output, step_order, started_at IS NOT NULL FROM build_steps WHERE build_id = $1 ORDER BY step_order"
        )
        .bind(build_id)
        .fetch_all(&state.db)
        .await?;

        let success = build_status == "success";
        Box::pin(async_stream::stream! {
            for (step_name, status, log_output, step_order, has_started) in &steps {
                let escaped_name = serde_json::to_string(step_name).unwrap_or_else(|_| "\"\"".to_string());
                if status == "skipped" {
                    let data = format!(
                        "{{\"build_id\":\"{}\",\"step_name\":{},\"step_order\":{}}}",
                        build_id, escaped_name, step_order
                    );
                    yield Ok(Event::default().event("step_skipped").data(data));
                } else {
                    let should_emit_lifecycle = *has_started
                        || matches!(status.as_str(), "success" | "failed" | "running" | "waiting")
                        || !log_output.is_empty();
                    if should_emit_lifecycle {
                        let start_data = format!(
                            "{{\"build_id\":\"{}\",\"step_name\":{},\"step_order\":{}}}",
                            build_id, escaped_name, step_order
                        );
                        yield Ok(Event::default().event("step_started").data(start_data));
                    }
                    if !log_output.is_empty() {
                        let escaped = serde_json::to_string(log_output).unwrap_or_default();
                        let data = format!(
                            "{{\"build_id\":\"{}\",\"step_name\":{},\"content\":{}}}",
                            build_id, escaped_name, escaped
                        );
                        yield Ok(Event::default().event("log").data(data));
                    }
                    if status == "success" || status == "failed" || (*has_started && status == "cancelled") {
                        let step_ok = status == "success";
                        let finish_data = format!(
                            "{{\"build_id\":\"{}\",\"step_name\":{},\"success\":{}}}",
                            build_id, escaped_name, step_ok
                        );
                        yield Ok(Event::default().event("step_finished").data(finish_data));
                    }
                }
            }
            let data = format!("{{\"build_id\":\"{}\",\"success\":{}}}", build_id, success);
            yield Ok(Event::default().event("build_finished").data(data));
        })
    } else {
        // 构建进行中，订阅实时事件
        let mut receiver = state.event_bus.subscribe();
        Box::pin(async_stream::stream! {
            loop {
                match receiver.recv().await {
                    Ok(event) => {
                        if event.build_id() != build_id {
                            continue;
                        }
                        let (event_type, data) = format_event(&event);
                        yield Ok(Event::default().event(event_type).data(data));
                        if matches!(event, PipelineEvent::BuildFinished { .. }) {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(build_id = %build_id, "SSE subscriber lagged by {} events", n);
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        break;
                    }
                }
            }
        })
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
        PipelineEvent::StepWaiting { build_id, step_name, step_order, prompt } => {
            let escaped_prompt = serde_json::to_string(&prompt.clone().unwrap_or_default()).unwrap_or_else(|_| "\"\"".to_string());
            ("step_waiting", format!(
                "{{\"build_id\":\"{}\",\"step_name\":\"{}\",\"step_order\":{},\"prompt\":{}}}",
                build_id, step_name, step_order, escaped_prompt
            ))
        }
        PipelineEvent::StepSkipped { build_id, step_name, step_order } => {
            ("step_skipped", format!(
                "{{\"build_id\":\"{}\",\"step_name\":\"{}\",\"step_order\":{}}}",
                build_id, step_name, step_order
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
