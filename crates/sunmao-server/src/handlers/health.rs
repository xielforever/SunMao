//! 健康检查端点

use axum::Json;
use serde_json::{json, Value};

/// GET /healthz
///
/// 返回服务健康状态，用于 K8s liveness/readiness 探针。
pub async fn check() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "sunmao-server",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}
