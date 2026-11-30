//! Pipeline Cron 定时调度 API 与表达式计算

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use std::collections::HashMap;
use std::str::FromStr;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::handlers::builds::{insert_initial_build_steps, resolve_build_params};
use crate::middleware::audit::{log_audit, log_audit_full};
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{require_pipeline, require_project};
use sunmao_shared::dto::{CreateScheduleRequest, ScheduleResponse, UpdateScheduleRequest};
use sunmao_shared::error::{AppError, AppResult};
use sunmao_shared::models::PipelineSchedule;
use sunmao_shared::pipeline::PipelineDef;

/// 标准化 Cron 表达式：支持标准 5 段（自动补秒段 `0`）或 6/7 段表达式及 `@daily` 等预设。
pub fn normalize_cron_expr(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("cron_expr cannot be empty".to_string());
    }
    if trimmed.starts_with('@') {
        return Ok(trimmed.to_string());
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    match parts.len() {
        5 => Ok(format!("0 {}", parts.join(" "))),
        6 | 7 => Ok(parts.join(" ")),
        n => Err(format!(
            "invalid cron_expr '{trimmed}': expected 5, 6, or 7 fields, got {n}"
        )),
    }
}

/// 按给定 Cron 表达式与 IANA 时区，计算严格晚于 `after_utc` 的下一次触发时间（UTC）。
pub fn compute_next_run(
    cron_expr: &str,
    timezone: &str,
    after_utc: DateTime<Utc>,
) -> Result<DateTime<Utc>, String> {
    let normalized = normalize_cron_expr(cron_expr)?;
    let schedule = cron::Schedule::from_str(&normalized)
        .map_err(|e| format!("invalid cron_expr '{cron_expr}': {e}"))?;

    let tz_name = if timezone.trim().is_empty() {
        "UTC"
    } else {
        timezone.trim()
    };
    let tz: chrono_tz::Tz = tz_name
        .parse()
        .map_err(|_| format!("invalid timezone '{tz_name}' (expected IANA tz like Asia/Shanghai or UTC)"))?;

    let after_local = after_utc.with_timezone(&tz);
    let next_local = schedule
        .after(&after_local)
        .next()
        .ok_or_else(|| format!("cron_expr '{cron_expr}' has no future occurrence"))?;
    Ok(next_local.with_timezone(&Utc))
}

/// 在给定连接或事务中创建构建并初始化步骤（供立即试跑与 Worker 定时调度共用）
pub(crate) async fn enqueue_build_for_schedule(
    db: &PgPool,
    pipeline_id: Uuid,
    branch: &str,
    params_json: &serde_json::Value,
    triggered_by: &str,
) -> AppResult<(Uuid, i32)> {
    let row: Option<(serde_json::Value, String)> = sqlx::query_as(
        "SELECT pl.definition, p.default_branch \
         FROM pipelines pl JOIN projects p ON p.id = pl.project_id \
         WHERE pl.id = $1",
    )
    .bind(pipeline_id)
    .fetch_optional(db)
    .await?;

    let Some((definition, default_branch)) = row else {
        return Err(AppError::NotFound(format!("pipeline {pipeline_id} not found")));
    };

    let pipeline_def = PipelineDef::from_json(&definition)
        .map_err(|e| AppError::Validation(format!("invalid pipeline definition: {e}")))?;

    let provided: HashMap<String, String> = params_json
        .as_object()
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();

    let resolved = resolve_build_params(&pipeline_def, &provided)?;
    let effective_params = serde_json::to_value(&resolved).unwrap_or_else(|_| serde_json::json!({}));

    let effective_branch = if branch.trim().is_empty() {
        default_branch
    } else {
        branch.trim().to_string()
    };

    let build: (Uuid, i32) = sqlx::query_as(
        r#"INSERT INTO builds (pipeline_id, number, status, branch, triggered_by, params)
           VALUES (
               $1,
               (SELECT COALESCE(MAX(number), 0) + 1 FROM builds WHERE pipeline_id = $1),
               'pending',
               $2,
               $3,
               $4
           )
           RETURNING id, number"#,
    )
    .bind(pipeline_id)
    .bind(&effective_branch)
    .bind(triggered_by)
    .bind(&effective_params)
    .fetch_one(db)
    .await?;

    insert_initial_build_steps(db, build.0, &pipeline_def).await?;
    Ok(build)
}

async fn validate_schedule_params(
    db: &PgPool,
    pipeline_id: Uuid,
    params: &HashMap<String, String>,
) -> AppResult<()> {
    let def_val: Option<(serde_json::Value,)> =
        sqlx::query_as("SELECT definition FROM pipelines WHERE id = $1")
            .bind(pipeline_id)
            .fetch_optional(db)
            .await?;
    let Some((definition,)) = def_val else {
        return Err(AppError::NotFound(format!("pipeline {pipeline_id} not found")));
    };
    let pipeline_def = PipelineDef::from_json(&definition)
        .map_err(|e| AppError::Validation(format!("invalid pipeline definition: {e}")))?;
    resolve_build_params(&pipeline_def, params)?;
    Ok(())
}

