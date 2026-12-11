//! SunMao Engine - Pipeline 执行引擎
//!
//! 本 crate 负责 Pipeline 的实际执行：
//! - 解析 Pipeline YAML 定义
//! - 按顺序执行各个步骤
//! - 管理构建日志采集
//! - 与 Docker/K8s 交互执行容器化构建
//!
//! 本 crate 不依赖 HTTP 框架，纯粹的业务逻辑层。

pub mod clients;
pub mod dsl;
pub mod event;
pub mod log_capture;
pub mod runner;
pub mod steps;
pub mod workspace;

/// 引擎版本信息
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn test_version() {
        assert!(!super::VERSION.is_empty());
    }
}
