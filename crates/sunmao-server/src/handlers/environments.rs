//! 执行环境 API：登记本地 Docker 或远程 Docker，并可指定默认环境。

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use uuid::Uuid;

use crate::app_state::AppState;
use sunmao_shared::dto::{CreateExecutionEnvironmentRequest, ExecutionEnvironmentResponse};
use sunmao_shared::error::AppResult;
use sunmao_shared::models::ExecutionEnvironment;

/// GET /api/execution-environments
pub async fn list(
    State(state): State<AppState>,
) -> AppResult<Json<Vec<ExecutionEnvironmentResponse>>> {
    let rows = sqlx::query_as::<_, ExecutionEnvironment>(
        "SELECT id, name, kind, docker_host, is_default, created_at FROM execution_environments ORDER BY created_at",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows.into_iter().map(ExecutionEnvironmentResponse::from).collect()))
}

/// POST /api/execution-environments
pub async fn create(
    State(state): State<AppState>,
    Json(req): Json<CreateExecutionEnvironmentRequest>,
) -> AppResult<(StatusCode, Json<ExecutionEnvironmentResponse>)> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(sunmao_shared::AppError::Validation("name is required".into()));
    }
    if req.kind != "local_docker" && req.kind != "remote_docker" {
        return Err(sunmao_shared::AppError::Validation(
            "kind must be local_docker or remote_docker".into(),
        ));
    }
    let docker_host = req.docker_host.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if req.kind == "remote_docker" && docker_host.is_none() {
        return Err(sunmao_shared::AppError::Validation(
            "remote_docker requires docker_host".into(),
        ));
    }

    let mut tx = state.db.begin().await?;
    if req.is_default {
        sqlx::query("UPDATE execution_environments SET is_default = false WHERE is_default")
            .execute(&mut *tx)
            .await?;
    }
    let row = sqlx::query_as::<_, ExecutionEnvironment>(
        r#"INSERT INTO execution_environments (name, kind, docker_host, is_default)
           VALUES ($1, $2, $3, $4)
           RETURNING id, name, kind, docker_host, is_default, created_at"#,
    )
    .bind(name)
    .bind(&req.kind)
    .bind(docker_host)
    .bind(req.is_default)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if let Some(db_err) = err.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!(
                    "execution environment '{name}' already exists"
                ));
            }
        }
        sunmao_shared::AppError::from(err)
    })?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row.into())))
}

/// DELETE /api/execution-environments/{id}
pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let result = sqlx::query("DELETE FROM execution_environments WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "execution environment {id} not found"
        )));
    }
    Ok(StatusCode::NO_CONTENT)
}
