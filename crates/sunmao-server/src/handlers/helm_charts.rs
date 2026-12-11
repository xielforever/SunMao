//! 平台 Helm Chart 模板管理 API
//!
//! 允许在 SunMao 平台维护多文件 Helm Chart 模板（Chart.yaml、values.yaml、templates/*），
//! 并在 Pipeline `helm_deploy` 步骤中通过 `chart_template` 或 `platform://<name>` 直接引用。

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::log_audit;
use crate::middleware::auth::{AuthUser, Claims};
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{
    CreateHelmChartVersionRequest, HelmChartVersionResponse, RollbackHelmChartRequest,
};
use sunmao_shared::error::AppResult;

#[derive(Debug, Serialize)]
pub struct HelmChartResponse {
    pub id: Uuid,
    pub name: String,
    pub version: String,
    pub description: String,
    pub files: BTreeMap<String, String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreateHelmChartRequest {
    pub name: String,
    #[serde(default = "default_chart_version")]
    pub version: String,
    #[serde(default)]
    pub description: String,
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateHelmChartRequest {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub files: Option<BTreeMap<String, String>>,
}

fn default_chart_version() -> String {
    "0.1.0".to_string()
}

/// 校验 Chart 名称与文件列表（禁止路径穿越、空内容，且必须包含 Chart.yaml）
pub fn validate_helm_chart_input(name: &str, files: &BTreeMap<String, String>) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("name is required".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("name may only contain ASCII letters, digits, '-', '_', '.'".to_string());
    }
    if files.is_empty() {
        return Err("files must not be empty".to_string());
    }
    let mut has_chart_yaml = false;
    for (path, content) in files {
        let p = path.trim();
        if p.is_empty() {
            return Err("file path must not be empty".to_string());
        }
        if p.starts_with('/') || p.starts_with('\\') || p.contains('\\') || p.contains(':') {
            return Err(format!("invalid relative file path '{}'", p));
        }
        if p.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
            return Err(format!("path traversal is not allowed in '{}'", p));
        }
        if p == "Chart.yaml" {
            has_chart_yaml = true;
            if content.trim().is_empty() {
                return Err("Chart.yaml must not be empty".to_string());
            }
        }
    }
    if !has_chart_yaml {
        return Err("Chart.yaml is required in Helm chart files".to_string());
    }
    Ok(())
}

fn parse_files_json(value: serde_json::Value) -> BTreeMap<String, String> {
    serde_json::from_value(value).unwrap_or_default()
}

/// GET /api/helm-charts
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<Vec<HelmChartResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "template.read")?;
    let rows = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            String,
            String,
            serde_json::Value,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        "SELECT id, name, version, description, files, created_at, updated_at \
         FROM helm_charts ORDER BY updated_at DESC",
    )
    .fetch_all(&state.db)
    .await?;

    let items = rows
        .into_iter()
        .map(
            |(id, name, version, description, files, created_at, updated_at)| HelmChartResponse {
                id,
                name,
                version,
                description,
                files: parse_files_json(files),
                created_at,
                updated_at,
            },
        )
        .collect();

    Ok(Json(items))
}

/// GET /api/helm-charts/:id
pub async fn get(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<HelmChartResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "template.read")?;
    let row = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            String,
            String,
            serde_json::Value,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        "SELECT id, name, version, description, files, created_at, updated_at \
         FROM helm_charts WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;

    let Some((id, name, version, description, files, created_at, updated_at)) = row else {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "helm chart {} not found",
            id
        )));
    };

    Ok(Json(HelmChartResponse {
        id,
        name,
        version,
        description,
        files: parse_files_json(files),
        created_at,
        updated_at,
    }))
}

/// POST /api/helm-charts
pub async fn create(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateHelmChartRequest>,
) -> AppResult<(StatusCode, Json<HelmChartResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "template.manage")?;
    validate_helm_chart_input(&req.name, &req.files)
        .map_err(sunmao_shared::AppError::Validation)?;

    let name = req.name.trim().to_string();
    let version = if req.version.trim().is_empty() {
        default_chart_version()
    } else {
        req.version.trim().to_string()
    };
    let files_json = serde_json::to_value(&req.files)
        .map_err(|e| sunmao_shared::AppError::Internal(format!("serialize files error: {}", e)))?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());

    let mut tx = state.db.begin().await?;
    let row = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            String,
            String,
            serde_json::Value,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        "INSERT INTO helm_charts (name, version, description, files) \
         VALUES ($1, $2, $3, $4) \
         RETURNING id, name, version, description, files, created_at, updated_at",
    )
    .bind(&name)
    .bind(&version)
    .bind(&req.description)
    .bind(&files_json)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!(
                    "helm chart '{}' already exists",
                    name
                ));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    sqlx::query(
        "INSERT INTO helm_chart_versions (chart_id, version, files, changelog, created_by) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(row.0)
    .bind(&row.2)
    .bind(&files_json)
    .bind("Initial version")
    .bind(&username)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let chart = HelmChartResponse {
        id: row.0,
        name: row.1,
        version: row.2,
        description: row.3,
        files: parse_files_json(row.4),
        created_at: row.5,
        updated_at: row.6,
    };

    log_audit(
        &state,
        "create_helm_chart",
        "helm_chart",
        Some(&chart.id.to_string()),
        &username,
    )
    .await;

    Ok((StatusCode::CREATED, Json(chart)))
}

