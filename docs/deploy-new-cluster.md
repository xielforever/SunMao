# SunMao 新 Kubernetes 集群 Helm 部署与信息收集指南

本文档用于将 SunMao 通过 Helm 部署到新的 Kubernetes 集群。内含 Chart 核实结论、4 种部署模式对照表、可直接回填的信息收集清单以及标准部署验证步骤。

---

## 1. Helm Chart 核实结论

### 1.1 已参数化的能力
- **前后端拆分**：`server` 与 `frontend` 各自独立 Deployment / Service / 镜像 / 副本数 / 资源配额，`frontend.apiUpstream` 支持覆盖反代上游地址。
- **数据库模式切换**：支持内置 PostgreSQL 17（`postgres.enabled=true`，可选 `emptyDir` 或 `StatefulSet + PVC`）与外部 PostgreSQL（`postgres.enabled=false`，支持 `url` 或分字段拼接），并支持 `existingSecret`。
- **Nacos 接入模式**：支持关闭 Nacos、仅服务注册/部分配置、以及 `manageAllConfig=true` 全量托管模式（K8s 侧仅保留 Nacos bootstrap 与凭据，支持 `existingSecret`）。
- **构建执行与 RBAC**：支持自定义 `workDir`、共享工作区 PVC（`workspacePvcClaim`）、`kanikoImage`、`gitImage`、`buildNamespace`、`maxConcurrent`、跨命名空间 `rbac.helmDeployNamespaces` 及集群级 `rbac.clusterWideHelm`。
- **暴露方式**：支持 `ClusterIP`、`NodePort`（`service.external`）及 `Ingress`。

### 1.2 本次补齐的参数化与修复
1. **非 Nacos 模式完整配置透传**：`templates/configmap.yaml` 新增渲染 `config.server.corsOrigins`、`config.server.publicUrl`、`config.executor.helmImage`、`config.executor.helmImages`（`[executor.helm_images]`）、`config.executor.defaultShellImage`、`config.executor.deployTimeoutSecs`、`config.executor.eventBusCapacity`、`config.executor.strictImageRuntime` 与 `config.auth.adminUsername`，避免离线集群回落到默认的 Docker Hub 镜像。
2. **GitHub Webhook 密钥支持**：`config.auth.githubWebhookSecret` 写入认证 Secret 并作为可选环境变量 `SUNMAO_GITHUB_WEBHOOK_SECRET` 注入后端。
3. **Ingress 与调度参数**：新增 `templates/ingress.yaml`（支持 `className`、TLS 与 SSE 所需的 `annotations`），并为 `server`、`frontend`、`postgres` 补齐 `podAnnotations`、`nodeSelector`、`tolerations`、`affinity`。
4. **数据库密码 URL 编码**：`templates/secrets.yaml` 拼接 PG URL 时对用户名与口令做 `urlquery` 编码，防止 `@ : / #` 等特殊字符破坏连接串。
5. **跨命名空间构建 RBAC 补全**：`templates/rbac.yaml` 自动将 `config.executor.buildNamespace` 纳入跨命名空间授权列表。
6. **Pull Secret 缺失告警**：`templates/NOTES.txt` 在 `swrPullSecret.create=true` 但缺少用户名/密码时输出提醒，并打印 Ingress 访问地址。

### 1.3 仍需注意的现有约束
- **单命名空间单 Release 限制**：`postgres` Service 名称、`sunmao-db-secret` / `sunmao-auth-secret` / `sunmao-nacos-secret` 默认名称及 `rbac.serviceAccountName` 较为固定，**同一命名空间内建议仅部署一套 SunMao**（不同环境请使用不同命名空间）。
- **默认单节点构建工作区**：`config.executor.workspacePvcClaim` 留空时使用 `hostPath` + `SUNMAO_NODE_NAME` 单节点亲和；多节点高可用或并发跨节点调度需提供 RWX 模式的共享 PVC。
- **默认镜像 Tag 为 `latest`**：`values.yaml` 默认使用 `latest`，新环境生产部署务必固定为具体版本号或不可变 Tag。

---

## 2. 部署模式决策表

