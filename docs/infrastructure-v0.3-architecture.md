# SunMao 基础设施层整体架构设计方案（v0.3.0）

> **文档状态**：已定稿（可执行设计基线）
> **基线版本**：`v0.2.0`（统一可扩展凭据系统已落地，`origin/main` @ `263ac98`）
> **目标范围**：P0 + P1 + P2 完整基础设施重构与演进蓝图（含 P2 统一计算与部署资源池）
> **版本演进**：按 **P0（本集群与工具链底座） → P1（外部制品仓与代码源资产化） → P2（统一计算与部署资源池：容器集群 + 主机资产 + 双工作区后端 + Chart 版本历史）** 三波次严格依序交付。

---

## 1. 背景、原则与已拍板决策

### 1.1 背景

随着 `v0.2.0` 完成统一可扩展凭据中心（`credential_types` + `credentials`）以及 `node101` Kubernetes + Nacos 3 + Harbor 实际部署验证，SunMao 的「凭据与密钥底座」已经就位。但在真实企业级 CI/CD 使用中，凭据之上的**基础设施资产登记与运行时治理层**仍存在明显断层：

- **运行环境与平台自身脱节**：当 SunMao 运行在 Kubernetes 集群内时，本集群没有一等公民登记项，镜像策略和 Harbor 绑定只能分散写在 Nacos 文本中。
- **外部接入实体缺失**：Git 代码托管实例、容器/OCI 镜像仓库、HTTP Helm Chart 仓库、非 K8s SSH 主机均没有独立资产实体，只能退化为“裸凭据 + 流水线 YAML 硬编码 + Nacos 全局密钥”。
- **计算算力与部署目标边界混乱**：既有 `execution_environments` 的远程 SSH Docker 与未来 SSH 主机资产重复建模；生产部署集群与 CI 构建集群缺少角色隔离和命名空间护栏；`Deploy` / `HelmDeploy` / `HealthCheck` / `ContainerDeploy` / `SshDeploy` 目标语义不统一；`helm_images` 多版本映射与工具镜像完全隐藏在 Nacos 配置中。

### 1.2 核心设计原则

1. **三层正交解耦**：
   - **L1 凭据底座**：只管机密与认证材料（令牌、账号口令、SSH 私钥、Kubeconfig、TLS 证书、自定义 Secret），不承载集群拓扑、Webhook 验签策略或仓库协议属性。
   - **L2 基础设施资产**：独立实体描述连接拓扑、协议类型、角色隔离、TLS/Mirror 策略与健康探测结果，通过 `credential_id`（可选）引用 L1 凭据，支持匿名公共源与同地址多角色凭据。
   - **L3 平台工具链基线**：统一管理 `git_image`、`kaniko_image`、`helm_image` / `helm_images`、`default_shell_image`、`build_namespace` 与全局默认镜像治理策略；Nacos 仅提供启动默认与只读托底，数据库支持可视化热修改。
2. **利用未上线窗口做干净的破坏性重构**：系统尚未正式上线，允许通过 `0020` / `0021` / `0022` 迁移直接进行破坏性表重命名、列淘汰与遗留配置移除，同时确保库内测试数据平滑迁移。
3. **跨运行时一致性与显式护栏**：构建算力（`build_runner`）与部署目标（`deploy_target`）清晰隔离，配置遵循可预期优先级，外部 K8s 环境同时通过 `object_store`（S3/MinIO）与 `kube_pvc`（RWX）双工作区后端摆脱本地 `hostPath` 限制。
4. **安全与工程约束**：所有新增 SQL 迁移严格使用 LF（0 CRLF）且幂等可重入；敏感字段全程使用 `sunmao_shared::crypto` AES-256-GCM 加密与 `SecretMasker` 脱敏；所有资产变更与探测写入 `audit_logs`；删除或作用域降级均实施全链路引用拦截（`409 Conflict`）。

### 1.3 已拍板核心决策

以下 4 项架构边界已在评审中最终确定，本方案严格按此执行：

1. **严格执行新 RBAC 权限**：新增 `toolchain.read/manage`、`registry.read/manage`、`git_provider.read/manage`、`host.read/manage`、`cluster.read/manage` 细粒度权限，**不做旧 `environment.*` 对新资产的隐式向下兼容兜底**；仅 `is_admin = true` 默认放行，各域 `*.manage` 隐含同类 `*.read`；P2 迁移时将存量 `users.global_permissions` 与 `api_tokens.scopes` 中的 `environment.read/manage` 显式迁移为 `cluster.read/manage`。
2. **破坏性移除 Nacos `[swr]`**：在 P0 直接移除 `AppConfig.swr` / `SwrConfig`，同步清理 `crates/sunmao-shared/src/config.rs`、`deploy/nacos/sunmao.toml.example`、`deploy/helm/sunmao/values*.yaml`、`deploy/helm/sunmao/templates/configmap.yaml` 与 `docs/deploy-new-cluster.md`（仅保留 Deployment 拉取 SunMao 自身业务镜像所需的 `imagePullSecrets`）。
3. **双远程工作区后端同步交付**：在 P2 同步实现 `object_store`（S3/MinIO 跨集群对象中转）与 `kube_pvc`（RWX PVC 同集群零拷贝共享），统一收敛于 `WorkspaceBackend` trait。
4. **主机资产与容器集群合并至 P2 统一独立交付**：P0 仅在现有 `execution_environments` 上补齐 `in_cluster_kubernetes` 一等公民与分档修复，不引入过渡性 `target_environment` 字段；P2 一次性将 `execution_environments` 原地演进为 `container_clusters`，并与 `ssh_hosts` / `ssh_host_groups` 共同组成「统一计算与部署资源池」。

---

## 2. 现状全景诊断（基于 v0.2.0 代码基线）

下表列出当前代码库中经过核实的架构断层与具体代码落点：