/// PUT /api/helm-charts/:id
pub async fn update(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<UpdateHelmChartRequest>,
) -> AppResult<Json<HelmChartResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "template.manage")?;
    let existing = sqlx::query_as::<_, (String, String, String, serde_json::Value)>(
        "SELECT name, version, description, files FROM helm_charts WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;

    let Some((name, old_version, old_desc, old_files_json)) = existing else {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "helm chart {} not found",
            id
        )));
    };

    let new_version = req
        .version
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or(old_version);
    let new_desc = req.description.unwrap_or(old_desc);
    let new_files = match req.files {
        Some(files) => {
            validate_helm_chart_input(&name, &files)
                .map_err(sunmao_shared::AppError::Validation)?;
            files
        }
        None => parse_files_json(old_files_json),
    };
    let new_files_json = serde_json::to_value(&new_files)
        .map_err(|e| sunmao_shared::AppError::Internal(format!("serialize files error: {}", e)))?;

    let row = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            String,
            String,
            serde_json::Value,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        "UPDATE helm_charts SET version = $2, description = $3, files = $4, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, name, version, description, files, created_at, updated_at",
    )
    .bind(id)
    .bind(&new_version)
    .bind(&new_desc)
    .bind(&new_files_json)
    .fetch_one(&state.db)
    .await?;

    let chart = HelmChartResponse {
        id: row.0,
        name: row.1,
        version: row.2,
        description: row.3,
        files: parse_files_json(row.4),
        created_at: row.5,
        updated_at: row.6,
    };

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "update_helm_chart",
        "helm_chart",
        Some(&chart.id.to_string()),
        &username,
    )
    .await;

    Ok(Json(chart))
}

/// DELETE /api/helm-charts/:id
pub async fn remove(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
) -> AppResult<StatusCode> {
    require_global(auth.as_ref().map(|e| &e.0), "template.manage")?;
    let result = sqlx::query("DELETE FROM helm_charts WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;

    if result.rows_affected() == 0 {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "helm chart {} not found",
            id
        )));
    }

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "delete_helm_chart",
        "helm_chart",
        Some(&id.to_string()),
        &username,
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

/// GET /api/helm-charts/:id/versions
pub async fn list_versions(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Vec<HelmChartVersionResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "template.read")?;
    let active_version: Option<String> =
        sqlx::query_scalar("SELECT version FROM helm_charts WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(active_version) = active_version else {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "helm chart {} not found",
            id
        )));
    };

    let rows: Vec<(
        Uuid,
        Uuid,
        String,
        serde_json::Value,
        String,
        String,
        chrono::DateTime<chrono::Utc>,
    )> = sqlx::query_as(
        "SELECT id, chart_id, version, files, changelog, created_by, created_at \
         FROM helm_chart_versions WHERE chart_id = $1 ORDER BY created_at DESC",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await?;

    let items = rows
        .into_iter()
        .map(
            |(vid, chart_id, version, files, changelog, created_by, created_at)| {
                let is_active = version == active_version;
                HelmChartVersionResponse {
                    id: vid,
                    chart_id,
                    version,
                    files: parse_files_json(files),
                    changelog,
                    created_by,
                    created_at,
                    is_active,
                }
            },
        )
        .collect();
    Ok(Json(items))
}

/// GET /api/helm-charts/:id/versions/:version
pub async fn get_version(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path((id, version)): Path<(Uuid, String)>,
) -> AppResult<Json<HelmChartVersionResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "template.read")?;
    let active_version: Option<String> =
        sqlx::query_scalar("SELECT version FROM helm_charts WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(active_version) = active_version else {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "helm chart {} not found",
            id
        )));
    };

    let row: Option<(
        Uuid,
        Uuid,
        String,
        serde_json::Value,
        String,
        String,
        chrono::DateTime<chrono::Utc>,
    )> = sqlx::query_as(
        "SELECT id, chart_id, version, files, changelog, created_by, created_at \
         FROM helm_chart_versions WHERE chart_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(version.trim())
    .fetch_optional(&state.db)
    .await?;

    let Some((vid, chart_id, ver, files, changelog, created_by, created_at)) = row else {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "helm chart {} version '{}' not found",
            id, version
        )));
    };

    Ok(Json(HelmChartVersionResponse {
        id: vid,
        chart_id,
        is_active: ver == active_version,
        version: ver,
        files: parse_files_json(files),
        changelog,
        created_by,
        created_at,
    }))
}

