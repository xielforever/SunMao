//! 审计日志查询 API

use axum::extract::{Query, State};
use axum::{Extension, Json};
use serde::Serialize;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::auth::AuthUser;
use crate::middleware::rbac::require_global;
use sunmao_shared::dto::{AuditLogQuery, ListResponse};
use sunmao_shared::error::AppResult;

#[derive(Debug, Serialize)]
pub struct AuditLogResponse {
    pub id: Uuid,
    pub action: String,
    pub resource: String,
    pub resource_id: Option<String>,
    pub username: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// GET /api/audit-logs
pub async fn list(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Query(query): Query<AuditLogQuery>,
) -> AppResult<Json<ListResponse<AuditLogResponse>>> {
    require_global(auth.as_ref().map(|e| &e.0), "audit.read")?;
    let mut count_qb = sqlx::QueryBuilder::new(
        "SELECT COUNT(*) FROM audit_logs"
    );
    let mut has_where = false;
    let mut add_filter = |qb: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>, clause: String| {
        if !has_where {
            qb.push(" WHERE ");
            has_where = true;
        } else {
            qb.push(" AND ");
        }
        qb.push(clause);
    };

    if let Some(ref username) = query.username {
        add_filter(&mut count_qb, "username = ".to_string());
        count_qb.push_bind(username);
    }
    if let Some(ref action) = query.action {
        add_filter(&mut count_qb, "action = ".to_string());
        count_qb.push_bind(action);
    }
    if let Some(ref resource) = query.resource {
        add_filter(&mut count_qb, "resource = ".to_string());
        count_qb.push_bind(resource);
    }
    let (total,): (i64,) = count_qb.build_query_as().fetch_one(&state.db).await?;

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT id, action, resource, resource_id, username, created_at FROM audit_logs"
    );
    has_where = false;
    let mut add_filter2 = |qb: &mut sqlx::QueryBuilder<'_, sqlx::Postgres>, clause: String| {
        if !has_where {
            qb.push(" WHERE ");
            has_where = true;
        } else {
            qb.push(" AND ");
        }
        qb.push(clause);
    };
    if let Some(ref username) = query.username {
        add_filter2(&mut qb, "username = ".to_string());
        qb.push_bind(username);
    }
    if let Some(ref action) = query.action {
        add_filter2(&mut qb, "action = ".to_string());
        qb.push_bind(action);
    }
    if let Some(ref resource) = query.resource {
        add_filter2(&mut qb, "resource = ".to_string());
        qb.push_bind(resource);
    }
    qb.push(" ORDER BY created_at DESC LIMIT ");
    qb.push_bind(query.limit());
    qb.push(" OFFSET ");
    qb.push_bind(query.offset());

    let rows = qb.build_query_as::<(Uuid, String, String, Option<String>, String, chrono::DateTime<chrono::Utc>)>()
        .fetch_all(&state.db)
        .await?;

    let items = rows.into_iter().map(|(id, action, resource, resource_id, username, created_at)| {
        AuditLogResponse { id, action, resource, resource_id, username, created_at }
    }).collect();

    Ok(Json(ListResponse { items, total, page: query.page, page_size: query.limit() }))
}
