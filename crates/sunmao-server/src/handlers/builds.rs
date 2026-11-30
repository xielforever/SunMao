//! 构建管理 API

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use std::collections::HashMap;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::{require_build, require_pipeline};
use sunmao_shared::dto::{ApprovalRequest, BuildQuery, BuildResponse, BuildStepResponse, ListResponse, TriggerBuildRequest};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::{Build, BuildStep};

/// GET /api/pipelines/:pipeline_id/builds
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(pipeline_id): Path<Uuid>,
    Query(query): Query<BuildQuery>,
) -> AppResult<Json<ListResponse<BuildResponse>>> {
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), pipeline_id, "project.read").await?;
    // 动态构建 COUNT 查询
    let mut count_qb = sqlx::QueryBuilder::new(
        "SELECT COUNT(*) FROM builds WHERE pipeline_id = "
    );
    count_qb.push_bind(pipeline_id);
    if let Some(ref status) = query.status {
        count_qb.push(" AND status = ");
        count_qb.push_bind(status);
    }
    if let Some(ref branch) = query.branch {
        count_qb.push(" AND branch = ");
        count_qb.push_bind(branch);
    }
    let (total,): (i64,) = count_qb.build_query_as().fetch_one(&state.db).await?;

    // 动态构建列表查询
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order FROM builds WHERE pipeline_id = "
    );
    qb.push_bind(pipeline_id);
    if let Some(ref status) = query.status {
        qb.push(" AND status = ");
        qb.push_bind(status);
    }
    if let Some(ref branch) = query.branch {
        qb.push(" AND branch = ");
        qb.push_bind(branch);
    }
    qb.push(" ORDER BY number DESC LIMIT ");
    qb.push_bind(query.limit());
    qb.push(" OFFSET ");
    qb.push_bind(query.offset());

    let builds: Vec<Build> = qb.build_query_as().fetch_all(&state.db).await?;

    // 批量查询所有 steps（避免 N+1）
    let build_ids: Vec<Uuid> = builds.iter().map(|b| b.id).collect();
    let all_steps = sqlx::query_as::<_, BuildStep>(
        "SELECT id, build_id, step_name, step_type, step_order, status, log_output, metadata, started_at, finished_at FROM build_steps WHERE build_id = ANY($1) ORDER BY step_order"
    )
    .bind(&build_ids)
    .fetch_all(&state.db)
    .await?;

    // 按 build_id 分组
    let steps_map: HashMap<Uuid, Vec<BuildStep>> = all_steps
        .into_iter()
        .fold(HashMap::new(), |mut map, step| {
            map.entry(step.build_id).or_default().push(step);
            map
        });

    let items = builds.into_iter().map(|build| {
        let steps = steps_map.get(&build.id).cloned().unwrap_or_default();
        BuildResponse {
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
            params: build.params,
            steps: steps.into_iter().map(BuildStepResponse::from).collect(),
        }
    }).collect();

    Ok(Json(ListResponse { items, total, page: query.page, page_size: query.limit() }))
}