/// GET /api/projects/:project_id/schedules
pub async fn list_for_project(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(project_id): Path<Uuid>,
) -> AppResult<Json<Vec<ScheduleResponse>>> {
    require_project(&state.db, auth.as_ref().map(|e| &e.0), project_id, "project.read").await?;

    let rows = sqlx::query_as::<_, (
        Uuid, Uuid, String, String, String, String, serde_json::Value, bool,
        Option<DateTime<Utc>>, Option<DateTime<Utc>>, Option<Uuid>, String,
        DateTime<Utc>, DateTime<Utc>, String
    )>(
        "SELECT s.id, s.pipeline_id, s.name, s.cron_expr, s.timezone, s.branch, s.params, s.enabled, \
                s.next_run_at, s.last_run_at, s.last_build_id, s.created_by, s.created_at, s.updated_at, \
                pl.name AS pipeline_name \
         FROM pipeline_schedules s \
         JOIN pipelines pl ON pl.id = s.pipeline_id \
         WHERE pl.project_id = $1 \
         ORDER BY s.created_at DESC",
    )
    .bind(project_id)
    .fetch_all(&state.db)
    .await?;

    let items = rows
        .into_iter()
        .map(
            |(
                id,
                pipeline_id,
                name,
                cron_expr,
                timezone,
                branch,
                params,
                enabled,
                next_run_at,
                last_run_at,
                last_build_id,
                created_by,
                created_at,
                updated_at,
                pipeline_name,
            )| {
                let mut resp = ScheduleResponse::from(PipelineSchedule {
                    id,
                    pipeline_id,
                    name,
                    cron_expr,
                    timezone,
                    branch,
                    params,
                    enabled,
                    next_run_at,
                    last_run_at,
                    last_build_id,
                    created_by,
                    created_at,
                    updated_at,
                });
                resp.pipeline_name = Some(pipeline_name);
                resp
            },
        )
        .collect();

    Ok(Json(items))
}

/// GET /api/pipelines/:pipeline_id/schedules
pub async fn list_for_pipeline(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(pipeline_id): Path<Uuid>,
) -> AppResult<Json<Vec<ScheduleResponse>>> {
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), pipeline_id, "project.read").await?;

    let rows = sqlx::query_as::<_, PipelineSchedule>(
        "SELECT id, pipeline_id, name, cron_expr, timezone, branch, params, enabled, \
                next_run_at, last_run_at, last_build_id, created_by, created_at, updated_at \
         FROM pipeline_schedules WHERE pipeline_id = $1 ORDER BY created_at DESC",
    )
    .bind(pipeline_id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(rows.into_iter().map(ScheduleResponse::from).collect()))
}

/// POST /api/pipelines/:pipeline_id/schedules
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(pipeline_id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateScheduleRequest>,
) -> AppResult<(StatusCode, Json<ScheduleResponse>)> {
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), pipeline_id, "pipeline.manage").await?;

    let name = req.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("schedule name is required".into()));
    }
    let tz = if req.timezone.trim().is_empty() {
        "UTC".to_string()
    } else {
        req.timezone.trim().to_string()
    };
    let computed_next = compute_next_run(&req.cron_expr, &tz, Utc::now())
        .map_err(AppError::Validation)?;
    let next_run_at = if req.enabled { Some(computed_next) } else { None };

    validate_schedule_params(&state.db, pipeline_id, &req.params).await?;
    let params_json = serde_json::to_value(&req.params).unwrap_or_else(|_| serde_json::json!({}));
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());

    let schedule = sqlx::query_as::<_, PipelineSchedule>(
        "INSERT INTO pipeline_schedules \
             (pipeline_id, name, cron_expr, timezone, branch, params, enabled, next_run_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
         RETURNING id, pipeline_id, name, cron_expr, timezone, branch, params, enabled, \
                   next_run_at, last_run_at, last_build_id, created_by, created_at, updated_at",
    )
    .bind(pipeline_id)
    .bind(name)
    .bind(req.cron_expr.trim())
    .bind(&tz)
    .bind(req.branch.trim())
    .bind(&params_json)
    .bind(req.enabled)
    .bind(next_run_at)
    .bind(&username)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("schedule '{}' already exists in this pipeline", name));
            }
        }
        AppError::from(e)
    })?;

    log_audit_full(
        &state,
        "create_schedule",
        "schedule",
        Some(&schedule.id.to_string()),
        &username,
        "",
        serde_json::json!({ "pipeline_id": pipeline_id, "cron_expr": schedule.cron_expr, "timezone": schedule.timezone }),
    )
    .await;

    Ok((StatusCode::CREATED, Json(ScheduleResponse::from(schedule))))
}