| 领域 | 当前实现现状 | 代码落点 | 核心痛点与风险 |
| --- | --- | --- | --- |
| **本集群 K8s 执行环境** | `execution_environments.kind` 仅支持 `local_docker` / `remote_docker` / `kubernetes`；其中 `kubernetes` 强制绑定 `kubeconfig` 凭据，未登记时隐式使用 `self.kube`。 | `migrations/0012_execution_environments_v2.sql`<br>`crates/sunmao-server/src/handlers/environments.rs` | 1. SunMao 部署在 `node101` 时 UI 中无「当前集群」登记项，无法为本集群配 `image_profile`、Mirror、默认 Harbor 仓及预检。<br>2. `runner.rs` `load_env_image_context` 在 `env_name` 为空时按全局 `is_default = true` 查询，若把某个 `remote_docker` 设为默认，隐式跑在当前 K8s 集群的步骤可能误捞 Docker 环境的 `image_profile`。 |
| **K8s 部署目标** | `StepDef::Deploy` 写死使用 `self.kube`；`HelmDeploy` / `HealthCheck` 使用 `kubeconfig_credential` 裸凭证；不能直接引用已登记容器集群。 | `crates/sunmao-shared/src/pipeline.rs`<br>`crates/sunmao-engine/src/runner.rs` | 1. `Deploy` 无法部署到外部 K8s 集群。<br>2. 构建集群与生产部署集群无角色分离（可能误把构建 Pod 调度到生产集群），且缺少命名空间白名单护栏。 |
| **外部 K8s 工作区与托管 Chart** | `git_clone` 写 `sunmao-server` 本地 `work_dir`；外部 K8s `kaniko_build` 和 `helm_deploy` 禁止 `hostPath` 挂载，托管 `helm_charts` 也强制物化到本地 `work_dir`。 | `crates/sunmao-engine/src/runner.rs`<br>`crates/sunmao-engine/src/steps/helm_deploy.rs` | 1. 外部 K8s 环境无法使用前置 `git_clone` 产出的构建上下文。<br>2. 外部 K8s 无法部署平台托管 `helm_charts` 模板（`needs_workspace = true` 会触发直接报错）。 |
| **容器镜像仓库** | `frontend/src/pages/Registries.tsx` 本质是 `credentials` 表的过滤视图（`capability=registry_auth`）。 | `frontend/src/pages/Registries.tsx`<br>`migrations/0018_env_registry_and_image_profile.sql` | 1. 不能登记匿名公共仓，不支持同一 Harbor 地址按权限配多个凭据。<br>2. 不支持 HTTP Helm Repo，缺 Mirror 代理源标记与自签 CA 管理。 |
| **Git 代码托管源** | 令牌在 `credentials`，仓库 URL 在 `projects`，Webhook Secret 与 Gitee `api_base` 在 Nacos `[gitee]`/`[github]`/`[gitlab]`。 | `crates/sunmao-shared/src/config.rs`<br>`crates/sunmao-server/src/handlers/webhooks.rs`<br>`crates/sunmao-server/src/handlers/git_host.rs` | 1. 无法登记企业自建 GitLab/Gitee 实例。<br>2. 所有仓库共用全局 Webhook Secret，无法按实例或按项目配置与轮换。<br>3. 新建项目需手动粘贴仓库 URL，无法从 Git 源拉取仓库列表。 |
| **Git 客户端执行双轨** | `git_clone` 在宿主/Server Pod 直接执行本地 `git`；`kaniko_build` 的 Git URL context 在 K8s 中用 `executor.git_image` initContainer。 | `crates/sunmao-engine/src/steps/git_clone.rs`<br>`crates/sunmao-engine/src/runner.rs` | `image_profile.git_clone_image` 仅在 `kaniko_build` Git context 生效，常规 `git_clone` 不经过它，且缺少独立 CA 证书注入。 |
| **Helm 体系** | CLI 镜像与 `helm_images` 多版本映射藏在 Nacos `[executor]`；托管模板 `helm_charts` 单版本覆盖；HTTP Repo 在每条 YAML 手写 `repo_url`。 | `crates/sunmao-shared/src/config.rs`<br>`crates/sunmao-server/src/handlers/helm_charts.rs` | 1. 前端不知道可用 `helm_version` 列表，无法配置全局工具版本。<br>2. 无 HTTP Helm 仓库登记与索引浏览。<br>3. 托管 Chart 修改即覆盖，无历史版本与回滚能力。 |
| **主机与 SSH Docker 割裂** | `StepDef::SshDeploy` 裸写 `hosts` 数组、`user`、`credential`；同时 `execution_environments` 中 `remote_docker (ssh)` 又独立录入一遍 IP 和 SSH 凭据。 | `crates/sunmao-shared/src/pipeline.rs`<br>`crates/sunmao-server/src/handlers/environments.rs` | 无统一主机台账，同一台 Linux 主机在「Docker 构建节点」和「SSH 部署节点」两处重复维护，无法集中批量探测或分组发布。 |
| **Nacos 历史 `[swr]`** | `AppConfig` 仍包含遗留 `SwrConfig`（`[swr]`）配置段。 | `crates/sunmao-shared/src/config.rs`<br>`deploy/nacos/sunmao.toml.example` | 与数据库凭据/仓库体系语义冲突，需在 P0 彻底破坏性移除。 |

---

## 3. 目标架构全景

### 3.1 三层正交模型与调用关系

```mermaid
flowchart TB
  subgraph L1["L1 · 凭据管理底座（已完成 v0.2.0）"]
    CRED["credentials & credential_types<br/>git_token / registry / ssh_key / kubeconfig / docker_tls / secret_kv / 自定义类型"]
  end

  subgraph L2["L2 · 基础设施资产层（全部通过可选 credential_id 引用 L1）"]
    REG["P1 · 制品与镜像仓库 artifact_registries<br/>OCI Registry（镜像 + OCI Chart） + HTTP Helm Repo + CA + Mirror 声明"]
    GIT["P1 · 代码托管源 git_providers<br/>GitLab / GitHub / Gitee / Generic 实例 + 独立加密 Webhook Secret"]
    subgraph POOL["P2 · 统一计算与部署资源池"]
      HOST["主机资产 ssh_hosts & 主机组 ssh_host_groups<br/>address / port / user / env_tag / os_info / docker_detected"]
      CLU["容器集群 container_clusters（由 execution_environments 演进）<br/>kind: in_cluster_kubernetes | kubernetes | docker_host<br/>roles: [build_runner, deploy_target] · allowed_namespaces<br/>image_profile · workspace_mode: local_hostpath | object_store | kube_pvc"]
    end
  end

  subgraph L3["L3 · 平台工具链与默认策略层（P0 落地，移除 [swr]）"]
    TC["platform_settings: toolchain_baseline<br/>git_image · kaniko_image · helm_image · helm_images · default_shell_image · 全局 Mirror"]
    NACOS["Nacos sunmao.toml / 环境变量<br/>仅保留启动默认、DB/Auth/CORS 与只读托底（无 [swr]）"]
  end

  subgraph APP["上层研发工作台与执行引擎"]
    PROJ["项目 projects（关联 git_provider + 仓库 + 独立 Webhook）"]
    TPL["模板中心（Pipeline 模板 + 多版本 helm_chart_versions）"]
    PIPE["Pipeline 运行时<br/>build_cluster / git_clone / kaniko_build / shell / deploy / helm_deploy / health_check / container_deploy / ssh_deploy"]
  end

  REG --> CRED
  GIT --> CRED
  HOST --> CRED
  CLU --> CRED
  CLU -.docker_host 可复用主机 SSH.-> HOST
  CLU --> REG
  CLU --> TC
  TC -.启动默认与回退.-> NACOS

  PROJ --> GIT
  PROJ --> CRED
  PIPE --> CLU
  PIPE --> REG
  PIPE --> HOST
  PIPE --> TPL
```

### 3.2 前端导航与信息架构演进规划

保持 `frontend/src/components/Layout.tsx` 中「研发工作台 / 基础设施 / 管理后台」三大一级分组，按 P0 → P1 → P2 渐进演进菜单与页面：

| 导航分组 | P0 阶段（本集群与工具链） | P1 阶段（外部源与制品仓） | P2 阶段（统一资源池收口） |
| --- | --- | --- | --- |
| **研发工作台** | 仪表盘、项目、审批中心、模板（Pipeline + Helm Chart） | 「项目」新增代码托管源选库与 Webhook 卡片 | 「模板」新增 Helm Chart 多版本历史与回滚页签 |
| **基础设施** | - 执行环境 (`/environments`，含自动纳管 `in-cluster`)<br>- 工具链基线 (`/toolchain`)<br>- 镜像仓库 (`/registries`)<br>- 凭据管理 (`/settings`) | - 执行环境 (`/environments`)<br>- 工具链基线 (`/toolchain`)<br>- **制品与镜像仓库** (`/registries`，升级独立资产 CRUD)<br>- **代码托管源** (`/git-providers`，新增)<br>- 凭据管理 (`/settings`) | - **容器集群** (`/clusters`，由 `/environments` 升级并按角色/环境筛选；`/environments` 路由重定向兼容)<br>- **主机与主机组** (`/hosts`，新增并支持一键纳管为 Docker 节点)<br>- 制品与镜像仓库 (`/registries`)<br>- 代码托管源 (`/git-providers`)<br>- 工具链基线 (`/toolchain`)<br>- 凭据管理 (`/settings`) |
| **管理后台** | 用户与权限（新增 `toolchain.*`）、审计日志 | 用户与权限（新增 `registry.*`、`git_provider.*`）、审计日志 | 用户与权限（`environment.*` 迁移为 `cluster.*` + 新增 `host.*`）、审计日志 |

### 3.3 严格 RBAC 权限矩阵

在 `crates/sunmao-shared/src/dto.rs` 的 `GLOBAL_PERMISSIONS` 中按基础设施域定义细粒度权限。**严格执行：不保留旧权限对新资产的隐式兼容兜底**；除超级管理员 `is_admin = true` 之外，非管理员必须被显式授予对应权限（且各域 `*.manage` 隐含同类 `*.read`；PAT 令牌同时受 `token_allows` 作用域交集约束）。

