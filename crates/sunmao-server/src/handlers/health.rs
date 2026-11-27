//! 健康检查端点

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::{json, Value};

use crate::app_state::AppState;

/// GET /healthz
///
/// Liveness 探针：仅检查进程存活，不依赖外部服务。
pub async fn check() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "sunmao-server",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// GET /readyz
///
/// Readiness 探针：检查数据库连接是否可用，并回传 PG 版本与脱敏后的配置状态。
pub async fn ready(State(state): State<AppState>) -> impl IntoResponse {
    let db_ok = sqlx::query("SELECT 1")
        .execute(&state.db)
        .await
        .is_ok();

    let status = if db_ok { "ok" } else { "degraded" };
    let code = if db_ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    let config_status = state.current_config_status();

    (code, Json(json!({
        "status": status,
        "service": "sunmao-server",
        "version": env!("CARGO_PKG_VERSION"),
        "database": if db_ok { "connected" } else { "disconnected" },
        "database_version": state.db_version,
        "config": config_status,
    })))
}
