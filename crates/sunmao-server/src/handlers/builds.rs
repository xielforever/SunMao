//! 构建管理 API

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use uuid::Uuid;

use crate::app_state::AppState;
use sunmao_shared::dto::{BuildResponse, BuildStepResponse, ListResponse, TriggerBuildRequest};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::{Build, BuildStep};

/// GET /api/pipelines/:pipeline_id/builds
pub async fn list(
    State(state): State<AppState>,
    Path(pipeline_id): Path<Uuid>,
) -> AppResult<Json<ListResponse<BuildResponse>>> {
    let builds = sqlx::query_as::<_, Build>(
        "SELECT id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at FROM builds WHERE pipeline_id = $1 ORDER BY number DESC"
    )
    .bind(pipeline_id)
    .fetch_all(&state.db)
    .await?;

    let total = builds.len() as i64;
    let mut items = Vec::with_capacity(builds.len());

    for build in builds {
        let steps = sqlx::query_as::<_, BuildStep>(
            "SELECT id, build_id, step_name, step_type, step_order, status, log_output, metadata, started_at, finished_at FROM build_steps WHERE build_id = $1 ORDER BY step_order"
        )
        .bind(build.id)
        .fetch_all(&state.db)
        .await?;

        items.push(BuildResponse {
            id: build.id,
            pipeline_id: build.pipeline_id,
            number: build.number,
            status: build.status,
            branch: build.branch,
            commit_sha: build.commit_sha,
            commit_msg: build.commit_msg,
            triggered_by: build.triggered_by,
            started_at: build.started_at,
            finished_at: build.finished_at,
            created_at: build.created_at,
            steps: steps.into_iter().map(BuildStepResponse::from).collect(),
        });
    }

    Ok(Json(ListResponse { items, total }))
}

/// GET /api/builds/:id
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<BuildResponse>> {
    let build = sqlx::query_as::<_, Build>(
        "SELECT id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at FROM builds WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("build {} not found", id)))?;

    let steps = sqlx::query_as::<_, BuildStep>(
        "SELECT id, build_id, step_name, step_type, step_order, status, log_output, metadata, started_at, finished_at FROM build_steps WHERE build_id = $1 ORDER BY step_order"
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(BuildResponse {
        id: build.id,
        pipeline_id: build.pipeline_id,
        number: build.number,
        status: build.status,
        branch: build.branch,
        commit_sha: build.commit_sha,
        commit_msg: build.commit_msg,
        triggered_by: build.triggered_by,
        started_at: build.started_at,
        finished_at: build.finished_at,
        created_at: build.created_at,
        steps: steps.into_iter().map(BuildStepResponse::from).collect(),
    }))
}

/// POST /api/pipelines/:pipeline_id/trigger
pub async fn trigger(
    State(state): State<AppState>,
    Path(pipeline_id): Path<Uuid>,
    Json(req): Json<TriggerBuildRequest>,
) -> AppResult<(StatusCode, Json<BuildResponse>)> {
    // 获取 pipeline 信息
    let pipeline = sqlx::query_as::<_, sunmao_shared::models::Pipeline>(
        "SELECT id, project_id, name, definition, version, created_at, updated_at FROM pipelines WHERE id = $1"
    )
    .bind(pipeline_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("pipeline {} not found", pipeline_id)))?;

    // 计算下一个构建编号
    let next_number: (i32,) = sqlx::query_as(
        "SELECT COALESCE(MAX(number), 0) + 1 FROM builds WHERE pipeline_id = $1"
    )
    .bind(pipeline_id)
    .fetch_one(&state.db)
    .await?;

    // 创建构建记录
    let build = sqlx::query_as::<_, Build>(
        r#"INSERT INTO builds (pipeline_id, number, status, branch, triggered_by)
           VALUES ($1, $2, 'pending', $3, 'manual')
           RETURNING id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at"#
    )
    .bind(pipeline_id)
    .bind(next_number.0)
    .bind(&req.branch)
    .fetch_one(&state.db)
    .await?;

    // 根据 pipeline definition 创建构建步骤
    let definition = &pipeline.definition;
    if let Some(steps) = definition.get("steps").and_then(|s| s.as_array()) {
        for (i, step) in steps.iter().enumerate() {
            let step_name = step.get("name").and_then(|n| n.as_str()).unwrap_or("unnamed");
            let step_type = step.get("type").and_then(|t| t.as_str()).unwrap_or("unknown");

            sqlx::query(
                "INSERT INTO build_steps (build_id, step_name, step_type, step_order) VALUES ($1, $2, $3, $4)"
            )
            .bind(build.id)
            .bind(step_name)
            .bind(step_type)
            .bind(i as i16)
            .execute(&state.db)
            .await?;
        }
    }

    // 查询步骤返回
    let steps = sqlx::query_as::<_, BuildStep>(
        "SELECT id, build_id, step_name, step_type, step_order, status, log_output, metadata, started_at, finished_at FROM build_steps WHERE build_id = $1 ORDER BY step_order"
    )
    .bind(build.id)
    .fetch_all(&state.db)
    .await?;

    Ok((StatusCode::CREATED, Json(BuildResponse {
        id: build.id,
        pipeline_id: build.pipeline_id,
        number: build.number,
        status: build.status,
        branch: build.branch,
        commit_sha: build.commit_sha,
        commit_msg: build.commit_msg,
        triggered_by: build.triggered_by,
        started_at: build.started_at,
        finished_at: build.finished_at,
        created_at: build.created_at,
        steps: steps.into_iter().map(BuildStepResponse::from).collect(),
    })))
}

/// POST /api/builds/:id/cancel
pub async fn cancel(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<BuildResponse>> {
    let build = sqlx::query_as::<_, Build>(
        r#"UPDATE builds SET status = 'cancelled', finished_at = now()
           WHERE id = $1 AND status IN ('pending', 'running')
           RETURNING id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at"#
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| {
        sunmao_shared::AppError::Validation(format!(
            "build {} is not in a cancellable state",
            id
        ))
    })?;

    // 取消未完成的步骤
    sqlx::query(
        "UPDATE build_steps SET status = 'cancelled', finished_at = now() WHERE build_id = $1 AND status IN ('pending', 'running')"
    )
    .bind(id)
    .execute(&state.db)
    .await?;

    let steps = sqlx::query_as::<_, BuildStep>(
        "SELECT id, build_id, step_name, step_type, step_order, status, log_output, metadata, started_at, finished_at FROM build_steps WHERE build_id = $1 ORDER BY step_order"
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(BuildResponse {
        id: build.id,
        pipeline_id: build.pipeline_id,
        number: build.number,
        status: build.status,
        branch: build.branch,
        commit_sha: build.commit_sha,
        commit_msg: build.commit_msg,
        triggered_by: build.triggered_by,
        started_at: build.started_at,
        finished_at: build.finished_at,
        created_at: build.created_at,
        steps: steps.into_iter().map(BuildStepResponse::from).collect(),
    }))
}
