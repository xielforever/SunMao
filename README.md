# SunMao（榫卯）

[English](README.en.md) | 简体中文

**SunMao（榫卯）** 是一个轻量级、私有化、云原生的持续集成与持续交付（CI/CD）平台，基于 **Rust（Axum + Tokio + SQLx + PostgreSQL + kube-rs + MiniJinja）** 与 **React（TypeScript + Ant Design + Monaco）** 构建。

它专为中小团队及私有化基础设施打造：既可以在 **Kubernetes** 中通过临时 Pod / Kaniko / 原生 Helm 完成无特权云原生构建与跨命名空间发布，也支持在 **本地 / 远程 Docker（mTLS / SSH）** 与 **传统主机（SSH 滚动发布）** 上执行构建和部署，并通过单一二进制或 Helm Chart 快速部署。

---

## 核心特性

- **多层次执行引擎（K8s / Docker / Host）**：默认跟随 SunMao 自身部署环境（集群优先 → 本地 Docker → 主机），也可登记多个执行环境（外部 Kubernetes、`docker_tls`、SSH 远程 Docker）并在流水线按需指定。
- **云原生构建与原生 Helm 部署**：
  - `kaniko_build`：Kubernetes 集群内无特权容器镜像构建与缓存，支持 `requests`/`limits` 拆分调度。
  - `helm_deploy`：按需拉起多版本隔离 Helm 容器（如 `3.14` / `3.17`），支持代码仓 Chart、平台托管多文件 Chart 模板、HTTP Repo 与 OCI Registry，支持 `upgrade` / `rollback` / `uninstall` / `template` 与 `--atomic` 自动回滚。
  - `container_deploy`：Docker 档幂等容器部署，支持镜像拉取策略、自动替换同名旧容器、端口/环境变量/卷/网络配置与启动状态验活。
  - `ssh_deploy`：传统主机分批滚动部署，支持 `pre_stop`/`deploy`/`post_start` 钩子、HTTP 探活与失败回滚。
- **声明式 YAML + 可视化双模编排**：支持参数化构建（`string`/`bool`/`choice`）、`${VAR}` 多轮变量替换、`when` 条件、`if/else`、`while`、`for_each` 循环、`parallel_group` 组内并发、MiniJinja 模板渲染与 `manual_approval` 人工审批挂起续跑（Suspend-to-DB）。
- **安全与治理**：
  - Jenkins 风格双层 RBAC（全局权限 + 项目级权限矩阵）。
  - 项目级/全局凭据作用域隔离（`global` / `project`），AES-256-GCM 敏感字段加密落库。
  - 构建级全局日志敏感值自动脱敏（`SecretMasker`），登录/凭据使用审计与 CSV/JSON 导出。
  - 生产模式支持启动安全 `fail-fast` 校验与 Nacos 3 配置热更新。

---

## 系统架构

```mermaid
flowchart TB
    User["研发 / 运维 (Web UI / REST API / Webhook)"] --> Frontend["sunmao-frontend (React + Nginx)"]
    Frontend --> Server["sunmao-server (Rust / Axum)"]
    Server --> PG["PostgreSQL 17 (元数据 / 审批检查点 / 审计)"]
    Server -. 可选配置热更新 .-> Nacos["Nacos 3"]
    Server --> Worker["BuildWorker (单流水线互斥 + 崩溃自愈 + SSE)"]
    Worker --> K8s["Kubernetes (Kaniko / Shell / Helm Pod)"]
    Worker --> Docker["Local / Remote Docker (Build / Container Deploy)"]
    Worker --> SSH["传统主机 (SSH 滚动发布)"]
```

---

## 5 分钟快速上手

### 方式一：本地开发快速启动（PostgreSQL + 源码运行）

1. **启动 PostgreSQL**：

```bash
docker compose -f deploy/docker-compose.dev.yaml up -d
```

2. **启动后端服务**（首次启动自动执行 `migrations/` 迁移）：

```bash
cargo run -p sunmao-server
```

默认读取 [config/default.toml](config/default.toml)，监听 `http://0.0.0.0:8080`（开发模式默认 `auth.enabled = false`）。

