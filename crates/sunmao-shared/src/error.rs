//! 统一错误类型模块
//!
//! 定义应用级别的错误类型 `AppError`，实现 Axum 的 `IntoResponse`
//! 以便在 handler 中直接使用 `?` 操作符返回错误。

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use thiserror::Error;

/// 应用统一错误类型
#[derive(Error, Debug)]
pub enum AppError {
    /// 资源未找到
    #[error("Resource not found: {0}")]
    NotFound(String),

    /// 请求参数验证失败
    #[error("Validation error: {0}")]
    Validation(String),

    /// 资源冲突（如名称重复）
    #[error("Conflict: {0}")]
    Conflict(String),

    /// 未授权访问
    #[error("Unauthorized: {0}")]
    Unauthorized(String),

    /// 禁止访问
    #[error("Forbidden: {0}")]
    Forbidden(String),

    /// 数据库错误
    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),

    /// 外部服务错误（Gitee、SWR、K8s 等）
    #[error("External service error: {0}")]
    External(String),

    /// Pipeline 执行错误
    #[error("Pipeline error: {0}")]
    Pipeline(String),

    /// 配置错误
    #[error("Configuration error: {0}")]
    Config(String),

    /// 内部服务器错误
    #[error("Internal error: {0}")]
    Internal(String),
}

impl AppError {
    /// 获取对应的 HTTP 状态码
    pub fn status_code(&self) -> StatusCode {
        match self {
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::Validation(_) => StatusCode::BAD_REQUEST,
            AppError::Conflict(_) => StatusCode::CONFLICT,
            AppError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            AppError::Forbidden(_) => StatusCode::FORBIDDEN,
            AppError::Database(_) => StatusCode::INTERNAL_SERVER_ERROR,
            AppError::External(_) => StatusCode::BAD_GATEWAY,
            AppError::Pipeline(_) => StatusCode::INTERNAL_SERVER_ERROR,
            AppError::Config(_) => StatusCode::INTERNAL_SERVER_ERROR,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// 获取错误类型名称
    pub fn error_type(&self) -> &'static str {
        match self {
            AppError::NotFound(_) => "not_found",
            AppError::Validation(_) => "validation_error",
            AppError::Conflict(_) => "conflict",
            AppError::Unauthorized(_) => "unauthorized",
            AppError::Forbidden(_) => "forbidden",
            AppError::Database(_) => "database_error",
            AppError::External(_) => "external_error",
            AppError::Pipeline(_) => "pipeline_error",
            AppError::Config(_) => "config_error",
            AppError::Internal(_) => "internal_error",
        }
    }

    /// 创建 NotFound 错误
    pub fn not_found(resource: impl Into<String>) -> Self {
        AppError::NotFound(resource.into())
    }

    /// 创建 Validation 错误
    pub fn validation(msg: impl Into<String>) -> Self {
        AppError::Validation(msg.into())
    }

    /// 创建 Conflict 错误
    pub fn conflict(msg: impl Into<String>) -> Self {
        AppError::Conflict(msg.into())
    }

    /// 创建 External 错误
    pub fn external(msg: impl Into<String>) -> Self {
        AppError::External(msg.into())
    }

    /// 创建 Pipeline 错误
    pub fn pipeline(msg: impl Into<String>) -> Self {
        AppError::Pipeline(msg.into())
    }

    /// 创建 Internal 错误
    pub fn internal(msg: impl Into<String>) -> Self {
        AppError::Internal(msg.into())
    }
}

/// 实现 IntoResponse，使 AppError 可以直接作为 Axum handler 的返回值
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status_code();
        let error_type = self.error_type();
        let message = self.to_string();

        // 记录错误日志
        tracing::error!(error_type = error_type, message = %message, "Request error");

        let body = Json(json!({
            "error": {
                "type": error_type,
                "message": message,
            }
        }));

        (status, body).into_response()
    }
}

/// 从 anyhow::Error 转换
impl From<anyhow::Error> for AppError {
    fn from(err: anyhow::Error) -> Self {
        AppError::Internal(err.to_string())
    }
}

/// 从 serde_yaml::Error 转换
impl From<serde_yaml::Error> for AppError {
    fn from(err: serde_yaml::Error) -> Self {
        AppError::Validation(format!("Invalid YAML: {}", err))
    }
}

/// 从 serde_json::Error 转换
impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        AppError::Validation(format!("Invalid JSON: {}", err))
    }
}

/// Handler 结果类型别名
pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_status_codes() {
        assert_eq!(AppError::not_found("test").status_code(), StatusCode::NOT_FOUND);
        assert_eq!(AppError::validation("test").status_code(), StatusCode::BAD_REQUEST);
        assert_eq!(AppError::conflict("test").status_code(), StatusCode::CONFLICT);
        assert_eq!(AppError::external("test").status_code(), StatusCode::BAD_GATEWAY);
    }

    #[test]
    fn test_error_display() {
        let err = AppError::not_found("Project");
        assert_eq!(err.to_string(), "Resource not found: Project");
        assert_eq!(err.error_type(), "not_found");
    }
}
