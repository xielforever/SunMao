# SunMao

English | [简体中文](README.md)

**SunMao** is a lightweight, self-hosted, cloud-native CI/CD platform built with **Rust (Axum + Tokio + SQLx + PostgreSQL + kube-rs + MiniJinja)** and **React (TypeScript + Ant Design + Monaco)**.

Designed for engineering teams running on private infrastructure, SunMao supports unprivileged **Kubernetes** builds (temporary Pods + Kaniko + native multi-version Helm), **Local / Remote Docker (mTLS / SSH)** builds and deployments, and **Traditional Hosts (rolling SSH deployments)** from a single lightweight Rust backend and React UI.

---

## Key Features

- **Adaptive Multi-Tier Execution Engine (K8s / Docker / Host)**: Automatically follows SunMao's deployment environment (Kubernetes cluster first → local Docker → host shell), or routes pipelines to registered external Kubernetes clusters and remote Docker hosts (`mTLS` / `SSH`).
- **Cloud-Native Build & Native Helm Delivery**:
  - `kaniko_build`: Unprivileged container image builds in Kubernetes with layer caching and split `requests`/`limits` scheduling.
  - `helm_deploy`: Ephemeral isolated Helm containers with multi-version support (e.g. `3.14` / `3.17`), supporting repo-local charts, platform-managed multi-file Helm templates, HTTP Helm repos, OCI registries, `upgrade`/`rollback`/`uninstall`/`template`, and `--atomic` auto-rollback.
  - `container_deploy`: Idempotent Docker container deployment supporting pull policies, automatic replacement of existing containers, port/env/volume/network bindings, restart policies, and post-start health inspection.
  - `ssh_deploy`: Rolling batch deployments to VMs/bare-metal hosts with `pre_stop`/`deploy`/`post_start` hooks, HTTP checks, and failure rollback.
- **Declarative YAML + Visual Editor**: Supports parameterized builds (`string`/`bool`/`choice`), multi-pass `${VAR}` substitution, `when` conditions, `if/else`, `while`, `for_each`, `parallel_group` concurrency, MiniJinja template rendering, and `manual_approval` suspend-to-DB checkpoints.
- **Security & Governance**:
  - Jenkins-style dual-layer RBAC (global permissions + per-project permission matrix).
  - Project-scoped vs. global credential isolation (`scope: global | project`) with AES-256-GCM encryption at rest.
  - Global build-wide log secret masking (`SecretMasker`), login/credential-usage audit trails with client IP tracking, and CSV/JSON audit export.
  - Production startup `fail-fast` security checks and optional Nacos 3 live config hot-reloading.

---

## Architecture

```mermaid
flowchart TB
    User["Developers / Operators (Web UI / REST API / Webhook)"] --> Frontend["sunmao-frontend (React + Nginx)"]
    Frontend --> Server["sunmao-server (Rust / Axum)"]
    Server --> PG["PostgreSQL 17 (Metadata / Approval Checkpoints / Audit Logs)"]
    Server -. Optional Hot Reload .-> Nacos["Nacos 3"]
    Server --> Worker["BuildWorker (Per-Pipeline Exclusion + Crash Recovery + SSE)"]
    Worker --> K8s["Kubernetes (Kaniko / Shell / Helm Pods)"]
    Worker --> Docker["Local / Remote Docker (Build / Container Deploy)"]
    Worker --> SSH["Hosts (Rolling SSH Deploy)"]
```

---

## 5-Minute Quickstart

### Option 1: Local Development (PostgreSQL + Source)

1. **Start PostgreSQL**:

```bash
docker compose -f deploy/docker-compose.dev.yaml up -d
```

2. **Start the Rust backend** (runs `migrations/` automatically on startup):

```bash
cargo run -p sunmao-server
```

Reads [config/default.toml](config/default.toml) by default and listens on `http://0.0.0.0:8080` (`auth.enabled = false` in dev mode).

3. **Start the React frontend**:

```bash
npm --prefix frontend install
npm --prefix frontend run dev
```

Open `http://localhost:5173` in your browser (built-in step documentation is available under the **Help** page in the UI).

### Option 2: Kubernetes Helm Deployment

Install onto any Kubernetes 1.24+ cluster using standard open-source defaults:

```bash
helm upgrade --install sunmao deploy/helm/sunmao -n sunmao --create-namespace \
  --set postgres.password="<STRONG_PG_PASSWORD>" \
  --set postgres.persistence.enabled=true \
  --set config.auth.jwtSecret="<RANDOM_JWT_SECRET>" \
  --set config.auth.adminPassword="<ADMIN_PASSWORD>" \
  --set config.auth.encryptionKey="<64_CHAR_HEX_KEY>"
```

> **Production note:** Always enable `postgres.persistence.enabled=true` (or set `postgres.enabled=false` to connect an external PostgreSQL 17 instance).  
> See [deploy/helm/sunmao/README.md](deploy/helm/sunmao/README.md) for full Helm options and Nacos 3 production setup.

---

## Example SunMao Pipeline YAML

```yaml
name: demo-service-ci
description: "Clone -> Build Image -> Deploy to Docker or Kubernetes"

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

## Documentation & Samples

- **Language Pipeline Samples**:
  - [pipelines/samples/go.yaml](pipelines/samples/go.yaml) · [java.yaml](pipelines/samples/java.yaml) · [python.yaml](pipelines/samples/python.yaml) · [frontend.yaml](pipelines/samples/frontend.yaml)
  - [pipelines/sunmao-self-build.yaml](pipelines/sunmao-self-build.yaml)
- **Deployment & Configuration**:
  - [deploy/helm/sunmao/README.md](deploy/helm/sunmao/README.md)
  - [deploy/nacos/sunmao.toml.example](deploy/nacos/sunmao.toml.example)
- **Architecture & Engineering Plans**: [docs/](docs)

---

## Security Best Practices

1. In production (`auth.enabled = true`), configure a strong `jwt_secret`, `admin_password`, and 64-char hex `encryption_key` (SunMao enforces `fail-fast` startup validation).
2. Scope sensitive credentials to individual projects (`scope: project`) rather than sharing high-privilege global `kubeconfig` or registry tokens across teams.
3. Never commit `*.local.yaml` or files containing real passwords/tokens.

---

## Contributing & License

Contributions via Issues and Pull Requests are welcome. Before submitting changes, please run:

```bash
cargo test --workspace
npm --prefix frontend run build
helm lint deploy/helm/sunmao
```

Licensed under the [MIT License](Cargo.toml).
