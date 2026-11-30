//! Prometheus `/metrics` 指标导出端点（Prometheus Exposition Format 0.0.4）

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::Ordering;

use crate::app_state::AppState;
use sunmao_shared::error::AppResult;

pub const DURATION_BUCKETS: &[f64] = &[10.0, 30.0, 60.0, 180.0, 300.0, 600.0, 1800.0, 3600.0];

#[derive(Debug, Default)]
pub struct MetricsSnapshot {
    pub builds_in_flight: usize,
    pub max_concurrent: usize,
    pub approvals_waiting: i64,
    pub schedules_enabled: i64,
    pub builds_by_status: BTreeMap<String, i64>,
    pub duration_buckets: [i64; 8],
    pub duration_count: i64,
    pub duration_sum_secs: f64,
    pub steps_by_type_status: BTreeMap<(String, String), i64>,
}

fn escape_label_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

/// 渲染 Prometheus 文本暴露格式（纯函数，便于单测）
pub fn render_prometheus_metrics(s: &MetricsSnapshot) -> String {
    let mut out = String::with_capacity(2048);

    let _ = writeln!(out, "# HELP sunmao_builds_in_flight Number of builds currently executing on workers.");
    let _ = writeln!(out, "# TYPE sunmao_builds_in_flight gauge");
    let _ = writeln!(out, "sunmao_builds_in_flight {}", s.builds_in_flight);

    let _ = writeln!(out, "# HELP sunmao_worker_max_concurrent Configured maximum concurrent builds.");
    let _ = writeln!(out, "# TYPE sunmao_worker_max_concurrent gauge");
    let _ = writeln!(out, "sunmao_worker_max_concurrent {}", s.max_concurrent);

    let _ = writeln!(out, "# HELP sunmao_approvals_waiting Number of builds waiting for manual approval.");
    let _ = writeln!(out, "# TYPE sunmao_approvals_waiting gauge");
    let _ = writeln!(out, "sunmao_approvals_waiting {}", s.approvals_waiting);

    let _ = writeln!(out, "# HELP sunmao_schedules_enabled Number of enabled cron pipeline schedules.");
    let _ = writeln!(out, "# TYPE sunmao_schedules_enabled gauge");
    let _ = writeln!(out, "sunmao_schedules_enabled {}", s.schedules_enabled);

    let _ = writeln!(out, "# HELP sunmao_builds_total Total number of builds partitioned by status.");
    let _ = writeln!(out, "# TYPE sunmao_builds_total counter");
    for status in ["pending", "running", "waiting", "success", "failed", "cancelled"] {
        let count = s.builds_by_status.get(status).copied().unwrap_or(0);
        let _ = writeln!(out, "sunmao_builds_total{{status=\"{status}\"}} {count}");
    }
    for (status, count) in &s.builds_by_status {
        if !matches!(
            status.as_str(),
            "pending" | "running" | "waiting" | "success" | "failed" | "cancelled"
        ) {
            let _ = writeln!(
                out,
                "sunmao_builds_total{{status=\"{}\"}} {}",
                escape_label_value(status),
                count
            );
        }
    }

    let _ = writeln!(out, "# HELP sunmao_build_duration_seconds Observed duration of completed builds in seconds.");
    let _ = writeln!(out, "# TYPE sunmao_build_duration_seconds histogram");
    for (idx, bound) in DURATION_BUCKETS.iter().enumerate() {
        let _ = writeln!(
            out,
            "sunmao_build_duration_seconds_bucket{{le=\"{bound:.0}\"}} {}",
            s.duration_buckets[idx]
        );
    }
    let _ = writeln!(
        out,
        "sunmao_build_duration_seconds_bucket{{le=\"+Inf\"}} {}",
        s.duration_count
    );
    let _ = writeln!(
        out,
        "sunmao_build_duration_seconds_sum {:.6}",
        s.duration_sum_secs
    );
    let _ = writeln!(out, "sunmao_build_duration_seconds_count {}", s.duration_count);

    let _ = writeln!(out, "# HELP sunmao_build_steps_total Total number of build steps partitioned by step_type and status.");
    let _ = writeln!(out, "# TYPE sunmao_build_steps_total counter");
    for ((step_type, status), count) in &s.steps_by_type_status {
        let _ = writeln!(
            out,
            "sunmao_build_steps_total{{step_type=\"{}\",status=\"{}\"}} {}",
            escape_label_value(step_type),
            escape_label_value(status),
            count
        );
    }

    out
}

