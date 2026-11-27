//! JWT 认证中间件
//!
//! 从 Authorization: Bearer <token> 提取并验证 JWT。
//! Header 缺失时回退从 URL query 参数 `token` 提取（供 EventSource 等无法设置请求头的客户端使用）。
//! 当 auth.enabled = false 时跳过验证（开发模式）。

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use jsonwebtoken::{decode, DecodingKey, Validation, Algorithm};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::app_state::AppState;

/// JWT Claims
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    /// 用户标识
    pub sub: String,
    /// 过期时间 (Unix timestamp)
    pub exp: usize,
    /// 签发时间 (Unix timestamp)
    pub iat: usize,
}

/// 认证中间件
///
/// 验证请求中的 JWT token，失败返回 401。
/// 当配置 `auth.enabled = false` 时直接放行。
pub async fn auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    let cfg = state.current_config();
    // 认证未启用时直接放行
    if !cfg.auth.enabled {
        return Ok(next.run(req).await);
    }

    let jwt_secret = &cfg.auth.jwt_secret;

    // 提取 Authorization header，缺失时回退到 query 参数 token（EventSource 无法设置请求头）
    let auth_header = req
        .headers()
        .get("Authorization")
        .and_then(|v| v.to_str().ok());

    let token = match auth_header {
        Some(header) if header.starts_with("Bearer ") => header[7..].to_string(),
        _ => match extract_query_token(req.uri().query()) {
            Some(token) => token,
            None => {
                return Err(unauthorized_response("Missing or invalid Authorization header"));
            }
        },
    };

    // 验证 JWT
    let validation = Validation::new(Algorithm::HS256);
    match decode::<Claims>(
        &token,
        &DecodingKey::from_secret(jwt_secret.as_bytes()),
        &validation,
    ) {
        Ok(token_data) => {
            // 将 claims 注入 request extensions 供 handler 使用
            let mut req = req;
            req.extensions_mut().insert(token_data.claims);
            Ok(next.run(req).await)
        }
        Err(e) => {
            tracing::debug!(error = %e, "JWT validation failed");
            Err(unauthorized_response("Invalid or expired token"))
        }
    }
}

/// 从 URL query 串中提取 token 参数
///
/// 仅作为 Authorization header 的回退路径，主要服务 SSE 日志流。
fn extract_query_token(query: Option<&str>) -> Option<String> {
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("token="))
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string())
}

/// 生成 401 响应
fn unauthorized_response(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": {
                "type": "unauthorized",
                "message": message,
            }
        })),
    )
        .into_response()
}

/// 生成 JWT token（用于登录端点）
#[allow(dead_code)]
pub fn generate_token(
    sub: &str,
    secret: &str,
    expiry_secs: u64,
) -> Result<String, jsonwebtoken::errors::Error> {
    use jsonwebtoken::{encode, EncodingKey, Header};

    let now = chrono::Utc::now();
    let claims = Claims {
        sub: sub.to_string(),
        iat: now.timestamp() as usize,
        exp: (now + chrono::Duration::seconds(expiry_secs as i64)).timestamp() as usize,
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
}
