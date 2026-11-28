//! Dashboard 统计数据 API

use axum::extract::State;
use axum::{Extension, Json};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::auth::AuthUser;
use crate::middleware::rbac::visible_project_ids;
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
/// 返回 Dashboard 聚合统计数据（按当前用户可见项目范围过滤）。
pub async fn get_stats(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<StatsResponse>> {
    let visible = visible_project_ids(&state.db, auth.as_ref().map(|e| &e.0)).await?;
    if let Some(ref ids) = visible {
        if ids.is_empty() {
            return Ok(Json(StatsResponse {
                projects: 0,
                pipelines: 0,
                builds_today: 0,
                running: 0,
                waiting: 0,
                success_rate_30d: 1.0,
                recent_builds: vec![],
            }));
        }
    }

    let (projects, pipelines, builds_today, running, waiting, success_count, total_count, rows) =
        if let Some(ref ids) = visible {
            let (projects,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM projects WHERE id = ANY($1)")
                .bind(ids)
                .fetch_one(&state.db)
                .await?;
            let (pipelines,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM pipelines WHERE project_id = ANY($1)")
                .bind(ids)
                .fetch_one(&state.db)
                .await?;
            let (builds_today,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM builds b JOIN pipelines pl ON pl.id = b.pipeline_id \
                 WHERE pl.project_id = ANY($1) AND b.created_at >= date_trunc('day', now())",
            )
            .bind(ids)
            .fetch_one(&state.db)
            .await?;
            let (running,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM builds b JOIN pipelines pl ON pl.id = b.pipeline_id \
                 WHERE pl.project_id = ANY($1) AND b.status = 'running'",
            )
            .bind(ids)
            .fetch_one(&state.db)
            .await?;
            let (waiting,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM builds b JOIN pipelines pl ON pl.id = b.pipeline_id \
                 WHERE pl.project_id = ANY($1) AND b.status = 'waiting'",
            )
            .bind(ids)
            .fetch_one(&state.db)
            .await?;
            let (success_count, total_count): (i64, i64) = sqlx::query_as(
                r#"SELECT
                    COUNT(*) FILTER (WHERE b.status = 'success'),
                    COUNT(*) FILTER (WHERE b.status IN ('success', 'failed'))
                   FROM builds b
                   JOIN pipelines pl ON pl.id = b.pipeline_id
                   WHERE pl.project_id = ANY($1) AND b.created_at >= now() - interval '30 days'"#,
            )
            .bind(ids)
            .fetch_one(&state.db)
            .await?;
            let rows = sqlx::query_as::<_, (
                Uuid, Uuid, Uuid, i32, String, String, String,
                Option<chrono::DateTime<chrono::Utc>>,
                Option<chrono::DateTime<chrono::Utc>>,
                chrono::DateTime<chrono::Utc>,
                String, String,
            )>(
                r#"SELECT b.id, b.pipeline_id, pl.project_id, b.number, b.status, b.branch, b.triggered_by,
                          b.started_at, b.finished_at, b.created_at,
                          pl.name AS pipeline_name, pr.name AS project_name
                   FROM builds b
                   JOIN pipelines pl ON pl.id = b.pipeline_id
                   JOIN projects pr ON pr.id = pl.project_id
                   WHERE pr.id = ANY($1)
                   ORDER BY b.created_at DESC
                   LIMIT 10"#,
            )
            .bind(ids)
            .fetch_all(&state.db)
            .await?;
            (projects, pipelines, builds_today, running, waiting, success_count, total_count, rows)
        } else {
            let (projects,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM projects")
                .fetch_one(&state.db)
                .await?;
            let (pipelines,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM pipelines")
                .fetch_one(&state.db)
                .await?;
            let (builds_today,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM builds WHERE created_at >= date_trunc('day', now())",
            )
            .fetch_one(&state.db)
            .await?;
            let (running,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM builds WHERE status = 'running'",
            )
            .fetch_one(&state.db)
            .await?;
            let (waiting,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM builds WHERE status = 'waiting'",
            )
            .fetch_one(&state.db)
            .await?;
            let (success_count, total_count): (i64, i64) = sqlx::query_as(
                r#"SELECT
                    COUNT(*) FILTER (WHERE status = 'success'),
                    COUNT(*) FILTER (WHERE status IN ('success', 'failed'))
                   FROM builds WHERE created_at >= now() - interval '30 days'"#,
            )
            .fetch_one(&state.db)
            .await?;
            let rows = sqlx::query_as::<_, (
                Uuid, Uuid, Uuid, i32, String, String, String,
                Option<chrono::DateTime<chrono::Utc>>,
                Option<chrono::DateTime<chrono::Utc>>,
                chrono::DateTime<chrono::Utc>,
                String, String,
            )>(RECENT_BUILDS_SQL)
            .fetch_all(&state.db)
            .await?;
            (projects, pipelines, builds_today, running, waiting, success_count, total_count, rows)
        };

    let success_rate_30d = if total_count > 0 {
        success_count as f64 / total_count as f64
    } else {
        1.0
    };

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