| 模式组合 | 核心 `values` 开关 | 需准备的 K8s Secret | 运行期配置实际来源 |
| --- | --- | --- | --- |
| **1. 内置 PG + 不用 Nacos**<br>（独立集群快速落地） | `postgres.enabled=true`<br>`postgres.persistence.enabled=true`<br>`config.nacos.enabled=false` | `swrPullSecret`（若私有仓库）<br>`sunmao-db-secret`<br>`sunmao-auth-secret` | `ConfigMap/production.toml` + `DATABASE_URL` + `SUNMAO_AUTH_*` 环境变量 |
| **2. 外部 PG + 不用 Nacos**<br>（已有托管库，无 Nacos） | `postgres.enabled=false`<br>`postgres.external.*` 或 `url`<br>`config.nacos.enabled=false` | `swrPullSecret`（若私有仓库）<br>`sunmao-db-secret`<br>`sunmao-auth-secret` | `ConfigMap/production.toml` + `DATABASE_URL` + `SUNMAO_AUTH_*` 环境变量 |
| **3. 内置 PG + Nacos 全托管** | `postgres.enabled=true`<br>`config.nacos.enabled=true`<br>`config.nacos.manageAllConfig=true` | `swrPullSecret`（若私有仓库）<br>`sunmao-db-secret`<br>`sunmao-nacos-secret` | 除 `DATABASE_URL` 仍由 `sunmao-db-secret` 注入外，其余业务与认证配置均由 Nacos `sunmao.toml` 托管 |
| **4. 外部 PG + Nacos 全托管**<br>（多环境生产推荐） | `postgres.enabled=false`<br>`config.nacos.enabled=true`<br>`config.nacos.manageAllConfig=true`<br>`config.nacos.failFast=true` | `swrPullSecret`（若私有仓库）<br>`sunmao-nacos-secret` | K8s 仅提供 Nacos bootstrap 与凭据；数据库连接、认证密钥、执行器配置全部由 Nacos `sunmao.toml` 托管（支持热更新） |

---

## 3. 新环境信息收集清单（请按需回填）

> 使用方式：把下表复制或直接填写「填写值」一列发给我，即可为你生成对应的 `values-<env>.yaml` 与（如用 Nacos）`sunmao.toml`。

### A. 集群基础信息
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| Kubeconfig / Context | 部署时必填 | | 执行 `helm` / `kubectl` 所用集群上下文名称（或由你本机执行命令） |
| 目标命名空间 | 必填 | | 例如 `sunmao`；是否允许 Helm `--create-namespace` |
| Kubernetes 版本 | 推荐填写 | | 要求 1.24+，用于确认 Ingress / RBAC API 兼容性 |
| StorageClass 名称 | 内置 PG 开启持久化时必填 | | 例如 `csi-disk`、`gp3`、`local-path`、`standard` |
| 是否有权创建 Role / ClusterRole | `rbac.create=true` 时必填 | | 若无权限需联系集群管理员预建 ServiceAccount 与权限，并设 `rbac.create=false` |
| 节点调度约束 | 可选 | | `nodeSelector`、`tolerations`、`affinity`、`podAnnotations`（如无要求留空） |

### B. 访问方式与域名
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| 暴露方式 | 必填 | | 选填：`ClusterIP`（仅 port-forward）/ `NodePort` / `LoadBalancer` / `Ingress` |
| NodePort 端口 | 选 `NodePort` 时填写 | | 例如 `30080`（默认）；或留空自动分配 |
| IngressClass 名称 | 选 `Ingress` 时必填 | | 例如 `nginx`、`traefik` |
| 访问域名 | 选 `Ingress` 时必填 | | 例如 `ci.example.com` |
| TLS Secret 名称 | Ingress 启用 HTTPS 时必填 | | 若无需 TLS 或由外部网关终止 HTTPS 可留空 |
| 控制台外部地址 `public_url` | 推荐填写 | | 例如 `https://ci.example.com`（用于 Git Commit Status 跳转链接） |
| CORS 允许源 `cors_origins` | 推荐填写 | | 例如 `["https://ci.example.com"]`（前后端同域名反代可留空，跨域访问必填） |

### C. 镜像与私有仓库
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| 镜像仓库地址 & 组织 | 私有仓库必填 | | 例如 `registry.example.com` / `sunmao` |
| 拉取账号 & 密码 / Secret | 私有仓库必填 | | 告知新建 `swrPullSecret` 还是集群内已预建 Pull Secret 名称 |
| 集群能否访问外网仓库 | 必填 | | 能否拉取 `ghcr.io`、`gcr.io`、`docker.io`（不能则必须同步下方全部基础镜像） |
| `sunmao-server` 镜像与 Tag | 必填 | | 完整地址与固定版本号（勿用 `latest`） |
| `sunmao-frontend` 镜像与 Tag | `frontend.enabled=true` 时必填 | | 完整地址与固定版本号（勿用 `latest`） |
| `kaniko` 镜像 | 离线集群必填 | | 上游默认 `gcr.io/kaniko-project/executor:v1.23.2` |
| `git` 镜像 | 离线集群必填 | | 上游默认 `alpine/git:latest` |
| `helm` 镜像与多版本映射 | 离线集群必填 | | 默认 `alpine/helm:3.17.3`；如有流水线指定 `helm_version`（如 `3.14`）一并给出 |
| `default_shell_image` | 离线集群必填 | | 上游默认 `alpine:3.19` |
| `postgres` 镜像 | `postgres.enabled=true` 时必填 | | 上游默认 `postgres:17-alpine` |