| 引入波次 | 全局权限标识 | 隐含读规则 (`has_global_perm`) | 对应管控范围与接口 |
| --- | --- | --- | --- |
| **现有保留** | `overall.read`、`user.manage`、`audit.read`、`project.*`、`credential.read/manage`、`template.read/manage` | `*.manage` / `*.manage_all` 隐含对应 `read` | 与 `v0.2.0` 一致 |
| **P0** | `environment.read`、`environment.manage`（P0 沿用） | `environment.manage` → `environment.read` | 执行环境（含 `in_cluster_kubernetes`）读写与预检 |
| **P0** | `toolchain.read`、`toolchain.manage` | `toolchain.manage` → `toolchain.read` | `/api/infrastructure/toolchain` 读写与重置（**不回退 `environment.*`**） |
| **P1** | `registry.read`、`registry.manage` | `registry.manage` → `registry.read` | `/api/registries` 读写、测试与 Chart 索引浏览（**不回退 `credential.*` / `environment.*`**） |
| **P1** | `git_provider.read`、`git_provider.manage` | `git_provider.manage` → `git_provider.read` | `/api/git-providers` 读写、测试与仓库/分支检索 |
| **P2** | `cluster.read`、`cluster.manage`（取代 `environment.*`） | `cluster.manage` → `cluster.read` | `/api/clusters` 读写、角色/白名单/工作区管理、预拉取与探测；P2 迁移自动把存量 `environment.read/manage` 替换为 `cluster.read/manage` |
| **P2** | `host.read`、`host.manage` | `host.manage` → `host.read` | `/api/hosts` 与 `/api/host-groups` 读写、探测与一键纳管 Docker 节点 |

> **研发人员只读下拉原则**：具备项目 `project.configure` 或 `pipeline.manage` 权限但未授予基础设施管理权限的成员，仅允许在流水线编辑器 / 项目创建弹窗拉取脱敏的可用资产名称摘要（如仓库名、Cluster 名称与可用角色/白名单标签），不得读取底层凭据密文、Webhook Secret 或私有探测详情。

---

## 4. P0 详细设计：本集群一等公民 + 工具链基线 + 破坏性移除 `[swr]`

P0 专注解决当前 `node101` 部署与日常构建的直接痛点，暂不调整多集群部署 DSL 与主机模型（统一留待 P2）。

### 4.1 数据库迁移：`migrations/0020_infra_p0_in_cluster_and_toolchain.sql`

```sql
-- P0: 支持 in_cluster_kubernetes 一等公民、修复默认环境分档、新增平台工具链基线表

-- 1. 扩展 execution_environments 的 kind 与 auth_mode 约束
ALTER TABLE execution_environments
    DROP CONSTRAINT IF EXISTS execution_environments_kind_check;

ALTER TABLE execution_environments
    DROP CONSTRAINT IF EXISTS execution_environments_auth_mode_check;

ALTER TABLE execution_environments
    ADD CONSTRAINT execution_environments_kind_check
        CHECK (kind IN ('local_docker', 'remote_docker', 'kubernetes', 'in_cluster_kubernetes'));

ALTER TABLE execution_environments
    ADD CONSTRAINT execution_environments_auth_mode_check
        CHECK (auth_mode IN ('none', 'tls', 'ssh', 'kubeconfig', 'service_account'));

-- 2. 修复分档唯一默认约束：in_cluster_kubernetes 与 kubernetes 同属 k8s 档
DROP INDEX IF EXISTS execution_environments_one_default_per_tier;

CREATE UNIQUE INDEX execution_environments_one_default_per_tier
    ON execution_environments ((CASE WHEN kind IN ('kubernetes', 'in_cluster_kubernetes') THEN 'k8s' ELSE 'docker' END))
    WHERE is_default;

-- 3. 限制最多存在一条 in_cluster_kubernetes 记录（代表当前 SunMao 自身所在集群）
CREATE UNIQUE INDEX IF NOT EXISTS execution_environments_one_in_cluster
    ON execution_environments (kind)
    WHERE kind = 'in_cluster_kubernetes';

-- 4. 平台级配置键值表（承载 toolchain_baseline 等可视化基础设施基线）
CREATE TABLE IF NOT EXISTS platform_settings (
    setting_key TEXT PRIMARY KEY,
    value       JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_by  TEXT NOT NULL DEFAULT 'system',
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
```

### 4.2 `in_cluster_kubernetes` 一等公民与 `runner.rs` 跨档误捞修复

1. **校验规则（`crates/sunmao-server/src/handlers/environments.rs`）**：
   - `kind = "in_cluster_kubernetes"`：
     - `auth_mode` 强制设为 `'service_account'`；
     - `credential_id` 必须为 `None`（使用当前集群 Pod ServiceAccount）；
     - `docker_host` 必须为 `None`；
     - `k8s_namespace` 可选（留空时回退有效工具链基线的 `build_namespace`）；
     - 若库中已存在一条 `in_cluster_kubernetes`，重复创建返回 `409 Conflict`。
2. **统一显式登记（含 `in_cluster_kubernetes`）与顶部引导**：
   - 取消服务端启动时静默自动插库（`in-cluster`）；`in_cluster_kubernetes`、`kubernetes`、`docker_host` 统一通过「容器集群 → 登记集群」表单显式创建、编辑与删除（沿用统一的引用校验/`force=true` 规则）。
   - `GET /api/clusters/capabilities` 检测到控制面运行在 K8s 集群内且尚未登记 `in_cluster_kubernetes` 时，界面顶部展示「登记当前宿主集群」快捷按钮，点击后预填 `in_cluster_kubernetes` + `service_account` 打开同一创建弹窗确认提交。
3. **`select_runtime` 严格显式调度与跨档隔离**：
   - **严格显式登记**：留空 `build_cluster` 时仅从已登记且启用的默认 `build_runner` 集群中调度，未登记默认集群时直接明确报错（不隐式回退宿主 K8s / 本机 Docker / 宿主机直跑；也不接受未登记的 `"kubernetes"` / `"local_docker"` 魔术名，仅保留 `"host"` 调试用）。
   - `crates/sunmao-plan/src/lib.rs` 中 `EnvKind` 增加 `InClusterKubernetes`，`select_runtime` 选中时返回 `RuntimeChoice::Kubernetes { name: Some(env.name), credential_id: None, namespace: env.k8s_namespace }`；K8s 构建/Shell 步骤失败后不再静默回退 `LocalDocker`。
   - **修复 `runner.rs` `load_env_image_context`**：
     - 改造 `load_env_image_context` 接收 `tier: Option<&str>`（`"k8s"` 或 `"docker"`）与 `env_name: Option<&str>`；
     - 若 `env_name` 非空则精确按 `name = $1` 查询；
     - 若 `env_name` 为空，仅在对应 `tier` 下按 `is_default = true AND enabled = true` 查询（`"k8s"` 档限定 `kind IN ('kubernetes', 'in_cluster_kubernetes')`，`"docker"` 档限定 `kind IN ('local_docker', 'remote_docker')`），彻底消灭 K8s 构建误捞 `remote_docker` `image_profile` 的问题。
4. **连通性与权限探测（`test_existing` / `test_draft`）**：
   - 校验当前 `KubeClient::new()` API `/version` 连通性；
   - 使用 Kubernetes `SelfSubjectAccessReview` 验证目标 `k8s_namespace` 对 `pods`（create/get/list/delete）、`secrets`（create/delete）的读写权限并展示在 `EnvDiagnostics.checks`；
   - 联动现有镜像治理 preflight 检查本集群关联仓库、`kaniko_image`、`git_image`、`helm_image`、`default_shell_image` 的预检状态。

### 4.3 平台工具链基线（Toolchain Baseline）与破坏性移除 `[swr]`

1. **配置模型（`platform_settings` 表 `setting_key = 'toolchain_baseline'`）**：

```json
{
  "build_namespace": "sunmao",
  "image_pull_secret": "harbor-pull",
  "git_image": "10.40.64.101:30002/dockerhub/alpine/git:latest",
  "kaniko_image": "10.40.64.101:30002/library/kaniko-executor:v1.23.2",
  "helm_image": "10.40.64.101:30002/dockerhub/alpine/helm:3.17.3",
  "helm_images": {
    "3.14": "10.40.64.101:30002/dockerhub/alpine/helm:3.14.4",
    "3.17": "10.40.64.101:30002/dockerhub/alpine/helm:3.17.3"
  },
  "default_shell_image": "10.40.64.101:30002/dockerhub/library/alpine:3.19",
  "strict_image_runtime": false,
  "global_registry_mirrors": {
    "docker.io": "10.40.64.101:30002/dockerhub"
  },
  "global_image_aliases": {}
}
```

