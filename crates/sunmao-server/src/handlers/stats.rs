//! Dashboard 统计数据 API

use axum::extract::State;
use axum::Json;
use uuid::Uuid;

use crate::app_state::AppState;
use sunmao_shared::dto::{RecentBuildItem, StatsResponse};
use sunmao_shared::error::AppResult;

const RECENT_BUILDS_SQL: &str = r#"SELECT b.id, b.pipeline_id, pl.project_id, b.number, b.status, b.branch, b.triggered_by,
                  b.started_at, b.finished_at, b.created_at,
                  pl.name AS pipeline_name, pr.name AS project_name
           FROM builds b
           JOIN pipelines pl ON pl.id = b.pipeline_id
           JOIN projects pr ON pr.id = pl.project_id
           ORDER BY b.created_at DESC
           LIMIT 10"#;

/// GET /api/stats
///
/// 返回 Dashboard 聚合统计数据：项目/管道数量、今日构建数、运行中/待审批数、
/// 30 天成功率、最近 10 条构建（含项目/管道名称）。
pub async fn get_stats(State(state): State<AppState>) -> AppResult<Json<StatsResponse>> {
    // 项目数
    let (projects,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM projects")
        .fetch_one(&state.db)
        .await?;

    // 管道数
    let (pipelines,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM pipelines")
        .fetch_one(&state.db)
        .await?;

    // 今日构建数
    let (builds_today,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM builds WHERE created_at >= date_trunc('day', now())"
    )
    .fetch_one(&state.db)
    .await?;

    // 运行中
    let (running,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM builds WHERE status = 'running'"
    )
    .fetch_one(&state.db)
    .await?;

    // 待审批
    let (waiting,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM builds WHERE status = 'waiting'"
    )
    .fetch_one(&state.db)
    .await?;

    // 30 天成功率
    let (success_count, total_count): (i64, i64) = sqlx::query_as(
        r#"SELECT
            COUNT(*) FILTER (WHERE status = 'success'),
            COUNT(*) FILTER (WHERE status IN ('success', 'failed'))
           FROM builds WHERE created_at >= now() - interval '30 days'"#
    )
    .fetch_one(&state.db)
    .await?;
    let success_rate_30d = if total_count > 0 {
        success_count as f64 / total_count as f64
    } else {
        1.0
    };

    // 最近 10 条构建
    let rows = sqlx::query_as::<_, (
        Uuid, Uuid, Uuid, i32, String, String, String,
        Option<chrono::DateTime<chrono::Utc>>,
        Option<chrono::DateTime<chrono::Utc>>,
        chrono::DateTime<chrono::Utc>,
        String, String,
    )>(RECENT_BUILDS_SQL)
    .fetch_all(&state.db)
    .await?;

    let recent_builds = rows.into_iter().map(|(
        id, pipeline_id, project_id, number, status, branch, triggered_by,
        started_at, finished_at, created_at, pipeline_name, project_name,
    )| {
        RecentBuildItem {
            id, pipeline_id, project_id, number, status, branch, triggered_by,
            started_at, finished_at, created_at, pipeline_name, project_name,
        }
    }).collect();

    Ok(Json(StatsResponse {
        projects,
        pipelines,
        builds_today,
        running,
        waiting,
        success_rate_30d,
        recent_builds,
    }))
}

#[cfg(test)]
mod tests {
    use super::RECENT_BUILDS_SQL;

    #[test]
    fn recent_builds_sql_uses_declared_pipeline_alias() {
        assert!(RECENT_BUILDS_SQL.contains("JOIN pipelines pl"));
        assert!(RECENT_BUILDS_SQL.contains("pl.project_id"));
        assert!(!RECENT_BUILDS_SQL.contains(" p.project_id"));
    }
}
