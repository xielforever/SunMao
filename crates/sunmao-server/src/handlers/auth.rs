//! 认证端点：本地用户登录、当前会话信息与个人改密

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_state::AppState;
use crate::middleware::audit::{extract_client_ip, log_audit, log_audit_full};
use crate::middleware::auth::{generate_user_token, hash_password, verify_password, AuthUser};
use sunmao_shared::dto::{ChangePasswordRequest, CurrentUserResponse, GLOBAL_PERMISSIONS};
use sunmao_shared::error::{AppError, AppResult};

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
    pub display_name: String,
    pub is_admin: bool,
    pub global_permissions: Vec<String>,
}

/// POST /api/auth/login
///
/// 验证本地用户账号（Argon2id），返回携带 uid/is_admin/ver 的 JWT token。
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LoginRequest>,
) -> AppResult<(StatusCode, Json<LoginResponse>)> {
    let cfg = state.current_config();
    let auth_config = &cfg.auth;
    let client_ip = extract_client_ip(&headers);
    let username = req.username.trim();
    if username.is_empty() || req.password.is_empty() {
        log_audit_full(
            &state,
            "login_failed",
            "auth",
            None,
            if username.is_empty() { "anonymous" } else { username },
            &client_ip,
            serde_json::json!({ "reason": "empty_credentials" }),
        )
        .await;
        return Err(AppError::Unauthorized("Invalid username or password".into()));
    }

    let row = sqlx::query_as::<_, (Uuid, String, String, String, bool, Vec<String>, bool, i32)>(
        "SELECT id, username, display_name, password_hash, is_admin, global_permissions, is_active, token_version \
         FROM users WHERE username = $1",
    )
    .bind(username)
    .fetch_optional(&state.db)
    .await?;

    let Some((id, uname, display_name, password_hash, is_admin, global_permissions, is_active, token_version)) = row else {
        // 避免用户名枚举：执行一次虚拟校验保持近似耗时
        let _ = verify_password(&req.password, "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        log_audit_full(
            &state,
            "login_failed",
            "auth",
            None,
            username,
            &client_ip,
            serde_json::json!({ "reason": "user_not_found" }),
        )
        .await;
        return Err(AppError::Unauthorized("Invalid username or password".into()));
    };

    if !verify_password(&req.password, &password_hash) {
        log_audit_full(
            &state,
            "login_failed",
            "auth",
            Some(&id.to_string()),
            &uname,
            &client_ip,
            serde_json::json!({ "reason": "bad_password" }),
        )
        .await;
        return Err(AppError::Unauthorized("Invalid username or password".into()));
    }
    if !is_active {
        log_audit_full(
            &state,
            "login_failed",
            "auth",
            Some(&id.to_string()),
            &uname,
            &client_ip,
            serde_json::json!({ "reason": "disabled" }),
        )
        .await;
        return Err(AppError::Forbidden("User account is disabled".into()));
    }

    let _ = sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await;

    let token = generate_user_token(
        &uname,
        Some(id),
        is_admin,
        token_version,
        &auth_config.jwt_secret,
        auth_config.token_expiry_secs,
    )
    .map_err(|e| AppError::Internal(format!("Failed to generate token: {e}")))?;

    log_audit_full(
        &state,
        "login_success",
        "auth",
        Some(&id.to_string()),
        &uname,
        &client_ip,
        serde_json::json!({ "user_id": id }),
    )
    .await;

    Ok((
        StatusCode::OK,
        Json(LoginResponse {
            token,
            expires_in: auth_config.token_expiry_secs,
            username: uname,
            display_name,
            is_admin,
            global_permissions,
        }),
    ))
}

/// GET /api/auth/me
pub async fn me(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
) -> AppResult<Json<CurrentUserResponse>> {
    let cfg = state.current_config();
    if let Some(Extension(user)) = auth {
        return Ok(Json(CurrentUserResponse {
            id: Some(user.id),
            username: user.username,
            display_name: user.display_name,
            email: user.email,
            is_admin: user.is_admin,
            global_permissions: user.global_permissions,
            auth_enabled: cfg.auth.enabled,
        }));
    }

    Ok(Json(CurrentUserResponse {
        id: None,
        username: cfg.auth.admin_username.clone(),
        display_name: "开发模式管理员".to_string(),
        email: String::new(),
        is_admin: true,
        global_permissions: GLOBAL_PERMISSIONS.iter().map(|s| (*s).to_string()).collect(),
        auth_enabled: cfg.auth.enabled,
    }))
}

/// POST /api/auth/change-password
pub async fn change_password(
    State(state): State<AppState>,
    auth: Option<Extension<AuthUser>>,
    Json(req): Json<ChangePasswordRequest>,
) -> AppResult<Json<LoginResponse>> {
    let Some(Extension(user)) = auth else {
        return Err(AppError::Validation("auth is disabled in development mode".into()));
    };
    if req.new_password.len() < 6 {
        return Err(AppError::Validation(
            "new password must be at least 6 characters".into(),
        ));
    }

    let current_hash: Option<String> =
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
            .bind(user.id)
            .fetch_optional(&state.db)
            .await?;
    let Some(hash) = current_hash else {
        return Err(AppError::NotFound("user not found".into()));
    };

    if !verify_password(&req.old_password, &hash) {
        return Err(AppError::Validation("原密码不正确".into()));
    }

    let new_hash = hash_password(&req.new_password).map_err(AppError::Internal)?;
    let (new_ver,): (i32,) = sqlx::query_as(
        "UPDATE users SET password_hash = $2, token_version = token_version + 1, updated_at = now() \
         WHERE id = $1 RETURNING token_version",
    )
    .bind(user.id)
    .bind(&new_hash)
    .fetch_one(&state.db)
    .await?;

    log_audit(
        &state,
        "change_password",
        "user",
        Some(&user.id.to_string()),
        &user.username,
    )
    .await;

    let cfg = state.current_config();
    let token = generate_user_token(
        &user.username,
        Some(user.id),
        user.is_admin,
        new_ver,
        &cfg.auth.jwt_secret,
        cfg.auth.token_expiry_secs,
    )
    .map_err(|e| AppError::Internal(format!("Failed to generate token: {e}")))?;

    Ok(Json(LoginResponse {
        token,
        expires_in: cfg.auth.token_expiry_secs,
        username: user.username,
        display_name: user.display_name,
        is_admin: user.is_admin,
        global_permissions: user.global_permissions,
    }))
}