2. **五级配置合并优先级**：
   - 严格按：**`1. 步骤显式指定 > 2. 流水线级（default_image / strict_image_runtime） > 3. 执行环境 image_profile > 4. 平台工具链基线（DB） > 5. Nacos sunmao.toml / 代码默认值`** 解析。
   - Map 类字段（`helm_images`、`registry_mirrors`、`image_aliases`）按 Key 自底向上合并覆盖；`execution_environments.image_profile` 同步扩展可选 `helm_images` 映射表字段。
3. **REST API 契约**（受 `toolchain.read` / `toolchain.manage` 严格保护）：
   - `GET /api/infrastructure/toolchain`：返回合并后的生效值、每项来源标识（`"db" | "nacos" | "default"`）及 Nacos 基础配置只读快照；
   - `PUT /api/infrastructure/toolchain`：使用 `validate_image_ref` 等规则校验各字段后写入 `platform_settings`，并记录 `audit_logs`；构建执行器每次任务启动按最新 DB 基线与当前 `ExecutorConfig` 实时合并生成 `EffectiveExecutorConfig`，无需重启服务；
   - `POST /api/infrastructure/toolchain/reset`：清空 DB 覆写，回退至 Nacos / 内置默认；
   - `GET /api/infrastructure/toolchain/helm-versions`（受 `overall.read` 或 `pipeline.manage` 相关读授权）：供 `StepConfigPanel` 在配置 `helm_deploy` 的 `helm_version` 时做下拉选择。
4. **破坏性移除 `[swr]` 清单（P0 直接执行）**：
   - `crates/sunmao-shared/src/config.rs`：删除 `AppConfig.swr` 字段与 `SwrConfig` 结构体（及对应测试与默认值函数）。
   - `deploy/nacos/sunmao.toml.example`：移除 `[swr]` 配置段。
   - `deploy/helm/sunmao/values.yaml`、`values-env.example.yaml`、`values-node101.yaml`、`templates/configmap.yaml`：移除 `config.swr` 注入节点（保留 `imagePullSecrets` 与仅用于 Helm Chart 可选预建部署 Pull Secret 的结构或统一改名为 `registryPullSecret`，并在 `docs/deploy-new-cluster.md` 同步更新说明）。

### 4.4 平台托管 Helm Chart 解除本地 `hostPath` 依赖

为让外部 K8s 环境在没有共享工作区前就能直接部署平台托管 `helm_charts` 模板（多集群统一 `target_cluster` 语义留待 P2 落地）：

1. 在 `crates/sunmao-engine/src/steps/helm_deploy.rs` 与 `clients/kubernetes.rs` 中，当 `helm_deploy` 使用 `chart_template` 或 `chart = "platform://<name>"` 且在 Kubernetes 运行时执行时：
   - 服务端使用 `flate2` + `tar` 在内存将 `helm_charts.files` 打包为标准 `chart.tgz`；
   - 在目标 Pod 所在命名空间创建带 `sunmao.io/build-id: <uuid>` 标签的临时 `Secret`（`data["chart.tgz"]`）；
   - `build_helm_pod` 将其只读挂载至 `/var/run/sunmao-chart/chart.tgz`，命令直接指向 `/var/run/sunmao-chart/chart.tgz`（纯托管模板 + `values_inline` / `set` / `set_secrets` 完全不再设置 `needs_workspace = true`）；
   - 执行结束、失败或被 `cancel_rx` 中断时无条件清理临时 Secret，失败残留由 `worker.rs` 启动/孤儿清理机制兜底。

---

## 5. P1 详细设计：制品与镜像仓库资产化 + 代码托管源 (`git_providers`)

P1 把目前假借在凭据表或隐藏在 Nacos 的外部接入系统彻底资产化，理顺 **“资产实体引用凭据”** 的核心关系。

### 5.1 数据库迁移：`migrations/0021_infra_p1_registries_and_git_providers.sql`

```sql
-- P1: 独立制品与镜像仓库资产 (artifact_registries) + 代码托管源 (git_providers)

-- 1. 制品与镜像仓库表（统一覆盖 OCI/Docker 镜像仓库 与 HTTP Helm 仓库）
CREATE TABLE IF NOT EXISTS artifact_registries (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name               TEXT NOT NULL UNIQUE,
    kind               TEXT NOT NULL CHECK (kind IN ('oci', 'helm_http')),
    endpoint           TEXT NOT NULL,
    default_namespace  TEXT NOT NULL DEFAULT '',
    credential_id      UUID REFERENCES credentials(id) ON DELETE RESTRICT,
    tls_verify         BOOLEAN NOT NULL DEFAULT true,
    ca_cert            TEXT,
    is_mirror_proxy    BOOLEAN NOT NULL DEFAULT false,
    mirror_for         TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    scope              TEXT NOT NULL DEFAULT 'global' CHECK (scope IN ('global', 'project')),
    project_id         UUID REFERENCES projects(id) ON DELETE CASCADE,
    description        TEXT NOT NULL DEFAULT '',
    last_tested_at     TIMESTAMPTZ,
    last_test_ok       BOOLEAN,
    last_test_message  TEXT,
    last_test_details  JSONB,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT artifact_registries_scope_project_ck CHECK (
        (scope = 'global' AND project_id IS NULL) OR
        (scope = 'project' AND project_id IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS idx_artifact_registries_credential_id ON artifact_registries(credential_id);
CREATE INDEX IF NOT EXISTS idx_artifact_registries_scope_project ON artifact_registries(scope, project_id);

-- 2. 代码托管源表（GitLab / GitHub / Gitee / Generic 实例）
CREATE TABLE IF NOT EXISTS git_providers (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name               TEXT NOT NULL UNIQUE,
    provider           TEXT NOT NULL CHECK (provider IN ('gitlab', 'github', 'gitee', 'generic')),
    base_url           TEXT NOT NULL,
    api_base_url       TEXT NOT NULL DEFAULT '',
    credential_id      UUID REFERENCES credentials(id) ON DELETE RESTRICT,
    webhook_secret_enc TEXT,
    tls_verify         BOOLEAN NOT NULL DEFAULT true,
    ca_cert            TEXT,
    description        TEXT NOT NULL DEFAULT '',
    last_tested_at     TIMESTAMPTZ,
    last_test_ok       BOOLEAN,
    last_test_message  TEXT,
    last_test_details  JSONB,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_git_providers_credential_id ON git_providers(credential_id);

-- 3. 项目关联代码托管源与独立 Webhook 密钥
ALTER TABLE projects
    ADD COLUMN IF NOT EXISTS git_provider_id UUID REFERENCES git_providers(id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS repo_full_name TEXT,
    ADD COLUMN IF NOT EXISTS webhook_secret_enc TEXT;

CREATE INDEX IF NOT EXISTS idx_projects_git_provider_id ON projects(git_provider_id);

-- 4. 执行环境镜像仓关联切换为指向 artifact_registries
ALTER TABLE execution_environments
    ADD COLUMN IF NOT EXISTS default_registry_id UUID REFERENCES artifact_registries(id) ON DELETE RESTRICT;

ALTER TABLE execution_environment_registries
    ADD COLUMN IF NOT EXISTS registry_id UUID REFERENCES artifact_registries(id) ON DELETE RESTRICT;

-- 5. 存量迁移回填：从现有 cred_type = 'registry' 自动建立同名 artifact_registries(kind = 'oci')
INSERT INTO artifact_registries (
    name, kind, endpoint, default_namespace, credential_id, tls_verify, scope, project_id, description
)
SELECT
    c.name,
    'oci',
    COALESCE(NULLIF(btrim(c.data->>'registry_host'), ''), 'docker.io'),
    COALESCE(btrim(c.data->>'namespace'), ''),
    c.id,
    CASE WHEN lower(COALESCE(c.data->>'tls_verify', 'true')) = 'false' THEN false ELSE true END,
    c.scope,
    c.project_id,
    c.description
FROM credentials c
WHERE c.cred_type = 'registry'
ON CONFLICT (name) DO NOTHING;

UPDATE execution_environments e
SET default_registry_id = ar.id
FROM artifact_registries ar
WHERE e.default_registry_credential_id = ar.credential_id
  AND e.default_registry_id IS NULL;

UPDATE execution_environment_registries eer
SET registry_id = ar.id
FROM artifact_registries ar
WHERE eer.credential_id = ar.credential_id
  AND eer.registry_id IS NULL;

-- 6. 清理旧外键列与重建主键（在所有存量回填完成且确认无 NULL 后切换）
ALTER TABLE execution_environment_registries
    ALTER COLUMN registry_id SET NOT NULL;

ALTER TABLE execution_environment_registries
    DROP CONSTRAINT IF EXISTS execution_environment_registries_pkey;

ALTER TABLE execution_environment_registries
    ADD PRIMARY KEY (environment_id, registry_id, repo_prefix);

CREATE INDEX IF NOT EXISTS idx_env_registries_registry_id
    ON execution_environment_registries(registry_id);

ALTER TABLE execution_environments
    DROP COLUMN IF EXISTS default_registry_credential_id;

ALTER TABLE execution_environment_registries
    DROP COLUMN IF EXISTS credential_id;
```

