//! HTTP 请求处理器
//!
//! 每个子模块对应一组相关的 API 端点。

pub mod api_tokens;
pub mod approvals;
pub mod audit_logs;
pub mod auth;
pub mod builds;
pub mod clusters;
pub mod credential_types;
pub mod credentials;
pub mod git_host;
pub mod git_providers;
pub mod health;
pub mod helm_charts;
pub mod hosts;
pub mod logs;
pub mod metrics;
pub mod pipelines;
pub mod project_permissions;
pub mod projects;
pub mod registries;
pub mod registry_probe;
pub mod schedules;
pub mod stats;
pub mod templates;
pub mod toolchain;
pub mod users;
pub mod webhooks;
