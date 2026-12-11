//! API 集成测试
//!
//! 需要运行中的 PostgreSQL 数据库。
//! 运行方式：DATABASE_URL=postgres://... cargo test -p sunmao-server --test api_tests -- --ignored

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

/// 创建测试应用（连接数据库并运行迁移）
async fn setup_app() -> axum::Router {
    let config = sunmao_shared::AppConfig::load().expect("Failed to load config");

    // 使用测试数据库（通过 DATABASE_URL 环境变量指定）
    let state = sunmao_server::app_state::AppState::new(config)
        .await
        .expect("Failed to create app state");

    sunmao_server::router::create_router(state)
}

/// 辅助：发送 GET 请求
async fn get(app: &axum::Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(uri)
                .header("Content-Type", "application/json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    (status, json)
}

/// 辅助：发送 POST 请求
async fn post(app: &axum::Router, uri: &str, body: &serde_json::Value) -> (StatusCode, serde_json::Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("Content-Type", "application/json")
                .body(Body::from(serde_json::to_string(body).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();

    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    (status, json)
}

/// 辅助：发送 DELETE 请求
async fn delete(app: &axum::Router, uri: &str) -> StatusCode {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    response.status()
}

// ─── 健康检查 ───────────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_healthz() {
    let app = setup_app().await;
    let (status, body) = get(&app, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], "sunmao-server");
}

#[tokio::test]
#[ignore]
async fn test_readyz() {
    let app = setup_app().await;
    let (status, body) = get(&app, "/readyz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["database"], "connected");
}

// ─── 项目 CRUD ──────────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_project_crud() {
    let app = setup_app().await;

    // 创建项目
    let (status, body) = post(
        &app,
        "/api/projects",
        &serde_json::json!({
            "name": format!("test-project-{}", uuid::Uuid::new_v4()),
            "repo_url": "https://gitee.com/test/repo.git",
            "description": "Integration test project"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let project_id = body["id"].as_str().unwrap().to_string();
    assert!(!project_id.is_empty());

    // 获取项目
    let (status, body) = get(&app, &format!("/api/projects/{}", project_id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], project_id);

    // 列表（带分页）
    let (status, body) = get(&app, "/api/projects?page=1&page_size=10").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["total"].as_i64().unwrap() >= 1);
    assert_eq!(body["page"], 1);
    assert_eq!(body["page_size"], 10);

    // 删除项目
    let status = delete(&app, &format!("/api/projects/{}", project_id)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // 确认已删除
    let (status, _) = get(&app, &format!("/api/projects/{}", project_id)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[ignore]
async fn test_project_create_validation() {
    let app = setup_app().await;

    // 空名称应返回 400
    let (status, body) = post(
        &app,
        "/api/projects",
        &serde_json::json!({
            "name": "",
            "repo_url": "https://gitee.com/test/repo.git"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["type"], "validation_error");
}

#[tokio::test]
#[ignore]
async fn test_project_not_found() {
    let app = setup_app().await;
    let (status, body) = get(&app, "/api/projects/00000000-0000-0000-0000-000000000000").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["type"], "not_found");
}

// ─── 凭证管理 ──────────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_credential_crud() {
    let app = setup_app().await;

    // 创建凭证
    let (status, body) = post(
        &app,
        "/api/credentials",
        &serde_json::json!({
            "name": format!("test-cred-{}", uuid::Uuid::new_v4()),
            "cred_type": "registry",
            "data": {
                "registry": "swr.cn-east-2.myhuaweicloud.com",
                "auth_mode": "basic",
                "username": "testuser",
                "password": "testpass"
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cred_id = body["id"].as_str().unwrap().to_string();

    // 响应不应暴露 data 字段
    assert!(body.get("data").is_none());

    // 列表
    let (status, body) = get(&app, "/api/credentials?page=1&page_size=5").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["total"].as_i64().unwrap() >= 1);

    // 删除
    let status = delete(&app, &format!("/api/credentials/{}", cred_id)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

// ─── Pipeline 管理 ──────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_pipeline_create_and_validate() {
    let app = setup_app().await;

    // 先创建项目
    let (_, project) = post(
        &app,
        "/api/projects",
        &serde_json::json!({
            "name": format!("pipeline-test-{}", uuid::Uuid::new_v4()),
            "repo_url": "https://gitee.com/test/repo.git"
        }),
    )
    .await;
    let project_id = project["id"].as_str().unwrap();

    // 创建有效 Pipeline
    let (status, body) = post(
        &app,
        &format!("/api/projects/{}/pipelines", project_id),
        &serde_json::json!({
            "name": "test-pipeline",
            "definition_yaml": "name: test-pipeline\nsteps:\n  - type: health_check\n    name: check\n    namespace: default\n    deployment: test\n    timeout_secs: 60"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["version"], 1);

    // 创建无效 Pipeline（空 steps）应返回 400
    let (status, body) = post(
        &app,
        &format!("/api/projects/{}/pipelines", project_id),
        &serde_json::json!({
            "name": "invalid-pipeline",
            "definition_yaml": "name: invalid\nsteps: []"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"]["message"].as_str().unwrap().contains("at least one step"));
}

// ─── 构建管理 ──────────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_build_trigger_and_list() {
    let app = setup_app().await;

    // 创建项目 + Pipeline
    let (_, project) = post(
        &app,
        "/api/projects",
        &serde_json::json!({
            "name": format!("build-test-{}", uuid::Uuid::new_v4()),
            "repo_url": "https://gitee.com/test/repo.git"
        }),
    )
    .await;
    let project_id = project["id"].as_str().unwrap();

    let (_, pipeline) = post(
        &app,
        &format!("/api/projects/{}/pipelines", project_id),
        &serde_json::json!({
            "name": "build-pipeline",
            "definition_yaml": "name: build-pipeline\nsteps:\n  - type: health_check\n    name: check\n    namespace: default\n    deployment: test"
        }),
    )
    .await;
    let pipeline_id = pipeline["id"].as_str().unwrap();

    // 触发构建
    let (status, body) = post(
        &app,
        &format!("/api/pipelines/{}/trigger", pipeline_id),
        &serde_json::json!({ "branch": "develop" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["number"], 1);
    assert_eq!(body["status"], "pending");
    assert_eq!(body["branch"], "develop");
    let build_id = body["id"].as_str().unwrap().to_string();

    // 再次触发，编号应递增
    let (status, body) = post(
        &app,
        &format!("/api/pipelines/{}/trigger", pipeline_id),
        &serde_json::json!({ "branch": "master" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["number"], 2);

    // 列表（带分页）
    let (status, body) = get(&app, &format!("/api/pipelines/{}/builds?page=1&page_size=10", pipeline_id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 2);
    assert!(body["items"].as_array().unwrap().len() == 2);

    // 管道列表应附带最近一次构建摘要
    let (status, body) = get(&app, &format!("/api/projects/{}/pipelines", project_id)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["items"][0]["last_build"]["number"].as_i64().is_some());
    assert!(body["items"][0]["last_build"]["status"].is_string());

    // 获取单个构建
    let (status, body) = get(&app, &format!("/api/builds/{}", build_id)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], build_id);
    assert!(body["steps"].as_array().unwrap().len() >= 1);

    // 取消构建
    let (status, body) = post(
        &app,
        &format!("/api/builds/{}/cancel", build_id),
        &serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "cancelled");
}

// ─── 分页验证 ──────────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_pagination_params() {
    let app = setup_app().await;

    // page_size 超过 100 应被限制
    let (status, body) = get(&app, "/api/projects?page=1&page_size=200").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["page_size"], 100);

    // 默认分页
    let (status, body) = get(&app, "/api/projects").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["page"], 1);
    assert_eq!(body["page_size"], 20);
}

// ─── 请求体大小限制 ─────────────────────────────────────────

#[tokio::test]
#[ignore]
async fn test_request_body_limit() {
    let app = setup_app().await;

    // 发送超过 1MB 的请求体
    let large_body = "x".repeat(1024 * 1024 + 1);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/projects")
                .header("Content-Type", "application/json")
                .body(Body::from(large_body))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}
