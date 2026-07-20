//! 认证端点
//!
//! 提供登录和 Token 刷新功能。

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::app_state::AppState;
use crate::middleware::auth::generate_token;
use sunmao_shared::error::AppResult;

/// 登录请求
#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

/// 登录响应
#[derive(Debug, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub expires_in: u64,
    pub username: String,
}

/// POST /api/auth/login
///
/// 验证管理员账号，返回 JWT token。
pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> AppResult<(StatusCode, Json<LoginResponse>)> {
    let auth_config = &state.config.auth;

    // 验证用户名密码
    if req.username != auth_config.admin_username || req.password != auth_config.admin_password {
        return Err(sunmao_shared::AppError::Unauthorized(
            "Invalid username or password".into(),
        ));
    }

    // 生成 JWT token
    let token = generate_token(&req.username, &auth_config.jwt_secret, auth_config.token_expiry_secs)
        .map_err(|e| sunmao_shared::AppError::Internal(format!("Failed to generate token: {}", e)))?;

    Ok((
        StatusCode::OK,
        Json(LoginResponse {
            token,
            expires_in: auth_config.token_expiry_secs,
            username: req.username,
        }),
    ))
}