/// POST /api/helm-charts/:id/versions
pub async fn publish_version(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<CreateHelmChartVersionRequest>,
) -> AppResult<(StatusCode, Json<HelmChartVersionResponse>)> {
    require_global(auth.as_ref().map(|e| &e.0), "template.manage")?;
    let version = req.version.trim().to_string();
    if version.is_empty() {
        return Err(sunmao_shared::AppError::Validation("version is required".into()));
    }

    let name: Option<String> =
        sqlx::query_scalar("SELECT name FROM helm_charts WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(name) = name else {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "helm chart {} not found",
            id
        )));
    };

    validate_helm_chart_input(&name, &req.files).map_err(sunmao_shared::AppError::Validation)?;
    let files_json = serde_json::to_value(&req.files)
        .map_err(|e| sunmao_shared::AppError::Internal(format!("serialize files error: {e}")))?;
    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());

    let mut tx = state.db.begin().await?;
    let row: (
        Uuid,
        Uuid,
        String,
        serde_json::Value,
        String,
        String,
        chrono::DateTime<chrono::Utc>,
    ) = sqlx::query_as(
        "INSERT INTO helm_chart_versions (chart_id, version, files, changelog, created_by) \
         VALUES ($1, $2, $3, $4, $5) \
         RETURNING id, chart_id, version, files, changelog, created_by, created_at",
    )
    .bind(id)
    .bind(&version)
    .bind(&files_json)
    .bind(req.changelog.trim())
    .bind(&username)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if let Some(db_err) = e.as_database_error() {
            if db_err.code().as_deref() == Some("23505") {
                return sunmao_shared::AppError::Conflict(format!(
                    "helm chart version '{}' already exists",
                    version
                ));
            }
        }
        sunmao_shared::AppError::from(e)
    })?;

    if req.activate {
        sqlx::query("UPDATE helm_charts SET version = $2, files = $3, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(&version)
            .bind(&files_json)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;

    log_audit(
        &state,
        "publish_helm_chart_version",
        "helm_chart",
        Some(&id.to_string()),
        &username,
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(HelmChartVersionResponse {
            id: row.0,
            chart_id: row.1,
            version: row.2,
            files: parse_files_json(row.3),
            changelog: row.4,
            created_by: row.5,
            created_at: row.6,
            is_active: req.activate,
        }),
    ))
}

/// POST /api/helm-charts/:id/rollback
pub async fn rollback_version(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Path(id): Path<Uuid>,
    claims: Option<Extension<Claims>>,
    Json(req): Json<RollbackHelmChartRequest>,
) -> AppResult<Json<HelmChartResponse>> {
    require_global(auth.as_ref().map(|e| &e.0), "template.manage")?;
    let target_ver = req.version.trim();
    if target_ver.is_empty() {
        return Err(sunmao_shared::AppError::Validation("version is required".into()));
    }

    let snap: Option<(serde_json::Value,)> = sqlx::query_as(
        "SELECT files FROM helm_chart_versions WHERE chart_id = $1 AND version = $2",
    )
    .bind(id)
    .bind(target_ver)
    .fetch_optional(&state.db)
    .await?;
    let Some((files_json,)) = snap else {
        return Err(sunmao_shared::AppError::NotFound(format!(
            "helm chart {} version '{}' not found",
            id, target_ver
        )));
    };

    let row = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            String,
            String,
            serde_json::Value,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        "UPDATE helm_charts SET version = $2, files = $3, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, name, version, description, files, created_at, updated_at",
    )
    .bind(id)
    .bind(target_ver)
    .bind(&files_json)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| sunmao_shared::AppError::NotFound(format!("helm chart {} not found", id)))?;

    let username = claims
        .as_ref()
        .map(|c| c.sub.clone())
        .unwrap_or_else(|| "system".to_string());
    log_audit(
        &state,
        "rollback_helm_chart_version",
        "helm_chart",
        Some(&id.to_string()),
        &username,
    )
    .await;

    Ok(Json(HelmChartResponse {
        id: row.0,
        name: row.1,
        version: row.2,
        description: row.3,
        files: parse_files_json(row.4),
        created_at: row.5,
        updated_at: row.6,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_helm_chart_input() {
        let mut files = BTreeMap::new();
        files.insert("Chart.yaml".to_string(), "apiVersion: v2\nname: demo\nversion: 0.1.0\n".to_string());
        files.insert("values.yaml".to_string(), "replicaCount: 1\n".to_string());
        files.insert("templates/deployment.yaml".to_string(), "kind: Deployment\n".to_string());
        assert!(validate_helm_chart_input("demo-chart", &files).is_ok());

        // 禁止路径穿越
        let mut bad = files.clone();
        bad.insert("../evil.yaml".to_string(), "bad".to_string());
        assert!(validate_helm_chart_input("demo-chart", &bad).is_err());

        // 缺少 Chart.yaml 应拒绝
        let mut no_chart = BTreeMap::new();
        no_chart.insert("values.yaml".to_string(), "a: 1\n".to_string());
        assert!(validate_helm_chart_input("demo-chart", &no_chart).is_err());
    }
}