### D. 数据库
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| 数据库模式 | 必填 | | `内置 PG` 或 `外部 PG` |
| 内置 PG StorageClass & 容量 | 内置 PG 必填 | | 如 `csi-disk` / `20Gi` |
| 内置 PG 密码 | 内置 PG 必填 | | 强口令（或通过 `--set postgres.password=...` / `existingSecret` 传入） |
| 外部 PG Host & Port | 外部 PG 必填 | | 例如 `pg.infra.svc.cluster.local:5432` |
| 外部 PG 库名 & 用户名 | 外部 PG 必填 | | 例如 `sunmao` / `sunmao` |
| 外部 PG 密码 & `sslmode` | 外部 PG 必填 | | `sslmode` 常见为 `disable` / `require` / `verify-full` |
| 外部空库与 DDL 权限确认 | 外部 PG 必填 | | 数据库是否已创建，且该账号是否有建表/迁移权限（启动自动跑 migrations） |

### E. 认证与安全密钥
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| 是否开启认证 `auth.enabled` | 必填（生产必须 `true`） | | 设为 `true` 时后端强制校验以下三项不得为空或默认值 |
| 管理员用户名与密码 | `auth.enabled=true` 时必填 | | 默认用户名 `admin`；密码不得为 `admin123` |
| `jwt_secret` 生成方式 | `auth.enabled=true` 时必填 | | 填「由你提供」或「部署时 `openssl rand -base64 48` 自动生成」 |
| `encryption_key` 生成方式 | `auth.enabled=true` 时必填 | | 64 位 hex（32 字节），上线后不可变更；填「提供已有」或「`openssl rand -hex 32` 生成」 |
| Webhook 密钥 | 可选 | | Gitee `webhook_secret` 与 GitHub `github.webhook_secret`（如用 Webhook 触发则填写） |

### F. 构建执行器与目标部署权限
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| 构建命名空间 `buildNamespace` | 可选 | | 留空默认与 Release 同命名空间；若用 Nacos，须与 Nacos 中 `executor.build_namespace` 一致 |
| 是否多节点部署 & RWX PVC | 多节点/高可用必填 | | 若多节点需要共享构建工作区，填写 RWX 模式 PVC 名称；否则使用单节点 `hostPath` |
| 并发与超时 | 可选 | | `maxConcurrent`（默认 3）、`deployTimeoutSecs`（默认 180） |
| 目标部署命名空间列表 | 跨命名空间部署必填 | | SunMao 流水线 `helm_deploy` / K8s 部署要操作的其他命名空间（`rbac.helmDeployNamespaces`） |
| 是否需要集群级部署权限 | 可选 | | 是否开启 `rbac.clusterWideHelm`（支持流水线 `--create-namespace` 部署任意命名空间） |

### G. 镜像推送仓库（`[swr]` 配置段）
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| `swr.region` | 使用内置 SWR 推送时填写 | | 例如 `cn-east-2`；非华为云环境可留空 |
| `swr.registry` | 使用内置 SWR 推送时填写 | | 例如 `swr.cn-east-2.myhuaweicloud.com` |
| `swr.organization` | 使用内置 SWR 推送时填写 | | 目标命名空间 / 组织名 |

### H. 代码平台集成（Gitee / GitHub）
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| `gitee.api_base` | 私有化 Gitee 时修改 | | 默认 `https://gitee.com/api/v5` |

### I. Nacos 3（仅 `config.nacos.enabled=true` 时填写）
| 项 | 是否必填（按模式） | 填写值 | 说明 |
| --- | --- | --- | --- |
| `serverAddr` | 启用 Nacos 必填 | | HTTP 地址，如 `nacos.infra.svc.cluster.local:8848` |
| `grpcPort` | 非默认端口时必填 | | 留空默认按 `serverAddr` 端口 + 1000（如 `9848`） |
| `namespace`（命名空间 ID） | 启用 Nacos 必填 | | **填命名空间 ID 而非显示名**；`public` 命名空间对应空字符串 `""` |
| `group` / `dataId` / `serviceName` | 可选 | | 默认 `DEFAULT_GROUP` / `sunmao.toml` / `sunmao-server` |
| Nacos 账号密码 / `existingSecret` | 启用 Nacos 必填 | | 建议使用仅授权该命名空间的最小权限账号 |
| `failFast` & `registerEnabled` | 推荐确认 | | 生产推荐 `failFast: true`、`registerEnabled: true` |
| Nacos 配置由谁发布 | 必填 | | 你自行在 Nacos 控制台发布，还是需要我生成完整 `sunmao.toml` 后由你导入 |

