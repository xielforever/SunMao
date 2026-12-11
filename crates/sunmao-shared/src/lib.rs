//! SunMao Shared - 共享类型、配置和错误定义
//!
//! 本 crate 包含所有其他 crate 共享的类型定义：
//! - 应用配置 (config)
//! - 统一错误类型 (error)
//! - 数据库模型 (models)
//! - Pipeline YAML 类型 (pipeline)
//! - API DTO (dto)

pub mod config;
pub mod credential_types;
pub mod crypto;
pub mod dto;
pub mod error;
pub mod models;
pub mod pipeline;

pub use config::AppConfig;
pub use error::{AppError, AppResult};
pub use pipeline::{PipelineDef, PipelineImageDefaults, PipelineImageSpec};
