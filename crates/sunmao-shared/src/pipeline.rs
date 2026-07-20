//! Pipeline YAML 类型定义
//!
//! 定义 Pipeline 的 YAML 结构，支持解析和序列化。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Pipeline 定义（YAML 顶层结构）
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PipelineDef {
    /// Pipeline 名称
    pub name: String,
    /// 描述
    #[serde(default)]
    pub description: Option<String>,
    /// 全局环境变量
    #[serde(default)]
    pub env: Option<HashMap<String, String>>,
    /// 步骤列表（顺序执行）
    pub steps: Vec<StepDef>,
}

/// 步骤定义（通过 type 字段区分）
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StepDef {
    /// Git 克隆
    GitClone {
        name: String,
        url: String,
        #[serde(default)]
        branch: Option<String>,
        #[serde(default)]
        credential: Option<String>,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// Kaniko 镜像构建
    KanikoBuild {
        name: String,
        dockerfile: String,
        context: String,
        destination: String,
        credential: String,
        #[serde(default)]
        resources: Option<ResourceDef>,
        #[serde(default)]
        timeout_secs: Option<u64>,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 部署到 K8s
    Deploy {
        name: String,
        namespace: String,
        deployment: String,
        image_overrides: Vec<ImageOverride>,
        #[serde(default)]
        parallel_group: Option<String>,
    },
    /// 健康检查
    HealthCheck {
        name: String,
        namespace: String,
        deployment: String,
        #[serde(default)]
        http_url: Option<String>,
        #[serde(default)]
        timeout_secs: Option<u64>,
        #[serde(default)]
        poll_interval_secs: Option<u64>,
        #[serde(default)]
        parallel_group: Option<String>,
    },
}

/// 资源限制
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ResourceDef {
    #[serde(default = "default_cpu")]
    pub cpu: String,
    #[serde(default = "default_memory")]
    pub memory: String,
}

fn default_cpu() -> String {
    "1".to_string()
}

fn default_memory() -> String {
    "2Gi".to_string()
}

/// 镜像覆盖
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImageOverride {
    pub container: String,
    pub image: String,
}

impl StepDef {
    /// 获取步骤名称
    pub fn name(&self) -> &str {
        match self {
            Self::GitClone { name, .. } => name,
            Self::KanikoBuild { name, .. } => name,
            Self::Deploy { name, .. } => name,
            Self::HealthCheck { name, .. } => name,
        }
    }

    /// 获取步骤类型标识
    pub fn step_type(&self) -> &'static str {
        match self {
            Self::GitClone { .. } => "git_clone",
            Self::KanikoBuild { .. } => "kaniko_build",
            Self::Deploy { .. } => "deploy",
            Self::HealthCheck { .. } => "health_check",
        }
    }

    /// 获取并行组（同组步骤并行执行）
    pub fn parallel_group(&self) -> Option<&str> {
        match self {
            Self::GitClone { parallel_group, .. } => parallel_group.as_deref(),
            Self::KanikoBuild { parallel_group, .. } => parallel_group.as_deref(),
            Self::Deploy { parallel_group, .. } => parallel_group.as_deref(),
            Self::HealthCheck { parallel_group, .. } => parallel_group.as_deref(),
        }
    }
}

impl PipelineDef {
    /// 从 YAML 字符串解析
    pub fn from_yaml(yaml: &str) -> Result<Self, serde_yaml::Error> {
        serde_yaml::from_str(yaml)
    }

    /// 序列化为 YAML 字符串
    pub fn to_yaml(&self) -> Result<String, serde_yaml::Error> {
        serde_yaml::to_string(self)
    }

    /// 从 JSON Value 解析（数据库存储格式）
    pub fn from_json(value: &serde_json::Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value.clone())
    }

    /// 序列化为 JSON Value
    pub fn to_json(&self) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::to_value(self)
    }

    /// 校验 Pipeline 定义
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("pipeline name is required".into());
        }
        if self.steps.is_empty() {
            return Err("pipeline must have at least one step".into());
        }
        // 检查步骤名称唯一性
        let mut names = std::collections::HashSet::new();
        for step in &self.steps {
            if !names.insert(step.name()) {
                return Err(format!("duplicate step name: {}", step.name()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_pipeline_yaml() {
        let yaml = r#"
name: test-pipeline
description: "A test pipeline"
env:
  REGISTRY: swr.cn-north-4.myhuaweicloud.com
steps:
  - type: kaniko_build
    name: build-backend
    dockerfile: docker/Dockerfile.server
    context: .
    destination: ${REGISTRY}/sunmao/server:latest
    credential: swr-auth
    timeout_secs: 600
  - type: deploy
    name: deploy-app
    namespace: sunmao-system
    deployment: sunmao
    image_overrides:
      - container: server
        image: ${REGISTRY}/sunmao/server:latest
  - type: health_check
    name: verify
    namespace: sunmao-system
    deployment: sunmao
    http_url: http://sunmao:8080/healthz
    timeout_secs: 120
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert_eq!(pipeline.name, "test-pipeline");
        assert_eq!(pipeline.steps.len(), 3);
        assert_eq!(pipeline.steps[0].step_type(), "kaniko_build");
        assert_eq!(pipeline.steps[1].step_type(), "deploy");
        assert_eq!(pipeline.steps[2].step_type(), "health_check");
        assert!(pipeline.validate().is_ok());
    }

    #[test]
    fn test_validate_empty_steps() {
        let yaml = r#"
name: empty
steps: []
"#;
        let pipeline = PipelineDef::from_yaml(yaml).unwrap();
        assert!(pipeline.validate().is_err());
    }
}