/// GET /api/builds/:id
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<BuildResponse>> {
    require_build(&state.db, auth.as_ref().map(|e| &e.0), id, "project.read").await?;

    let build = sqlx::query_as::<_, Build>(
        "SELECT id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order FROM builds WHERE id = $1"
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

    Ok(Json(BuildResponse::from_build_and_steps(build, steps)))
}

/// POST /api/pipelines/:pipeline_id/trigger
pub async fn trigger(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(pipeline_id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<TriggerBuildRequest>,
) -> AppResult<(StatusCode, Json<BuildResponse>)> {
    require_pipeline(&state.db, auth.as_ref().map(|e| &e.0), pipeline_id, "build.trigger").await?;
    // 获取 pipeline 信息
    let pipeline = sqlx::query_as::<_, sunmao_shared::models::Pipeline>(
        "SELECT id, project_id, name, definition, version, created_at, updated_at FROM pipelines WHERE id = $1"
    )
    .bind(pipeline_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("pipeline {} not found", pipeline_id)))?;

    // 根据 pipeline 声明的 params 做服务端校验并合并默认值
    let pipeline_def = sunmao_shared::pipeline::PipelineDef::from_json(&pipeline.definition)
        .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid pipeline definition: {}", e)))?;
    let resolved_params = resolve_build_params(&pipeline_def, &req.params)?;
    let params_json = serde_json::to_value(&resolved_params)
        .unwrap_or_else(|_| serde_json::json!({}));

    // 原子操作：计算编号 + 创建构建记录（避免并发竞态）
    let build = sqlx::query_as::<_, Build>(
        r#"INSERT INTO builds (pipeline_id, number, status, branch, triggered_by, params)
           VALUES (
               $1,
               (SELECT COALESCE(MAX(number), 0) + 1 FROM builds WHERE pipeline_id = $1),
               'pending',
               $2,
               'manual',
               $3
           )
           RETURNING id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order"#
    )
    .bind(pipeline_id)
    .bind(&req.branch)
    .bind(&params_json)
    .fetch_one(&state.db)
    .await?;

    // 根据 pipeline definition 创建构建步骤（含 if/while 子步骤）
    insert_initial_build_steps(&state.db, build.id, &pipeline_def).await?;

    // 查询步骤返回
    let steps = sqlx::query_as::<_, BuildStep>(
        "SELECT id, build_id, step_name, step_type, step_order, status, log_output, metadata, started_at, finished_at FROM build_steps WHERE build_id = $1 ORDER BY step_order"
    )
    .bind(build.id)
    .fetch_all(&state.db)
    .await?;

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "trigger_build", "build", Some(&build.id.to_string()), &username).await;

    Ok((StatusCode::CREATED, Json(BuildResponse::from_build_and_steps(build, steps))))
}

/// 将 PipelineDef 扁平化后的步骤写入 build_steps（trigger、retry 与 webhook 共用）
pub(crate) async fn insert_initial_build_steps(
    db: &sqlx::PgPool,
    build_id: Uuid,
    pipeline_def: &sunmao_shared::pipeline::PipelineDef,
) -> Result<(), sunmao_shared::AppError> {
    let flat = sunmao_shared::pipeline::PipelineDef::flatten_steps_for_persistence(&pipeline_def.steps);
    for (i, (step_name, step_type)) in flat.into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO build_steps (build_id, step_name, step_type, step_order) VALUES ($1, $2, $3, $4)"
        )
        .bind(build_id)
        .bind(step_name)
        .bind(step_type)
        .bind(i as i16)
        .execute(db)
        .await?;
    }
    Ok(())
}

/// 提取 PipelineDef 中所有声明了 default 的参数默认值（供 Webhook 自动触发回填）
pub(crate) fn default_build_params(
    def: &sunmao_shared::pipeline::PipelineDef,
) -> HashMap<String, String> {
    let mut resolved = HashMap::new();
    for p in &def.params {
        if let Some(d) = &p.default {
            resolved.insert(p.name.clone(), d.clone());
        }
    }
    resolved
}

/// 根据 ParamDef 校验与合并触发参数（必填缺失/枚举越界/未声明参数拒绝）
pub(crate) fn resolve_build_params(
    def: &sunmao_shared::pipeline::PipelineDef,
    provided: &HashMap<String, String>,
) -> Result<HashMap<String, String>, sunmao_shared::AppError> {
    use sunmao_shared::pipeline::ParamType;

    // 拒绝未声明的参数
    for key in provided.keys() {
        if !def.params.iter().any(|p| &p.name == key) {
            return Err(sunmao_shared::AppError::Validation(format!(
                "unknown parameter: {}",
                key
            )));
        }
    }

    let mut resolved = HashMap::new();
    for p in &def.params {
        let value = match provided.get(&p.name) {
            Some(v) => v.clone(),
            None => match &p.default {
                Some(d) => d.clone(),
                None => {
                    if p.required {
                        return Err(sunmao_shared::AppError::Validation(format!(
                            "missing required parameter: {}",
                            p.name
                        )));
                    }
                    continue;
                }
            },
        };

        // choice 枚举校验
        if p.param_type == ParamType::Choice {
            if let Some(options) = &p.options {
                if !options.contains(&value) {
                    return Err(sunmao_shared::AppError::Validation(format!(
                        "parameter '{}' value '{}' is not among allowed options",
                        p.name, value
                    )));
                }
            }
        }

        resolved.insert(p.name.clone(), value);
    }

    Ok(resolved)
}