### 5.2 制品与镜像仓库资产设计（OCI + HTTP Helm 统一）

1. **与「凭据管理」的清晰职责分工**：
   - `credentials`（`cred_type = 'registry'` 或具备 `registry_auth` / `helm_repo_auth` 能力的自定义类型）：只管账密与密钥轮换，不再承担业务拓扑。
   - `artifact_registries`（受 `registry.read` / `registry.manage` 严格保护）：负责仓库协议（`oci` vs `helm_http`）、`endpoint`、匿名公共仓（`credential_id = NULL`）、一仓多账号（同一 Harbor 地址关联不同角色凭据）、自签 `ca_cert` 注入与 `is_mirror_proxy` 声明。
2. **REST API 契约（`/api/registries`）**：
   - `GET /api/registries`：支持 `kind`（`oci | helm_http`）、`scope`、`project_id`、`q` 过滤；
   - `POST /api/registries` / `PUT /api/registries/{id}` / `DELETE /api/registries/{id}`：支持内联新建并绑定 `registry` 凭据或引用已有凭据；删除前检查环境与流水线引用（命中返回 `409`）；
   - `POST /api/registries/test-draft` & `POST /api/registries/{id}/test`：`oci` 探测 Docker Registry V2 `/v2/` 鉴权握手（支持 `ca_cert`）；`helm_http` 拉取并解析 `<endpoint>/index.yaml`；
   - `GET /api/registries/{id}/references`：返回引用此仓库的执行环境及流水线列表；
   - `GET /api/registries/{id}/charts`（针对 `helm_http`）：返回 `index.yaml` 解析出的 Chart 名称与可用版本列表，供步骤表单下拉补全。
3. **Pipeline DSL 升级与向下兼容**：
   - `StepDef::KanikoBuild` / `StepDef::ContainerDeploy` / `StepDef::Shell` 新增 `registry: Option<String>`（引用 `artifact_registries.name`）；
   - `StepDef::HelmDeploy` 新增 `helm_repo: Option<String>`（自动带出 `repo_url`、凭据与 `ca_cert`，若为 `oci` 仓库则自动补全 `oci://` 路径与登录）；
   - **解析优先级**：`步骤显式 registry/helm_repo > 步骤显式 credential/registry_credential > 环境绑定仓库（按 endpoint + repo_prefix 最长前缀匹配） > 环境默认仓库`。

### 5.3 代码托管源 (`git_providers`) 与 Webhook 重构

1. **REST API 契约（`/api/git-providers`）**（受 `git_provider.read` / `git_provider.manage` 严格保护）：
   - `GET/POST /api/git-providers`、`PUT/DELETE /api/git-providers/{id}`、`GET /api/git-providers/{id}/references`；
   - `POST /api/git-providers/test-draft` & `POST /api/git-providers/{id}/test`：验证对应平台 API（GitLab `/api/v4/user`、GitHub `/user`、Gitee `/user`）连通性、TLS 与 Token 权限；
   - `GET /api/git-providers/{id}/repos?q=...`：拉取并筛选当前授权账号可见仓库（`full_name`、`http_url_to_repo`、`ssh_url_to_repo`、`default_branch`）；
   - `GET /api/git-providers/{id}/branches`：列出指定仓库分支列表（重构并保留 `/api/git/branches` 兼容）。
2. **Webhook 路由与三级验签优先级**：
   - 新增精确路由 `POST /api/webhooks/git/{provider_id}`（各代码源详情页生成专属回调 URL），同时兼容保留 `/api/webhooks/gitee`、`/api/webhooks/github`、`/api/webhooks/gitlab`。
   - **验签密钥查找顺序**：`项目独立 projects.webhook_secret_enc > 项目关联 git_providers.webhook_secret_enc > Nacos 全局 [github]/[gitlab]/[gitee].webhook_secret 回退`。
3. **`git_clone` 证书与容器化说明**：
   - 若项目关联了带 `ca_cert` 或 `tls_verify = false` 的 `git_provider`，`git_clone` 自动注入 `GIT_SSL_CAINFO` / `GIT_SSL_NO_VERIFY`；支持后续按环境配置选择本地直跑或使用工具链 `git_image` 容器执行克隆。
4. **项目新建/编辑双模式体验**：
   - **代码源选库（推荐）**：选择 `git_provider` → 搜索仓库 → 自动带出 `repo_url`、`default_branch`、`repo_full_name` 与默认凭据，并可按项目单独生成或轮换 Webhook Secret；
   - **手动 URL**：保留直接录入仓库地址与自选凭据路径。

---

## 6. P2 详细设计：统一计算与部署资源池（容器集群 + 主机资产）

P2 将主机台账、容器集群、双工作区后端与托管 Chart 版本历史合并交付，构建完整企业级计算与部署基础设施模型。

### 6.1 数据库迁移：`migrations/0022_infra_p2_compute_pool_and_workspace.sql`

