//! 审计日志查询与导出 API

use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::auth::AuthUser;
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{AuditLogQuery, ListResponse};
use sunmao_shared::error::{AppError, AppResult};

#[derive(Debug, Serialize)]
pub struct AuditLogResponse {
    pub id: Uuid,
    pub action: String,
    pub resource: String,
    pub resource_id: Option<String>,
    pub username: String,
    pub client_ip: String,
    pub detail: serde_json::Value,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Deserialize)]
pub struct AuditExportQuery {
    #[serde(default = "default_export_format")]
    pub format: String,
    pub username: Option<String>,
    pub action: Option<String>,
    pub resource: Option<String>,
}

fn default_export_format() -> String {
    "csv".to_string()
}

fn push_audit_filters(
    qb: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>,
    username: Option<&str>,
    action: Option<&str>,
    resource: Option<&str>,
) {
    let mut has_where = false;
    let mut push_cond = |qb: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>, clause: &str| {
        if !has_where {
            qb.push(" WHERE ");
            has_where = true;
        } else {
            qb.push(" AND ");
        }
        qb.push(clause);
    };

    if let Some(u) = username.map(str::trim).filter(|s| !s.is_empty()) {
        push_cond(qb, "username = ");
        qb.push_bind(u.to_string());
    }
    if let Some(a) = action.map(str::trim).filter(|s| !s.is_empty()) {
        push_cond(qb, "action = ");
        qb.push_bind(a.to_string());
    }
    if let Some(r) = resource.map(str::trim).filter(|s| !s.is_empty()) {
        push_cond(qb, "resource = ");
        qb.push_bind(r.to_string());
    }
}

/// GET /api/audit-logs
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<AuditLogQuery>,
) -> AppResult<Json<ListResponse<AuditLogResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "audit.read")?;

    let mut count_qb = sqlx::QueryBuilder::new("SELECT COUNT(*) FROM audit_logs");
    push_audit_filters(
        &mut count_qb,
        query.username.as_deref(),
        query.action.as_deref(),
        query.resource.as_deref(),
    );
    let (total,): (i64,) = count_qb.build_query_as().fetch_one(&state.db).await?;

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT id, action, resource, resource_id, username, client_ip, detail, created_at FROM audit_logs",
    );
    push_audit_filters(
        &mut qb,
        query.username.as_deref(),
        query.action.as_deref(),
        query.resource.as_deref(),
    );
    qb.push(" ORDER BY created_at DESC LIMIT ");
    qb.push_bind(query.limit());
    qb.push(" OFFSET ");
    qb.push_bind(query.offset());

    let rows = qb
        .build_query_as::<(
            Uuid,
            String,
            String,
            Option<String>,
            String,
            String,
            serde_json::Value,
            chrono::DateTime<chrono::Utc>,
        )>()
        .fetch_all(&state.db)
        .await?;

    let items = rows
        .into_iter()
        .map(
            |(id, action, resource, resource_id, username, client_ip, detail, created_at)| {
                AuditLogResponse {
                    id,
                    action,
                    resource,
                    resource_id,
                    username,
                    client_ip,
                    detail,
                    created_at,
                }
            },
        )
        .collect();

    Ok(Json(ListResponse {
        items,
        total,
        page: query.page,
        page_size: query.limit(),
    }))
}

/// GET /api/audit-logs/export?format=csv|json
pub async fn export(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<AuditExportQuery>,
) -> AppResult<Response> {
    require_global(auth.as_ref().map(|e| &e.0), "audit.read")?;

    let fmt = query.format.trim().to_ascii_lowercase();
    if fmt != "csv" && fmt != "json" {
        return Err(AppError::Validation("format must be csv or json".into()));
    }

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT id, action, resource, resource_id, username, client_ip, detail, created_at FROM audit_logs",
    );
    push_audit_filters(
        &mut qb,
        query.username.as_deref(),
        query.action.as_deref(),
        query.resource.as_deref(),
    );
    qb.push(" ORDER BY created_at DESC LIMIT 5000");

    let rows = qb
        .build_query_as::<(
            Uuid,
            String,
            String,
            Option<String>,
            String,
            String,
            serde_json::Value,
            chrono::DateTime<chrono::Utc>,
        )>()
        .fetch_all(&state.db)
        .await?;

    let items: Vec<AuditLogResponse> = rows
        .into_iter()
        .map(
            |(id, action, resource, resource_id, username, client_ip, detail, created_at)| {
                AuditLogResponse {
                    id,
                    action,
                    resource,
                    resource_id,
                    username,
                    client_ip,
                    detail,
                    created_at,
                }
            },
        )
        .collect();

    if fmt == "json" {
        let body = serde_json::to_string_pretty(&items)
            .map_err(|e| AppError::Internal(format!("JSON serialize failed: {e}")))?;
        return Ok((
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"audit-logs.json\"",
                ),
            ],
            body,
        )
            .into_response());
    }

    let csv_body = render_audit_csv(&items);
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"audit-logs.csv\"",
            ),
        ],
        csv_body,
    )
        .into_response())
}

pub fn escape_csv_cell(val: &str) -> String {
    if val.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", val.replace('"', "\"\""))
    } else {
        val.to_string()
    }
}

pub fn render_audit_csv(items: &[AuditLogResponse]) -> String {
    let mut out = String::from("id,created_at,username,client_ip,action,resource,resource_id,detail\n");
    for item in items {
        let row = [
            escape_csv_cell(&item.id.to_string()),
            escape_csv_cell(&item.created_at.to_rfc3339()),
            escape_csv_cell(&item.username),
            escape_csv_cell(&item.client_ip),
            escape_csv_cell(&item.action),
            escape_csv_cell(&item.resource),
            escape_csv_cell(item.resource_id.as_deref().unwrap_or("")),
            escape_csv_cell(&item.detail.to_string()),
        ]
        .join(",");
        out.push_str(&row);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_audit_csv_escapes_commas_and_quotes() {
        let item = AuditLogResponse {
            id: Uuid::nil(),
            action: "login_failed".into(),
            resource: "auth".into(),
            resource_id: None,
            username: "alice,bob".into(),
            client_ip: "10.0.0.1".into(),
            detail: serde_json::json!({ "reason": "bad \"pwd\"" }),
            created_at: chrono::DateTime::parse_from_rfc3339("2026-11-30T00:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc),
        };
        let csv = render_audit_csv(&[item]);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("id,created_at,username,client_ip"));
        assert!(lines[1].contains("\"alice,bob\""));
        assert!(lines[1].contains("10.0.0.1"));
        assert!(lines[1].contains("\"{\"\"reason\"\":\"\"bad \\\"\"pwd\\\"\"\"\"}\""));
    }
}