/// POST /api/builds/:id/cancel
pub async fn cancel(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<Json<BuildResponse>> {
    require_build(&state.db, auth.as_ref().map(|e| &e.0), id, "build.cancel").await?;
    let build = sqlx::query_as::<_, Build>(
        r#"UPDATE builds SET status = 'cancelled', finished_at = now()
           WHERE id = $1 AND status IN ('pending', 'running')
           RETURNING id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order"#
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

    // 发送取消信号给正在运行的任务
    if let Some(tx) = state.cancel_tokens.read().await.get(&id) {
        let _ = tx.send(true);
    }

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

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "cancel_build", "build", Some(&build.id.to_string()), &username).await;

    Ok(Json(BuildResponse::from_build_and_steps(build, steps)))
}

/// POST /api/builds/:id/retry
pub async fn retry(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<(StatusCode, Json<BuildResponse>)> {
    require_build(&state.db, auth.as_ref().map(|e| &e.0), id, "build.trigger").await?;
    // 获取原构建信息
    let original = sqlx::query_as::<_, Build>(
        "SELECT id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order FROM builds WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("build {} not found", id)))?;

    // 创建新构建（原子编号），继承原构建参数
    let build = sqlx::query_as::<_, Build>(
        r#"INSERT INTO builds (pipeline_id, number, status, branch, triggered_by, params)
           VALUES (
               $1,
               (SELECT COALESCE(MAX(number), 0) + 1 FROM builds WHERE pipeline_id = $1),
               'pending',
               $2,
               'retry',
               $3
           )
           RETURNING id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order"#
    )
    .bind(original.pipeline_id)
    .bind(&original.branch)
    .bind(&original.params)
    .fetch_one(&state.db)
    .await?;

    // 复制构建步骤定义（含 if/while 子步骤）
    let pipeline_def_row: (serde_json::Value,) = sqlx::query_as(
        "SELECT definition FROM pipelines WHERE id = $1"
    )
    .bind(original.pipeline_id)
    .fetch_one(&state.db)
    .await?;

    let pipeline_def = sunmao_shared::pipeline::PipelineDef::from_json(&pipeline_def_row.0)
        .map_err(|e| sunmao_shared::AppError::Validation(format!("invalid pipeline definition: {}", e)))?;
    insert_initial_build_steps(&state.db, build.id, &pipeline_def).await?;

    let new_steps = sqlx::query_as::<_, BuildStep>(
        "SELECT id, build_id, step_name, step_type, step_order, status, log_output, metadata, started_at, finished_at FROM build_steps WHERE build_id = $1 ORDER BY step_order"
    )
    .bind(build.id)
    .fetch_all(&state.db)
    .await?;

    // 审计日志
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, "retry_build", "build", Some(&build.id.to_string()), &username).await;

    Ok((StatusCode::CREATED, Json(BuildResponse::from_build_and_steps(build, new_steps))))
}

/// POST /api/builds/:id/approve
pub async fn approve(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    body: Option<Json<ApprovalRequest>>,
) -> AppResult<Json<BuildResponse>> {
    decide_approval(state, auth, id, claims, body.map(|b| b.0).unwrap_or_default(), true).await
}

/// POST /api/builds/:id/reject
pub async fn reject(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    body: Option<Json<ApprovalRequest>>,
) -> AppResult<Json<BuildResponse>> {
    decide_approval(state, auth, id, claims, body.map(|b| b.0).unwrap_or_default(), false).await
}

/// 审批决策共享逻辑（approve/reject）
///
/// 以“先乐观锁定 build_steps 审批步骤（status='waiting'）→再翻转 build 状态”防竞态：
/// worker 仅调度 status='pending' 的构建，因此在步骤置 success 之前 build 仍为 waiting，worker 不会提早续跑。
async fn decide_approval(
    state: AppState,
    auth: Option<Extension<AuthUser>>,
    id: Uuid,
    claims: Option<Extension<Claims>>,
    req: ApprovalRequest,
    approved: bool,
) -> AppResult<Json<BuildResponse>> {
    require_build(&state.db, auth.as_ref().map(|e| &e.0), id, "build.approve").await?;

    // 1. 校验 build 处于 waiting
    let build = sqlx::query_as::<_, Build>(
        "SELECT id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order FROM builds WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("build {} not found", id)))?;

    if build.status != "waiting" {
        return Err(sunmao_shared::AppError::Validation(format!(
            "build {} is not awaiting approval (status: {})",
            id, build.status
        )));
    }

    // 2. 定位处于 waiting 的审批步骤
    let waiting_step: Option<(String,)> = sqlx::query_as(
        "SELECT step_name FROM build_steps WHERE build_id = $1 AND step_type = 'manual_approval' AND status = 'waiting' ORDER BY step_order LIMIT 1"
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let step_name = waiting_step
        .map(|(n,)| n)
        .ok_or_else(|| sunmao_shared::AppError::Validation("no manual_approval step is waiting".into()))?;

    // 3. 权限校验：若该步骤声明了 approvers，非超级管理员必须在列表内
    let is_super_admin = auth.as_ref().map(|e| e.0.is_admin).unwrap_or(false);
    let current_user = claims.as_ref().map(|c| c.sub.clone());
    let approvers = load_step_approvers(&state, build.pipeline_id, &step_name).await;
    if !is_super_admin {
        if let Some(list) = &approvers {
            if !list.is_empty() {
                match &current_user {
                    Some(user) if list.contains(user) => {}
                    Some(user) => {
                        return Err(sunmao_shared::AppError::Forbidden(format!(
                            "user '{}' is not an approver for this step",
                            user
                        )));
                    }
                    // 未启用认证（无 claims）：开发模式放行
                    None => {}
                }
            }
        }
    }

    // 4. 原子锁定审批步骤（WHERE status='waiting'），写入决策到 metadata
    let decided_by = current_user.unwrap_or_else(|| "system".to_string());
    let metadata = serde_json::json!({
        "approval": {
            "decision": if approved { "approved" } else { "rejected" },
            "decided_by": decided_by,
            "comment": req.comment,
            "decided_at": chrono::Utc::now().to_rfc3339(),
        }
    });
    let new_step_status = if approved { "success" } else { "failed" };
    let claimed = sqlx::query(
        "UPDATE build_steps SET status = $1, metadata = $2, finished_at = now() WHERE build_id = $3 AND step_name = $4 AND status = 'waiting'"
    )
    .bind(new_step_status)
    .bind(&metadata)
    .bind(id)
    .bind(&step_name)
    .execute(&state.db)
    .await?;

    if claimed.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::Conflict(
            "approval step was already decided".into(),
        ));
    }

    // 5. 翻转 build 状态：approve→pending（触发 worker 续跑）；reject→failed
    if approved {
        sqlx::query("UPDATE builds SET status = 'pending' WHERE id = $1 AND status = 'waiting'")
            .bind(id)
            .execute(&state.db)
            .await?;
    } else {
        sqlx::query("UPDATE builds SET status = 'failed', finished_at = now() WHERE id = $1 AND status = 'waiting'")
            .bind(id)
            .execute(&state.db)
            .await?;
    }

    // 审计日志
    let action = if approved { "approve_build" } else { "reject_build" };
    let username = claims.as_ref().map(|c| c.sub.clone()).unwrap_or_else(|| "system".to_string());
    log_audit(&state, action, "build", Some(&id.to_string()), &username).await;

    // 返回最新状态
    let build = sqlx::query_as::<_, Build>(
        "SELECT id, pipeline_id, number, status, branch, commit_sha, commit_msg, triggered_by, started_at, finished_at, created_at, params, resume_state, paused_step_order FROM builds WHERE id = $1"
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    let steps = sqlx::query_as::<_, BuildStep>(
        "SELECT id, build_id, step_name, step_type, step_order, status, log_output, metadata, started_at, finished_at FROM build_steps WHERE build_id = $1 ORDER BY step_order"
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(BuildResponse::from_build_and_steps(build, steps)))
}

/// 加载指定 manual_approval 步骤声明的 approvers 列表
async fn load_step_approvers(
    state: &AppState,
    pipeline_id: Uuid,
    step_name: &str,
) -> Option<Vec<String>> {
    let row: Option<(serde_json::Value,)> = sqlx::query_as(
        "SELECT definition FROM pipelines WHERE id = $1"
    )
    .bind(pipeline_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let def = sunmao_shared::pipeline::PipelineDef::from_json(&row?.0).ok()?;
    for step in &def.steps {
        if let sunmao_shared::pipeline::StepDef::ManualApproval { name, approvers, .. } = step {
            if name == step_name {
                return approvers.clone();
            }
        }
    }
    None
}