/// GET /metrics
pub async fn prometheus_metrics(State(state): State<AppState>) -> AppResult<Response> {
    let build_rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT status, COUNT(*)::bigint FROM builds GROUP BY status")
            .fetch_all(&state.db)
            .await?;

    let mut builds_by_status = BTreeMap::new();
    for (status, count) in build_rows {
        builds_by_status.insert(status, count);
    }
    let approvals_waiting = builds_by_status.get("waiting").copied().unwrap_or(0);

    let schedules_enabled: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM pipeline_schedules WHERE enabled = true",
    )
    .fetch_one(&state.db)
    .await?;

    let dur_row: (i64, i64, i64, i64, i64, i64, i64, i64, i64, f64) = sqlx::query_as(
        "SELECT \
            COUNT(*) FILTER (WHERE dur <= 10.0)::bigint, \
            COUNT(*) FILTER (WHERE dur <= 30.0)::bigint, \
            COUNT(*) FILTER (WHERE dur <= 60.0)::bigint, \
            COUNT(*) FILTER (WHERE dur <= 180.0)::bigint, \
            COUNT(*) FILTER (WHERE dur <= 300.0)::bigint, \
            COUNT(*) FILTER (WHERE dur <= 600.0)::bigint, \
            COUNT(*) FILTER (WHERE dur <= 1800.0)::bigint, \
            COUNT(*) FILTER (WHERE dur <= 3600.0)::bigint, \
            COUNT(*)::bigint, \
            COALESCE(SUM(dur), 0.0)::double precision \
         FROM ( \
            SELECT EXTRACT(EPOCH FROM (finished_at - started_at))::double precision AS dur \
            FROM builds \
            WHERE started_at IS NOT NULL AND finished_at IS NOT NULL AND finished_at >= started_at \
         ) t",
    )
    .fetch_one(&state.db)
    .await?;

    let step_rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT step_type, status, COUNT(*)::bigint FROM build_steps GROUP BY step_type, status",
    )
    .fetch_all(&state.db)
    .await?;
    let mut steps_by_type_status = BTreeMap::new();
    for (step_type, status, count) in step_rows {
        steps_by_type_status.insert((step_type, status), count);
    }

    let snapshot = MetricsSnapshot {
        builds_in_flight: state.worker_in_flight.load(Ordering::Acquire),
        max_concurrent: state.current_config().executor.max_concurrent,
        approvals_waiting,
        schedules_enabled,
        builds_by_status,
        duration_buckets: [
            dur_row.0, dur_row.1, dur_row.2, dur_row.3, dur_row.4, dur_row.5, dur_row.6,
            dur_row.7,
        ],
        duration_count: dur_row.8,
        duration_sum_secs: dur_row.9,
        steps_by_type_status,
    };

    let body = render_prometheus_metrics(&snapshot);
    Ok((
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_prometheus_metrics_format_and_buckets() {
        let mut builds = BTreeMap::new();
        builds.insert("success".to_string(), 12);
        builds.insert("failed".to_string(), 3);
        builds.insert("waiting".to_string(), 1);

        let mut steps = BTreeMap::new();
        steps.insert(("shell".to_string(), "success".to_string()), 15);
        steps.insert(("custom\"type".to_string(), "failed".to_string()), 2);

        let snap = MetricsSnapshot {
            builds_in_flight: 2,
            max_concurrent: 4,
            approvals_waiting: 1,
            schedules_enabled: 5,
            builds_by_status: builds,
            duration_buckets: [1, 4, 8, 11, 13, 14, 15, 15],
            duration_count: 15,
            duration_sum_secs: 1420.5,
            steps_by_type_status: steps,
        };

        let text = render_prometheus_metrics(&snap);
        assert!(text.contains("# HELP sunmao_builds_in_flight "));
        assert!(text.contains("# TYPE sunmao_builds_in_flight gauge\nsunmao_builds_in_flight 2\n"));
        assert!(text.contains("sunmao_worker_max_concurrent 4\n"));
        assert!(text.contains("sunmao_approvals_waiting 1\n"));
        assert!(text.contains("sunmao_schedules_enabled 5\n"));
        assert!(text.contains("sunmao_builds_total{status=\"pending\"} 0\n"));
        assert!(text.contains("sunmao_builds_total{status=\"success\"} 12\n"));
        assert!(text.contains("# TYPE sunmao_build_duration_seconds histogram\n"));
        assert!(text.contains("sunmao_build_duration_seconds_bucket{le=\"10\"} 1\n"));
        assert!(text.contains("sunmao_build_duration_seconds_bucket{le=\"3600\"} 15\n"));
        assert!(text.contains("sunmao_build_duration_seconds_bucket{le=\"+Inf\"} 15\n"));
        assert!(text.contains("sunmao_build_duration_seconds_sum 1420.500000\n"));
        assert!(text.contains("sunmao_build_duration_seconds_count 15\n"));
        assert!(text.contains("sunmao_build_steps_total{step_type=\"shell\",status=\"success\"} 15\n"));
        assert!(text.contains("sunmao_build_steps_total{step_type=\"custom\\\"type\",status=\"failed\"} 2\n"));
    }
}