---

## 4. 部署与验证步骤

### 第 1 步：同步所需镜像（内网/离线集群）
将 `sunmao-server`、`sunmao-frontend`、`kaniko-executor`、`alpine-git`、`alpine-helm`（含所需多版本）、`alpine:3.19` 以及（若内置库）`postgres:17-alpine` 推送至目标集群可访问的镜像仓库。

### 第 2 步：预建 K8s Secret（或改用 `values-<env>.local.yaml`）
若希望 Secret 脱离 Helm Release 生命周期，可提前创建所需 Secret（示例命名空间 `sunmao`）：

```bash
kubectl create namespace sunmao --dry-run=client -o yaml | kubectl apply -f -

# 1. 私有镜像仓库拉取凭据（若使用预建 Secret，values 中设 swrPullSecret.create=false）
kubectl -n sunmao create secret docker-registry <PULL_SECRET_NAME> \
  --docker-server=<REGISTRY> \
  --docker-username=<REGISTRY_USER> \
  --docker-password=<REGISTRY_PASS>

# 2. Nacos 凭据（仅启用 Nacos 时；values 中设 config.nacos.existingSecret=sunmao-nacos-secret）
kubectl -n sunmao create secret generic sunmao-nacos-secret \
  --from-literal=username=<NACOS_USER> \
  --from-literal=password=<NACOS_PASS>

# 3. 非 Nacos 全托管模式下的数据库与认证 Secret（如不使用 Chart 自动创建）
kubectl -n sunmao create secret generic sunmao-db-secret \
  --from-literal=username=sunmao \
  --from-literal=password='<DB_PASSWORD>' \
  --from-literal=database=sunmao \
  --from-literal=url='postgres://sunmao:<URL_ENCODED_DB_PASSWORD>@<PG_HOST>:5432/sunmao?sslmode=disable'

kubectl -n sunmao create secret generic sunmao-auth-secret \
  --from-literal=jwt-secret="$(openssl rand -base64 48)" \
  --from-literal=admin-password='<STRONG_ADMIN_PASSWORD>' \
  --from-literal=encryption-key="$(openssl rand -hex 32)" \
  --from-literal=webhook-secret='<WEBHOOK_SECRET>' \
  --from-literal=github-webhook-secret='<GITHUB_WEBHOOK_SECRET>'
```

### 第 3 步：发布 Nacos 配置（仅启用 Nacos 时）
参考 [deploy/nacos/sunmao.toml.example](../deploy/nacos/sunmao.toml.example)，在目标 Nacos 命名空间中发布 `Data ID = sunmao.toml`、`Group = DEFAULT_GROUP`、格式 `TOML` 的配置，确保其中 `executor.build_namespace` 与 Helm `config.executor.buildNamespace` 一致。

### 第 4 步：执行 Helm 安装/升级
基于 [deploy/helm/sunmao/values-env.example.yaml](../deploy/helm/sunmao/values-env.example.yaml) 与 [deploy/helm/sunmao/values-secrets.example.yaml](../deploy/helm/sunmao/values-secrets.example.yaml) 准备配置文件后部署：

```bash
helm upgrade --install sunmao deploy/helm/sunmao -n <NAMESPACE> --create-namespace \
  -f deploy/helm/sunmao/values-<env>.yaml \
  -f deploy/helm/sunmao/values-<env>.local.yaml
```

### 第 5 步：上线验证
```bash
# 1. 检查 Pod 与 Service 状态
kubectl get pods,svc -n <NAMESPACE>

# 2. 本地端口转发检查健康与就绪状态
kubectl port-forward -n <NAMESPACE> svc/sunmao-server 8088:8080
curl -fsS http://localhost:8088/healthz
curl -fsS http://localhost:8088/readyz
```

确认 `/readyz` 返回中：
- `database` 为 `"connected"`；
- 若使用 Nacos，`config.source` 为 `"nacos"` 且 `config.last_reload_error` 为 `null`；
- `pending_restart_fields` 为空数组 `[]`（若非空说明存在静态字段变更待滚动重启）。