/// PUT /api/schedules/:id
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateScheduleRequest>,
) -> AppResult<Json<ScheduleResponse>> {
    let existing = sqlx::query_as::<_, PipelineSchedule>(
        "SELECT id, pipeline_id, name, cron_expr, timezone, branch, params, enabled, \
                next_run_at, last_run_at, last_build_id, created_by, created_at, updated_at \
         FROM pipeline_schedules WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("schedule {id} not found")))?;

    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), existing.pipeline_id, "pipeline.manage").await?;

    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.name)
        .to_string();
    let cron_expr = req
        .cron_expr
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.cron_expr)
        .to_string();
    let timezone = req
        .timezone
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&existing.timezone)
        .to_string();
    let branch = req
        .branch
        .as_deref()
        .map(str::trim)
        .unwrap_or(&existing.branch)
        .to_string();
    let enabled = req.enabled.unwrap_or(existing.enabled);

    let params_json = if let Some(ref p) = req.params {
        validate_schedule_params(&state.db, existing.pipeline_id, p).await?;
        serde_json::to_value(p).unwrap_or_else(|_| serde_json::json!({}))
    } else {
        existing.params.clone()
    };

    let computed_next = compute_next_run(&cron_expr, &timezone, Utc::now())
        .map_err(AppError::Validation)?;
    let next_run_at = if enabled { Some(computed_next) } else { None };

    let updated = sqlx::query_as::<_, PipelineSchedule>(
        "UPDATE pipeline_schedules \
         SET name = $2, cron_expr = $3, timezone = $4, branch = $5, params = $6, \
             enabled = $7, next_run_at = $8, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, pipeline_id, name, cron_expr, timezone, branch, params, enabled, \
                   next_run_at, last_run_at, last_build_id, created_by, created_at, updated_at",
    )
    .bind(id)
    .bind(&name)
    .bind(&cron_expr)
    .bind(&timezone)
    .bind(&branch)
    .bind(&params_json)
    .bind(enabled)
    .bind(next_run_at)
    .fetch_one(&state.db)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return AppError::Conflict(format!("schedule '{}' already exists in this pipeline", name));
            }
        }
        AppError::from(e)
    })?;

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "update_schedule",
        "schedule",
        Some(&id.to_string()),
        &username,
    )
    .await;

    Ok(Json(ScheduleResponse::from(updated)))
}

/// DELETE /api/schedules/:id
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    let pipeline_id: Option<Uuid> =
        sqlx::query_scalar("SELECT pipeline_id FROM pipeline_schedules WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(pid) = pipeline_id else {
        return Err(AppError::NotFound(format!("schedule {id} not found")));
    };
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), pid, "pipeline.manage").await?;

    sqlx::query("DELETE FROM pipeline_schedules WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "delete_schedule", "schedule", Some(&id.to_string()), &username).await;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/schedules/:id/trigger
pub async fn trigger_now(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    let sched = sqlx::query_as::<_, PipelineSchedule>(
        "SELECT id, pipeline_id, name, cron_expr, timezone, branch, params, enabled, \
                next_run_at, last_run_at, last_build_id, created_by, created_at, updated_at \
         FROM pipeline_schedules WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("schedule {id} not found")))?;

    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), sched.pipeline_id, "build.trigger").await?;

    let triggered_by = format!("schedule:{}", sched.name);
    let (build_id, number) = enqueue_build_for_schedule(
        &state.db,
        sched.pipeline_id,
        &sched.branch,
        &sched.params,
        &triggered_by,
    )
    .await?;

    let _ = sqlx::query(
        "UPDATE pipeline_schedules SET last_run_at = now(), last_build_id = $2, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(build_id)
    .execute(&state.db)
    .await;

    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit_full(
        &state,
        "trigger_schedule",
        "schedule",
        Some(&id.to_string()),
        &username,
        "",
        serde_json::json!({ "build_id": build_id, "build_number": number }),
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "build_id": build_id, "number": number })),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn test_normalize_cron_expr_supports_5_and_6_fields() {
        assert_eq!(normalize_cron_expr("0 2 * * *").unwrap(), "0 0 2 * * *");
        assert_eq!(normalize_cron_expr("*/5 * * * *").unwrap(), "0 */5 * * * *");
        assert_eq!(normalize_cron_expr("30 0 2 * * *").unwrap(), "30 0 2 * * *");
        assert_eq!(normalize_cron_expr("@daily").unwrap(), "@daily");
        assert!(normalize_cron_expr("* *").is_err());
        assert!(normalize_cron_expr("").is_err());
    }

    #[test]
    fn test_compute_next_run_respects_iana_timezone() {
        // 2026-11-30 01:00 UTC = 2026-11-30 09:00 Asia/Shanghai
        // "0 10 * * *" in Asia/Shanghai => 2026-11-30 10:00 CST = 2026-11-30 02:00 UTC
        let base = Utc.with_ymd_and_hms(2026, 11, 30, 1, 0, 0).unwrap();
        let next = compute_next_run("0 10 * * *", "Asia/Shanghai", base).unwrap();
        assert_eq!(next, Utc.with_ymd_and_hms(2026, 11, 30, 2, 0, 0).unwrap());

        assert!(compute_next_run("0 10 * * *", "Invalid/Zone", base).is_err());
    }
}