```sql
-- P2: 主机与主机组资产 + execution_environments 原地升级为 container_clusters
--     + 双共享工作区后端 (object_store & kube_pvc) + helm_chart_versions + RBAC 权限迁移

-- 1. SSH 主机台账表（服务 ssh_deploy 与 docker_host SSH 节点复用）
CREATE TABLE IF NOT EXISTS ssh_hosts (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name               TEXT NOT NULL UNIQUE,
    address            TEXT NOT NULL,
    port               INTEGER NOT NULL DEFAULT 22 CHECK (port BETWEEN 1 AND 65535),
    username           TEXT NOT NULL DEFAULT 'root',
    credential_id      UUID NOT NULL REFERENCES credentials(id) ON DELETE RESTRICT,
    env_tag            TEXT NOT NULL DEFAULT 'dev',
    labels             JSONB NOT NULL DEFAULT '{}'::jsonb,
    scope              TEXT NOT NULL DEFAULT 'global' CHECK (scope IN ('global', 'project')),
    project_id         UUID REFERENCES projects(id) ON DELETE CASCADE,
    description        TEXT NOT NULL DEFAULT '',
    os_info            TEXT,
    docker_detected    BOOLEAN NOT NULL DEFAULT false,
    detected_runtime   TEXT,
    last_tested_at     TIMESTAMPTZ,
    last_test_ok       BOOLEAN,
    last_test_message  TEXT,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT ssh_hosts_scope_project_ck CHECK (
        (scope = 'global' AND project_id IS NULL) OR
        (scope = 'project' AND project_id IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS idx_ssh_hosts_credential_id ON ssh_hosts(credential_id);
CREATE INDEX IF NOT EXISTS idx_ssh_hosts_env_tag ON ssh_hosts(env_tag);
CREATE INDEX IF NOT EXISTS idx_ssh_hosts_scope_project ON ssh_hosts(scope, project_id);

-- 2. 主机组与有序成员表（支持灰度/滚动批序编排）
CREATE TABLE IF NOT EXISTS ssh_host_groups (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name               TEXT NOT NULL UNIQUE,
    env_tag            TEXT NOT NULL DEFAULT 'dev',
    description        TEXT NOT NULL DEFAULT '',
    scope              TEXT NOT NULL DEFAULT 'global' CHECK (scope IN ('global', 'project')),
    project_id         UUID REFERENCES projects(id) ON DELETE CASCADE,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT ssh_host_groups_scope_project_ck CHECK (
        (scope = 'global' AND project_id IS NULL) OR
        (scope = 'project' AND project_id IS NOT NULL)
    )
);

CREATE TABLE IF NOT EXISTS ssh_host_group_members (
    group_id           UUID NOT NULL REFERENCES ssh_host_groups(id) ON DELETE CASCADE,
    host_id            UUID NOT NULL REFERENCES ssh_hosts(id) ON DELETE RESTRICT,
    sort_order         INT NOT NULL DEFAULT 100,
    PRIMARY KEY (group_id, host_id)
);

CREATE INDEX IF NOT EXISTS idx_ssh_host_group_members_host_id ON ssh_host_group_members(host_id);

-- 3. 原地将 execution_environments 演进升级为 container_clusters
ALTER TABLE execution_environments RENAME TO container_clusters;
ALTER TABLE execution_environment_registries RENAME TO container_cluster_registries;
ALTER TABLE container_cluster_registries RENAME COLUMN environment_id TO cluster_id;

ALTER TABLE container_clusters
    ADD COLUMN IF NOT EXISTS roles TEXT[] NOT NULL DEFAULT ARRAY['build_runner', 'deploy_target']::TEXT[],
    ADD COLUMN IF NOT EXISTS ssh_host_id UUID REFERENCES ssh_hosts(id) ON DELETE RESTRICT,
    ADD COLUMN IF NOT EXISTS env_tag TEXT NOT NULL DEFAULT 'dev',
    ADD COLUMN IF NOT EXISTS labels JSONB NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS allowed_namespaces TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    ADD COLUMN IF NOT EXISTS scope TEXT NOT NULL DEFAULT 'global',
    ADD COLUMN IF NOT EXISTS project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    ADD COLUMN IF NOT EXISTS workspace_mode TEXT NOT NULL DEFAULT 'local_hostpath',
    ADD COLUMN IF NOT EXISTS workspace_config JSONB NOT NULL DEFAULT '{}'::jsonb;

-- 4. 规范化存量 kind 与 auth_mode（local_docker / remote_docker 收口为 docker_host）
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS execution_environments_kind_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS execution_environments_auth_mode_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS remote_docker_requires_host;

UPDATE container_clusters
SET auth_mode = 'local',
    kind = 'docker_host'
WHERE kind = 'local_docker';

UPDATE container_clusters
SET kind = 'docker_host'
WHERE kind = 'remote_docker';

-- 重建精确约束与分档唯一默认索引
ALTER TABLE container_clusters
    ADD CONSTRAINT container_clusters_kind_check
        CHECK (kind IN ('in_cluster_kubernetes', 'kubernetes', 'docker_host')),
    ADD CONSTRAINT container_clusters_auth_mode_check
        CHECK (auth_mode IN ('service_account', 'kubeconfig', 'local', 'none', 'tls', 'ssh', 'ssh_host')),
    ADD CONSTRAINT container_clusters_roles_check
        CHECK (cardinality(roles) > 0 AND roles <@ ARRAY['build_runner', 'deploy_target']::TEXT[]),
    ADD CONSTRAINT container_clusters_scope_project_check
        CHECK (
            scope IN ('global', 'project') AND
            ((scope = 'global' AND project_id IS NULL) OR (scope = 'project' AND project_id IS NOT NULL))
        ),
    ADD CONSTRAINT container_clusters_workspace_mode_check
        CHECK (workspace_mode IN ('local_hostpath', 'kube_pvc', 'object_store')),
    ADD CONSTRAINT container_clusters_docker_endpoint_check
        CHECK (
            kind <> 'docker_host' OR
            auth_mode = 'local' OR
            (auth_mode = 'ssh_host' AND ssh_host_id IS NOT NULL) OR
            (auth_mode IN ('none', 'tls', 'ssh') AND docker_host IS NOT NULL AND btrim(docker_host) <> '')
        );

DROP INDEX IF EXISTS execution_environments_one_default_per_tier;
DROP INDEX IF EXISTS execution_environments_one_in_cluster;

CREATE UNIQUE INDEX IF NOT EXISTS container_clusters_one_build_default_per_tier
    ON container_clusters ((CASE WHEN kind IN ('kubernetes', 'in_cluster_kubernetes') THEN 'k8s' ELSE 'docker' END))
    WHERE is_default AND 'build_runner' = ANY(roles);

CREATE UNIQUE INDEX IF NOT EXISTS container_clusters_one_in_cluster
    ON container_clusters (kind)
    WHERE kind = 'in_cluster_kubernetes';

CREATE INDEX IF NOT EXISTS idx_container_clusters_ssh_host_id ON container_clusters(ssh_host_id);
CREATE INDEX IF NOT EXISTS idx_container_clusters_scope_project ON container_clusters(scope, project_id);

-- 5. 平台托管 Helm Chart 版本历史表
CREATE TABLE IF NOT EXISTS helm_chart_versions (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    chart_id           UUID NOT NULL REFERENCES helm_charts(id) ON DELETE CASCADE,
    version            TEXT NOT NULL,
    files              JSONB NOT NULL,
    changelog          TEXT NOT NULL DEFAULT '',
    created_by         TEXT NOT NULL DEFAULT 'system',
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (chart_id, version)
);

INSERT INTO helm_chart_versions (chart_id, version, files, changelog)
SELECT id, version, files, 'migrated from initial helm_charts'
FROM helm_charts
ON CONFLICT (chart_id, version) DO NOTHING;

-- 6. 严格权限迁移：将存量 environment.read / environment.manage 迁移为 cluster.read / cluster.manage
UPDATE users
SET global_permissions = ARRAY(
    SELECT DISTINCT CASE
        WHEN p = 'environment.read' THEN 'cluster.read'
        WHEN p = 'environment.manage' THEN 'cluster.manage'
        ELSE p
    END
    FROM unnest(global_permissions) AS p
)
WHERE global_permissions && ARRAY['environment.read', 'environment.manage'];

UPDATE api_tokens
SET scopes = ARRAY(
    SELECT DISTINCT CASE
        WHEN s = 'environment.read' THEN 'cluster.read'
        WHEN s = 'environment.manage' THEN 'cluster.manage'
        ELSE s
    END
    FROM unnest(scopes) AS s
)
WHERE scopes && ARRAY['environment.read', 'environment.manage'];
```

### 6.2 P2 统一计算与部署资源池模型

```mermaid
flowchart LR
  subgraph ASSETS["统一资产关系"]
    CRED["credentials<br/>(ssh_key / kubeconfig / docker_tls / secret_kv)"]
    HOST["ssh_hosts<br/>address · port · user · os_info · docker_detected"]
    GRP["ssh_host_groups<br/>按 sort_order 排序"]
    CLU["container_clusters<br/>kind: in_cluster_kubernetes / kubernetes / docker_host<br/>roles: build_runner / deploy_target<br/>allowed_namespaces · env_tag<br/>workspace_mode: local_hostpath / object_store / kube_pvc"]
    REG["artifact_registries"]
  end

  HOST -->|credential_id| CRED
  GRP -->|members| HOST
  CLU -->|可选 ssh_host_id| HOST
  CLU -->|credential_id| CRED
  CLU -->|default / multi| REG

  subgraph CONSUME["流水线精准消费与护栏"]
    P_BUILD["顶层 build_cluster<br/>强校验 roles ∋ build_runner"]
    P_K8S["deploy / helm_deploy / health_check<br/>target_cluster 强校验 kind∈K8s ∧ roles∋deploy_target<br/>∧ namespace ∈ allowed_namespaces"]
    P_DOC["container_deploy<br/>target_cluster 强校验 kind=docker_host ∧ roles∋deploy_target"]
    P_SSH["ssh_deploy<br/>host_group / host_names 按主机独立端口与密钥执行"]
  end

  P_BUILD --> CLU
  P_K8S --> CLU
  P_DOC --> CLU
  P_SSH --> GRP
  P_SSH --> HOST
```

