//! 待审批构建列表 API

use axum::extract::State;
use axum::{Extension, Json};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::auth::AuthUser;
use crate::middleware::rbac::visible_project_ids;
use sunmao_shared::dto::PendingApprovalItem;
use sunmao_shared::error::AppResult;

/// GET /api/approvals
///
/// 返回当前用户可见项目下等待人工审批的构建列表（status='waiting'），
/// 包含项目/管道名称、等待步骤信息（step_name / prompt / approvers / waiting_since）。
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<Vec<PendingApprovalItem>>> {
    let visible = visible_project_ids(&state.db, auth.as_ref().map(|e| &e.0)).await?;
    if let Some(ref ids) = visible {
        if ids.is_empty() {
            return Ok(Json(vec![]));
        }
    }

    // 查询等待审批的构建及关联信息
    #[derive(Debug, sqlx::FromRow)]
    struct ApprovalRow {
        build_id: Uuid,
        pipeline_id: Uuid,
        project_id: Uuid,
        number: i32,
        branch: String,
        triggered_by: String,
        created_at: chrono::DateTime<chrono::Utc>,
        pipeline_name: String,
        project_name: String,
        step_name: String,
        waiting_since: Option<chrono::DateTime<chrono::Utc>>,
        pipeline_definition: serde_json::Value,
    }

    let rows = if let Some(ref ids) = visible {
        sqlx::query_as::<_, ApprovalRow>(
            r#"SELECT
                b.id AS build_id,
                b.pipeline_id,
                p.id AS project_id,
                b.number,
                b.branch,
                b.triggered_by,
                b.created_at,
                pl.name AS pipeline_name,
                p.name AS project_name,
                s.step_name,
                s.started_at AS waiting_since,
                pl.definition AS pipeline_definition
               FROM builds b
               JOIN pipelines pl ON pl.id = b.pipeline_id
               JOIN projects p ON p.id = pl.project_id
               JOIN build_steps s ON s.build_id = b.id
                 AND s.step_type = 'manual_approval'
                 AND s.status = 'waiting'
               WHERE b.status = 'waiting' AND p.id = ANY($1)
               ORDER BY s.started_at ASC"#,
        )
        .bind(ids)
        .fetch_all(&state.db)
        .await?
    } else {
        sqlx::query_as::<_, ApprovalRow>(
            r#"SELECT
                b.id AS build_id,
                b.pipeline_id,
                p.id AS project_id,
                b.number,
                b.branch,
                b.triggered_by,
                b.created_at,
                pl.name AS pipeline_name,
                p.name AS project_name,
                s.step_name,
                s.started_at AS waiting_since,
                pl.definition AS pipeline_definition
               FROM builds b
               JOIN pipelines pl ON pl.id = b.pipeline_id
               JOIN projects p ON p.id = pl.project_id
               JOIN build_steps s ON s.build_id = b.id
                 AND s.step_type = 'manual_approval'
                 AND s.status = 'waiting'
               WHERE b.status = 'waiting'
               ORDER BY s.started_at ASC"#,
        )
        .fetch_all(&state.db)
        .await?
    };

    let items = rows.into_iter().map(|row| {
        // 从 pipeline definition 中提取 prompt 与 approvers
        let (prompt, approvers) = extract_step_info(&row.pipeline_definition, &row.step_name);

        PendingApprovalItem {
            id: row.build_id,
            pipeline_id: row.pipeline_id,
            project_id: row.project_id,
            number: row.number,
            branch: row.branch,
            triggered_by: row.triggered_by,
            created_at: row.created_at,
            pipeline_name: row.pipeline_name,
            project_name: row.project_name,
            step_name: row.step_name,
            prompt,
            approvers,
            waiting_since: row.waiting_since,
        }
    }).collect();

    Ok(Json(items))
}

/// 从 Pipeline definition JSON 中提取指定 manual_approval 步骤的 prompt 与 approvers
fn extract_step_info(
    definition: &serde_json::Value,
    step_name: &str,
) -> (Option<String>, Option<Vec<String>>) {
    let steps = match definition.get("steps").and_then(|s| s.as_array()) {
        Some(s) => s,
        None => return (None, None),
    };

    for step in steps {
        let is_match = step.get("name")
            .and_then(|n| n.as_str())
            .map(|n| n == step_name)
            .unwrap_or(false);
        if !is_match {
            continue;
        }
        let prompt = step.get("prompt").and_then(|v| v.as_str()).map(|s| s.to_string());
        let approvers = step.get("approvers")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            });
        return (prompt, approvers);
    }

    (None, None)
}