3. **启动前端界面**：

```bash
npm --prefix frontend install
npm --prefix frontend run dev
```

浏览器访问 `http://localhost:5173` 即可进入控制台（完整步骤字段说明可在控制台「帮助」页面查看）。

### 方式二：Kubernetes Helm 部署

使用通用开源默认配置安装到 Kubernetes 集群：

```bash
helm upgrade --install sunmao deploy/helm/sunmao -n sunmao --create-namespace \
  --set postgres.password="<STRONG_PG_PASSWORD>" \
  --set postgres.persistence.enabled=true \
  --set config.auth.jwtSecret="<RANDOM_JWT_SECRET>" \
  --set config.auth.adminPassword="<ADMIN_PASSWORD>" \
  --set config.auth.encryptionKey="<64_CHAR_HEX_KEY>"
```

> 生产环境请务必设置 `postgres.persistence.enabled=true`（或 `postgres.enabled=false` 接入外部 PostgreSQL 17）。  
> 更多 Helm 参数说明及华为云 CCE + Nacos 3 生产部署指引，请参阅 [deploy/helm/sunmao/README.md](deploy/helm/sunmao/README.md)。

---

## 第一个 SunMao YAML 流水线示例

```yaml
name: demo-service-ci
description: "检出代码 -> 构建镜像 -> 容器或 Helm 部署"

params:
  - name: DEPLOY_TARGET
    type: choice
    options: [container, k8s]
    default: k8s

env:
  IMAGE: ghcr.io/example/demo-app:${COMMIT_SHA_SHORT}-${BUILD_NUMBER}

steps:
  - type: git_clone
    name: clone
    url: https://github.com/example/demo-app.git
    branch: main
    workspace: true

  - type: print
    name: info
    message: "Building ${IMAGE} on branch=${BRANCH}"

  - type: kaniko_build
    name: build-image
    dockerfile: Dockerfile
    context: .
    destination: ${IMAGE}
    credential: registry-auth
    workspace: true

  - type: container_deploy
    name: deploy-docker
    image: ${IMAGE}
    container_name: demo-app
    ports: ["8080:8080"]
    restart_policy: unless-stopped
    when: '${DEPLOY_TARGET} == "container"'

  - type: helm_deploy
    name: deploy-k8s
    action: upgrade
    release: demo-app
    namespace: default
    chart: deploy/helm/demo-app
    helm_version: "3.17"
    atomic: true
    wait: true
    when: '${DEPLOY_TARGET} == "k8s"'
```

---

## 文档与样例导航

- **多语言流水线样例**：
  - [pipelines/samples/go.yaml](pipelines/samples/go.yaml) · [java.yaml](pipelines/samples/java.yaml) · [python.yaml](pipelines/samples/python.yaml) · [frontend.yaml](pipelines/samples/frontend.yaml)
  - [pipelines/sunmao-self-build.yaml](pipelines/sunmao-self-build.yaml)（SunMao 自举构建流水线）
- **部署与配置**：
  - [deploy/helm/sunmao/README.md](deploy/helm/sunmao/README.md)（Helm Chart 参数与 CCE 生产部署指南）
  - [deploy/nacos/sunmao.toml.example](deploy/nacos/sunmao.toml.example)（Nacos 3 全托管配置样例）
- **工程规划与实测档案**：[docs/](docs)

---

## 安全注意事项

1. 开启 `auth.enabled = true` 进入生产模式时，必须配置强 `jwt_secret`、`admin_password` 与 64 字符 hex 的 `encryption_key`（否则服务会 `fail-fast` 拒绝启动）。
2. 为不同项目分配项目私有凭据（`scope: project`），避免多团队共用全局高权限 `kubeconfig` 或仓库令牌。
3. 切勿将包含真实密码或密钥的 `*.local.yaml`、`values*.yaml` 或 `.env` 提交到版本库。

---

## 参与贡献与开源协议

欢迎提交 Issue 与 Pull Request。在提交变更前请运行本地基础校验：

```bash
cargo test --workspace
npm --prefix frontend run build
helm lint deploy/helm/sunmao
```

本项目基于 [MIT License](Cargo.toml) 开源。