**四大工程收益**：
1. **零重复录入**：`ssh_hosts` 探测并标记 `docker_detected = true` 后，可在前端一键点击「纳管为 Docker 节点」，直接生成一条 `auth_mode = 'ssh_host'`、引用 `ssh_host_id` 的 `container_clusters`，IP/端口/用户/私钥全部单点维护。
2. **构建与生产彻底隔离**：生产集群仅勾选 `roles = ['deploy_target']`，无论谁填写 `build_cluster: prod-k8s` 均在静态校验与调度阶段被拒绝；专用 CI 集群仅勾选 `roles = ['build_runner']`。
3. **命名空间白名单防误删**：生产或租户共享 K8s 集群配置 `allowed_namespaces = ['app-prod', 'app-canary']`，`deploy` / `helm_deploy` / `health_check` 部署到列表外的命名空间直接拦截报错。
4. **无缝演进 P0 数据**：P0 在 `execution_environments` 上录入的 `in_cluster_kubernetes`、关联 Harbor 仓和 `image_profile` 在 P2 迁移时原地保留并自动赋予 `build_runner + deploy_target` 角色，无任何数据丢失。

### 6.3 P2 REST API 契约

| 资源域 | 端点与方法 | 权限要求 | 核心能力、参数与错误码 |
| --- | --- | --- | --- |
| **容器集群** | `GET /api/clusters`<br>`POST /api/clusters`<br>`PUT /api/clusters/{id}`<br>`DELETE /api/clusters/{id}` | `cluster.read`<br>`cluster.manage` | 列表支持 `kind` / `role` / `env_tag` / `scope` / `project_id` / `q` 过滤；新建/更新校验 `roles`、`ssh_host_id`、`allowed_namespaces`、`workspace_mode` 与 `workspace_config`；删除有引用返回 `409 Conflict` |
| **容器集群辅助** | `GET /api/clusters/capabilities`<br>`POST /api/clusters/test-draft`<br>`POST /api/clusters/{id}/test`<br>`POST /api/clusters/{id}/prepull`<br>`GET /api/clusters/{id}/pipeline-images`<br>`GET /api/clusters/{id}/references` | `cluster.read`<br>`cluster.manage` | 探测接口同步验证：`in_cluster`/`kubernetes` RBAC + `allowed_namespaces` 存在性；`docker_host`（含 `ssh_host_id`）运行时探测；以及下文 6.5 的工作区后端预检 |
| **主机台账** | `GET /api/hosts`<br>`POST /api/hosts`<br>`PUT /api/hosts/{id}`<br>`DELETE /api/hosts/{id}` | `host.read`<br>`host.manage` | 支持 `env_tag` / `scope` / `project_id` / `q` 过滤；必须关联具备 `ssh` 能力的凭据；删除被主机组或 `container_clusters.ssh_host_id` 引用时返回 `409` |
| **主机探测与纳管** | `POST /api/hosts/test-draft`<br>`POST /api/hosts/{id}/test`<br>`POST /api/hosts/{id}/promote-docker-cluster`<br>`GET /api/hosts/{id}/references` | `host.manage`（纳管同时要求 `cluster.manage`） | SSH 探测执行连通性握手、`uname -a` 写入 `os_info`、并探测 `docker` / `podman` 可用性写入 `docker_detected` 与 `detected_runtime`；`promote` 一键创建关联该主机的 `container_clusters` |
| **主机组** | `GET /api/host-groups`<br>`POST /api/host-groups`<br>`PUT /api/host-groups/{id}`<br>`DELETE /api/host-groups/{id}`<br>`POST /api/host-groups/{id}/test`<br>`GET /api/host-groups/{id}/references` | `host.read`<br>`host.manage` | 维护有序成员 `(host_id, sort_order)`；整组探测并发检测全部成员并返回逐台诊断明细 |
| **Chart 版本** | `GET /api/helm-charts/{id}/versions`<br>`GET /api/helm-charts/{id}/versions/{ver}`<br>`POST /api/helm-charts/{id}/versions`<br>`POST /api/helm-charts/{id}/rollback` | `template.read`<br>`template.manage` | 不可变版本快照列表与文件对比；发布新版本（同版本号不可重复发布，支持设为激活版本）；`rollback` 将主表默认版本指针切换至目标历史版本 |

> **API 路径平滑过渡**：`v0.3.0` 仅保留 `/api/clusters` 作为正式路由（前后端同步更新），不再保留双套 `/api/execution-environments` 控制器维护负担。

### 6.4 P2 Pipeline DSL 契约

1. **顶层构建集群**：
   - `PipelineDef` 新增 `build_cluster: Option<String>`，同时使用 `#[serde(alias = "environment")]` 兼容既有 YAML 写法。
   - 仅允许选择 `roles` 包含 `build_runner` 的集群；若选定仅有 `deploy_target` 的生产集群，静态校验 (`POST /api/pipelines/validate`) 与运行时均拒绝执行。
2. **部署步骤统一字段**：
   - `StepDef::Deploy` / `StepDef::HelmDeploy` / `StepDef::HealthCheck` 统一支持 `target_cluster: Option<String>`（`Deploy` 同步补齐 `kubeconfig_credential: Option<String>`）：
     - 目标集群解析顺序：`步骤 target_cluster > 步骤 kubeconfig_credential > 流水线 build_cluster（若为 K8s 且含 deploy_target） > 当前本集群 self.kube`；
     - 校验 `target_cluster` 必须为 K8s 类型（`in_cluster_kubernetes` / `kubernetes`）且包含 `deploy_target` 角色；
     - 若 `target_cluster` 配置了非空 `allowed_namespaces`，`namespace` 必须在白名单内，否则静态与运行期双重拦截。
   - `StepDef::ContainerDeploy` 新增 `target_cluster: Option<String>`：仅允许 `kind = 'docker_host'` 且包含 `deploy_target` 角色的集群。
   - `StepDef::SshDeploy` 新增 `host_group: Option<String>`、`host_names: Vec<String>`（原有 `credential` / `user` / `hosts` 设为可选以兼容旧写法）：解析每台主机独立 `(address, port, username, ssh_credential)`，按主机组 `sort_order` 执行滚动部署与钩子。
   - `StepDef::HelmDeploy` 锁定模板版本：使用 `chart_template` / `platform://<name>` 且传入 `version` 时，从 `helm_chart_versions` 精确提取对应版本文件包并记录至 `build_steps.metadata`。

### 6.5 双共享工作区后端设计（`WorkspaceBackend`：`object_store` + `kube_pvc`）

为同步解决「跨集群外部 K8s」与「同集群多节点高速共享」工作区问题，在 `crates/sunmao-engine/src/workspace/` 定义统一抽象：

```rust
pub enum WorkspaceMode {
    LocalHostPath,
    ObjectStore(ObjectStoreWorkspaceConfig),
    KubePvc(KubePvcWorkspaceConfig),
}
```

#### 两种远程工作区后端 `workspace_config` 规范

1. **`object_store`（S3 / MinIO，跨集群默认推荐）**：
   ```json
   {
     "endpoint": "https://minio.infra.local:9000",
     "region": "us-east-1",
     "bucket": "sunmao-workspaces",
     "prefix": "builds/",
     "credential_id": "<secret_kv 凭据 UUID: access_key / secret_key>",
     "force_path_style": true,
     "tls_verify": true,
     "ca_cert": "",
     "sync_image": "10.40.64.101:30002/sunmao/workspace-sync:latest",
     "retain_on_failure_hours": 12
   }
   ```
   - **执行流**：
     1. 控制面或前序容器步骤产出工作区文件后，压缩为 `zstd` tar 流上传至 `<prefix><build_id>/step-<order>.tar.zst`（并在数据库记录当前工作区快照 Key）。
     2. 在外部 K8s（或开启此模式的多节点 K8s）拉起 `kaniko_build` / `shell` / `helm_deploy` Pod 时，注入 `emptyDir` 卷挂载 `/workspace`，并附加轻量 `workspace-sync` `initContainer` 从对象存储流式解压恢复上下文（凭证通过临时只读 K8s Secret 注入，不落明文环境变量）。
     3. 若该 `shell` 步骤需向后续步骤传递构建产物，在主容器退出或同 Pod sidecar 机制（或按约定目录 `/workspace/.artifacts`）回传最新工作区包。

