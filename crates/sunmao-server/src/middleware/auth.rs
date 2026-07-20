//! JWT 认证中间件
//!
//! 从 Authorization: Bearer <token> 提取并验证 JWT。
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
    // 认证未启用时直接放行
    if !state.config.auth.enabled {
        return Ok(next.run(req).await);
    }

    let jwt_secret = &state.config.auth.jwt_secret;

    // 提取 Authorization header
    let auth_header = req
        .headers()
        .get("Authorization")
        .and_then(|v| v.to_str().ok());

    let token = match auth_header {
        Some(header) if header.starts_with("Bearer ") => &header[7..],
        _ => {
            return Err(unauthorized_response("Missing or invalid Authorization header"));
        }
    };

    // 验证 JWT
    let validation = Validation::new(Algorithm::HS256);
    match decode::<Claims>(
        token,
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
