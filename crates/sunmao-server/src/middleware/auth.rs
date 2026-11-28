//! JWT 认证中间件与密码哈希工具
//!
//! 从 Authorization: Bearer <token> 提取并验证 JWT，
//! 并核对数据库用户启用状态与 token_version（禁号/改密/改权后立即失效旧 Token）。

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::app_state::AppState;

/// JWT Claims
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    /// 用户标识（username）
    pub sub: String,
    /// 过期时间 (Unix timestamp)
    pub exp: usize,
    /// 签发时间 (Unix timestamp)
    pub iat: usize,
    /// 用户 ID
    #[serde(default)]
    pub uid: Option<Uuid>,
    /// 是否超级管理员
    #[serde(default)]
    pub is_admin: bool,
    /// 令牌版本号（改密/禁号/改权递增）
    #[serde(default)]
    pub ver: i32,
}

/// 请求上下文中的已认证用户
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: String,
    pub is_admin: bool,
    pub global_permissions: Vec<String>,
    pub token_version: i32,
}

/// 使用 Argon2id 生成密码哈希
pub fn hash_password(plain: &str) -> Result<String, String> {
    use argon2::password_hash::{rand_core::OsRng, PasswordHasher, SaltString};

    let salt = SaltString::generate(&mut OsRng);
    argon2::Argon2::default()
        .hash_password(plain.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("Failed to hash password: {e}"))
}

/// 验证明文密码与 Argon2id 哈希是否匹配
pub fn verify_password(plain: &str, hash: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};

    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    argon2::Argon2::default()
        .verify_password(plain.as_bytes(), &parsed)
        .is_ok()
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
    if !cfg.auth.enabled {
        return Ok(next.run(req).await);
    }

    let jwt_secret = &cfg.auth.jwt_secret;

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

    let validation = Validation::new(Algorithm::HS256);
    let token_data = match decode::<Claims>(
        &token,
        &DecodingKey::from_secret(jwt_secret.as_bytes()),
        &validation,
    ) {
        Ok(data) => data,
        Err(e) => {
            tracing::debug!(error = %e, "JWT validation failed");
            return Err(unauthorized_response("Invalid or expired token"));
        }
    };

    let claims = token_data.claims;
    let user_row = if let Some(uid) = claims.uid {
        sqlx::query_as::<_, (Uuid, String, String, String, bool, Vec<String>, bool, i32)>(
            "SELECT id, username, display_name, email, is_admin, global_permissions, is_active, token_version \
             FROM users WHERE id = $1",
        )
        .bind(uid)
        .fetch_optional(&state.db)
        .await
    } else {
        sqlx::query_as::<_, (Uuid, String, String, String, bool, Vec<String>, bool, i32)>(
            "SELECT id, username, display_name, email, is_admin, global_permissions, is_active, token_version \
             FROM users WHERE username = $1",
        )
        .bind(&claims.sub)
        .fetch_optional(&state.db)
        .await
    };

    let row = match user_row {
        Ok(Some(row)) => row,
        Ok(None) => return Err(unauthorized_response("User no longer exists")),
        Err(e) => {
            tracing::error!(error = %e, "Failed to verify user session");
            return Err(unauthorized_response("Session verification failed"));
        }
    };

    let (id, username, display_name, email, is_admin, global_permissions, is_active, token_version) = row;
    if !is_active {
        return Err(unauthorized_response("User account is disabled"));
    }
    if claims.uid.is_some() && token_version != claims.ver {
        return Err(unauthorized_response("Session has been invalidated, please log in again"));
    }

    let auth_user = AuthUser {
        id,
        username,
        display_name,
        email,
        is_admin,
        global_permissions,
        token_version,
    };

    let mut req = req;
    req.extensions_mut().insert(claims);
    req.extensions_mut().insert(auth_user);
    Ok(next.run(req).await)
}

/// 从 URL query 串中提取 token 参数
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

/// 生成带用户与版本信息的 JWT token
pub fn generate_user_token(
    sub: &str,
    uid: Option<Uuid>,
    is_admin: bool,
    ver: i32,
    secret: &str,
    expiry_secs: u64,
) -> Result<String, jsonwebtoken::errors::Error> {
    use jsonwebtoken::{encode, EncodingKey, Header};

    let now = chrono::Utc::now();
    let claims = Claims {
        sub: sub.to_string(),
        iat: now.timestamp() as usize,
        exp: (now + chrono::Duration::seconds(expiry_secs as i64)).timestamp() as usize,
        uid,
        is_admin,
        ver,
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
}

/// 兼容旧签名生成 JWT token
#[allow(dead_code)]
pub fn generate_token(
    sub: &str,
    secret: &str,
    expiry_secs: u64,
) -> Result<String, jsonwebtoken::errors::Error> {
    generate_user_token(sub, None, true, 1, secret, expiry_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_argon2_hash_and_verify() {
        let hash = hash_password("s3cret-pass!").expect("hash should succeed");
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("s3cret-pass!", &hash));
        assert!(!verify_password("wrong-pass", &hash));
        assert!(!verify_password("s3cret-pass!", "not-a-valid-phc"));
    }
}