2. **`kube_pvc`（Kubernetes RWX PVC，同集群多节点免 `nodeName` 绑定）**：
   ```json
   {
     "pvc_mode": "dynamic_per_build",
     "storage_class": "nfs-csi-rwx",
     "access_mode": "ReadWriteMany",
     "size": "10Gi",
     "existing_pvc_name": "",
     "sub_path_prefix": "sunmao-builds",
     "retain_on_failure_hours": 12
   }
   ```
   - **支持两种子模式**：
     - `dynamic_per_build`（推荐）：按 `build_id` 在目标命名空间动态创建带 `sunmao.io/build-id` 标签的临时 RWX PVC（若 `git_clone` 也容器化跑在同一 K8s 集群，则全流程直接共享该 PVC，彻底免除压缩传输和单节点 `nodeName` 锁）；
     - `shared_static`：挂载预建的 `existing_pvc_name`，通过 `subPath: "<sub_path_prefix>/<build_id>"` 实现构建隔离。

3. **集群连通探测联动（`POST /api/clusters/{id}/test`）**：
   - `object_store`：在探测中校验 `endpoint` 连通性、凭据 `HeadBucket` + 测试对象 `PutObject`/`GetObject`/`DeleteObject` 完整读写删权限，以及 `sync_image` 可拉取性。
   - `kube_pvc`：验证 `storage_class` 是否存在于目标集群且支持 `ReadWriteMany`（或验证 `existing_pvc_name` 处于 `Bound` 状态）。
4. **生命周期清理与 GC**：
   - 正常成功或取消的构建在最后清理阶段立即删除临时对象或临时 PVC / 子目录；
   - 失败构建若配置 `retain_on_failure_hours > 0`，保留现场供排查，由 `worker.rs` 定时任务按 `finished_at + retain_on_failure_hours < now()` 自动扫描 GC 回收。

---

## 7. 横切设计：引用防护、实施依赖与分波次验收标准

### 7.1 全链路跨资产引用防护矩阵

删除任何基础设施资产或将作用域 `global -> project` 降级前，必须执行下表检查，命中则返回 `409 Conflict` 并附带引用来源列表：

| 目标操作 | 必须检查的下游引用方 |
| --- | --- |
| 删除 `credentials` / 作用域 `global -> project` | `projects.credential_id`、`container_clusters.credential_id`（P0-P1 为 `execution_environments.credential_id`）、`artifact_registries.credential_id`、`git_providers.credential_id`、`ssh_hosts.credential_id`、`pipelines.definition` 静态引用及 `cred:<name>.<field>` |
| 删除 `artifact_registries` / 作用域降级 | `container_clusters.default_registry_id`、`container_cluster_registries.registry_id`、`pipelines.definition`（`registry` / `helm_repo` 字段） |
| 删除 `git_providers` | `projects.git_provider_id`（接口层默认返回 `409` 并列出关联项目，传 `?detach=true` 时才置空解绑） |
| 删除 `container_clusters`（P0 为 `execution_environments`） | `pipelines.definition` 中的 `build_cluster` / `environment` / `target_cluster`（除非 `?force=true`） |
| 删除 `ssh_hosts` | `ssh_host_group_members.host_id`、`container_clusters.ssh_host_id`、`pipelines.definition` 中的 `host_names` |
| 删除 `ssh_host_groups` | `pipelines.definition` 中的 `host_group` |

### 7.2 实施波次依赖图

```mermaid
flowchart LR
  V02["已上线基线<br/>v0.2.0 统一凭据系统"] --> P0["P0（0020）<br/>1. in_cluster_kubernetes + 跨档修复<br/>2. 工具链基线 UI + 严格 RBAC + 移除 swr<br/>3. 托管 Helm Chart 临时 Secret 挂载"]
  P0 --> P1["P1（0021）<br/>1. artifact_registries 独立资产（OCI + HTTP Helm）<br/>2. git_providers 代码托管源 + 分级 Webhook"]
  P1 --> P2["P2（0022）<br/>1. ssh_hosts & ssh_host_groups 主机资产<br/>2. container_clusters 演进 + 角色/白名单/target_cluster<br/>3. 双工作区后端（object_store + kube_pvc）<br/>4. helm_chart_versions 历史版本与回滚"]
```

### 7.3 分波次验收标准（含 `node101` 实测要求）

| 波次 | 验收标准（含正向与反向拦截校验） |
| --- | --- |
| **P0** | 1. **本集群显式纳管与跨档隔离**：在 `node101` 启动后可在「容器集群」通过统一创建流程（含顶部「登记当前宿主集群」快捷预填）显式登记 `in_cluster_kubernetes`（支持编辑与删除），未登记默认构建集群时触发构建显式报错不隐式回退；可在线绑定 Harbor 仓、配 `registry_mirrors` 并通过 `SelfSubjectAccessReview` 与镜像预检；同时存在默认 `docker_host` 时，K8s 构建不会误捞 Docker `image_profile`。<br>2. **工具链与严格 RBAC**：修改 `toolchain_baseline`（如新增 `helm_images` 条目、改 `kaniko_image`）无需重启 Pod 立即生效；未显式授予 `toolchain.*` 的仅 `cluster.manage` 用户访问工具链 API 返回 `403 Forbidden`。<br>3. **`[swr]` 清理与托管 Chart**：代码库及部署模板不再包含 `SwrConfig`/`[swr]`；外部 K8s 环境通过 Secret `.tar.gz` 成功部署平台托管 `helm_charts` 且完成后无残留 Secret。 |
| **P1** | 1. **制品仓库资产化**：存量 `registry` 凭据平滑迁移为 `artifact_registries`；可在 `10.40.64.101:30002` 下建多个不同角色凭据的仓库、建匿名公共仓、建 `helm_http` 仓并成功解析 `index.yaml`；未授 `registry.*` 权限用户被 `403` 拦截。<br>2. **代码托管源与三级 Webhook**：登记自建 GitLab 或 Gitee 为 `git_provider` 并配置独立 Webhook Secret，新建项目可通过选源搜索仓库自动建项，Webhook 按 `项目 > git_provider > Nacos` 正确验签；引用中的凭据/仓库/Git 源删除返回 `409`。 |
| **P2** | 1. **主机资产与 Docker 复用**：登记 2 台主机并完成 SSH + Docker 探测，一键将其中一台纳管为 `docker_host` 集群（`auth_mode = 'ssh_host'`）；通过 `ssh_host_groups` 在 `ssh_deploy` 仅传 `host_group` 按序完成滚动部署。<br>2. **角色隔离与命名空间白名单**：仅勾选 `deploy_target` 的生产集群拒绝用作 `build_cluster`；`deploy` / `helm_deploy` / `health_check` 统一通过 `target_cluster` 部署到不同 K8s 集群，越权命名空间触发白名单拦截。<br>3. **双工作区与 Chart 版本**：分别验证 `object_store`（MinIO/S3）与 `kube_pvc`（RWX）下外部/多节点 K8s 连续执行 `git_clone` → `kaniko_build` → `helm_deploy` 且正常清理与失败保留 GC；`helm_chart_versions` 支持发布多版本、流水线锁定版本部署与回滚。<br>4. **权限迁移与严格校验**：`0022` 迁移后原 `environment.manage` 自动变为 `cluster.manage`，而无 `host.*` 权限用户访问主机管理返回 `403`。 |

---

## 8. 定稿记录与实施准入

- **定稿依据**：已合入全部 4 项确认决策（严格新 RBAC 权限、破坏性移除 `[swr]`、同步交付 `object_store` + `kube_pvc` 双工作区后端、主机资产与容器集群合并至 P2 统一交付）。
- **准入清单**：下一步进入开发时，按本基线创建 P0 阶段任务并依次实现 `migrations/0020_infra_p0_in_cluster_and_toolchain.sql` → `sunmao-shared` / `sunmao-plan` / `sunmao-engine` → `sunmao-server` → `frontend` 及部署配置清理，完成后在 `node101` 集群逐项验收 P0 清单后再推进 P1、P2。
