# 执行环境登记体验与全链路镜像治理架构设计

> 关联父项：[`#65`](https://github.com/xielforever/SunMao/issues/65) ｜ 分阶段子任务：Phase 1 [`#66`](https://github.com/xielforever/SunMao/issues/66) · Phase 2 [`#67`](https://github.com/xielforever/SunMao/issues/67) · Phase 3 [`#68`](https://github.com/xielforever/SunMao/issues/68)

---

## 1. 背景与目标

SunMao 已具备容器运行时自适应探测（Docker / Podman / `sudo` 通道，见 `docs/container-runtime-adaptive-plan.md`）、分组导航与独立「镜像仓库（`/registries`）」页面，但在生产级交付中仍存在三类断层：

1. **接入体验断层**：登记执行环境时，缺少原地调用已有 SSH 密钥生成能力（`/api/credentials/generate-ssh-key`）并展示公钥一键写入命令、宿主能力联动感知、表单结构化校验，以及草稿探测结果保存后丢失（`create` 未落库探测快照，列表仍显示「未探测」）。
2. **环境与镜像治理断层**：执行环境仅验证「宿主连通」，未关联「镜像仓库认证」与「基础/工具/构建镜像」；开源用户无法按环境定制 `kaniko_build` initContainer 的 `git_clone` 镜像、企业自研 `kaniko`/`helm`/构建镜像，或配置镜像源重写（Mirror Rewrite）；`StepDef::KanikoBuild.credential` 强绑定导致通用 YAML 难以跨环境零修改复用。
3. **离线/弱网与流水线闭环缺失**：内网隔离或私有证书场景下缺少按目标机架构生成的离线手工操作包；项目流水线 YAML 声明的静态依赖镜像与动态构建产物镜像尚未在保存/触发前纳入预检闭环。

本方案以 **生产标准、开源可定制、零供应商锁定、向后兼容** 为原则，建立 **镜像仓库（`/registries`） ↔ 执行环境（`/environments`） ↔ 项目流水线（`/projects`）** 的全链路镜像治理架构。

---

## 2. 四层职责边界与覆盖优先级

所有镜像引用、策略与仓库认证解析严格遵循 **`步骤 > 流水线 > 执行环境 > 平台全局默认`** 四级优先级：

| 层级 | 配置与代码落点 | 核心职责 | 典型场景 |
| --- | --- | --- | --- |
| **1. 平台全局默认** | Helm `values.yaml` / `ExecutorConfig`（`config/default.toml`） | 开源开箱默认工具镜像（`git_image: alpine/git:latest`、`kaniko_image: gcr.io/kaniko-project/executor:v1.23.2`、`helm_image: alpine/helm:3.17.3`、`shell` 默认 `alpine:3.19` 可配置化），零私有仓库硬编码 | 开源用户首次部署即用 |
| **2. 镜像仓库** | `/registries`（基于 `credentials` 扩展） | **只管仓库连接与鉴权**：Registry 域名、可选 `repo_prefix` 作用域、认证方式（`anonymous` 匿名公开 / `docker_registry` 账号密码 / `swr_auth`）、TLS 校验选项（`tls_verify` / `ca_cert`）、全局或项目作用域、独立连通测试（`POST /api/credentials/{id}/test`） | 集中维护 Harbor / GHCR / SWR 账号、TLS 策略与密钥轮换 |
| **3. 执行环境** | `/environments`（`execution_environments` + 关联表） | **管宿主与该环境的镜像策略**：绑定默认仓与多仓库列表（按 `(registry_host, repo_prefix)` 自动匹配）、环境级 `image_profile`（`image_auth_policy`、默认 `pull_policy`、基础镜像槽位、别名与 Mirror 重写）、Preflight 预检 | 生产机房走内网 Harbor + 自研构建镜像；隔离机房走纯离线模式 |
| **4. 项目流水线 / 模板** | 流水线 YAML / `/templates` | **管具体业务镜像**：声明业务构建/部署镜像；`kaniko_build.credential` 改为可选，与 `container_deploy`/`helm_deploy` 的 `registry_credential` 一样在留空时自动按镜像域名继承环境绑定仓库 | 同一套通用 YAML 跨测试/生产环境零修改复用 |

> **与现有代码对齐说明**：
> - `/registries` 当前复用 `credentials` 表（过滤 `swr_auth` / `docker_registry`）。Phase 1 保持单表平滑演进：在 `data` JSONB 扩展可选字段（`auth_mode`、`tls_verify`、`ca_cert`、`repo_prefix`）并新增测试接口，不破坏既有加密字段逻辑（`crypto::encrypt_sensitive_fields`）；后续如扩展仓库元信息再考虑独立 `registries` 表。
> - 当前引擎中，Docker 档与 Kubernetes 档的镜像构建统一步骤类型为 `kaniko_build`（Docker 档由 `runner.rs` 映射至 `sunmao_plan::plan_image_build`）。Phase 1 需同步放宽 `StepDef::KanikoBuild.credential` 为 `Option<String>`，并对齐 `PipelineDef::validate()`、`validate_pipeline_credentials()` 与前端 `stepConfig.tsx`。
> - 现行 `git_clone` 步骤在控制面宿主直接调用 `git` CLI，而 `kaniko_build` 的 `git-clone` initContainer 使用 `executor.git_image`；环境槽位 `git_clone_image` 优先作用于 `kaniko_build` initContainer（以及后续容器化 `git_clone` 模式）。

---

## 3. 核心机制设计

### 3.1 镜像来源判定与凭证自动匹配

引擎在解析任意镜像引用（如 `nginx:alpine`、`alpine/git:latest` 或 `harbor.corp.local:8443/ci/go-builder:1.23@sha256:...`）时，按确定性流水线执行：

```mermaid
flowchart TD
    A["输入原始镜像引用 & 步骤显式 registry_credential"] --> B["1. 引用规范化: 拆解 (host, repo, tag/digest)"]
    B --> C{"是否启用离线检查<br/>(local_only 或 pull_policy=never)?"}
    C -- 是 --> D["先按原名 + 别名后镜像检查本地缓存<br/>不强制要求命中 Mirror 前缀"]
    C -- 否 --> E["2. 匹配 image_aliases"]
    E --> F{"步骤是否显式指定<br/>registry_credential?"}
    F -- 是 --> G{"显式凭证 host 等于<br/>原始镜像 host?"}
    G -- 是 --> G1["跳过 Mirror 重写<br/>直连源仓并使用显式凭证鉴权"]
    G -- 否 --> G2["允许 Mirror 重写<br/>使用显式凭证对目标仓鉴权"]
    F -- 否 --> H["3. 应用 registry_mirrors 前缀重写"]
    H --> I{"环境 image_auth_policy?"}
    I -- explicit --> J["拦截报错: 生产强制鉴权模式缺失显式凭证"]
    I -- public --> K["匿名拉取 (不注入凭据)"]
    I -- auto_by_domain --> L["4. 按 (registry_host, repo_prefix) 最长前缀匹配<br/>-> 环境默认仓库 -> 匿名拉取"]
```

核心规则如下：

1. **引用规范化**：
   - 拆解为 `(registry_host, repository, reference)`，同时保留 `:port`、多层路径及 `@sha256:<64hex>` 不可变摘要。
   - 无域名短镜像名默认归属 `docker.io`：单段名（如 `nginx:alpine`）规范化为 `docker.io/library/nginx:alpine`；双段名（如 `alpine/git:latest`）规范化为 `docker.io/alpine/git:latest`。
2. **别名与 Mirror 重写（含显式凭证冲突保护）**：
   - 先匹配环境 `image_aliases`（如 `go` → `harbor.corp/ci/golang:1.23-corp`），再按 `registry_mirrors` 执行仓库前缀重写（如 `docker.io` → `harbor.corp/proxy-dockerhub`）。
   - **显式凭证优先保护**：当步骤显式指定 `registry_credential` 且该凭证的 `registry_host` 等于原始镜像域名（例如显式传了 `ghcr.io` 私有 Token）时，**跳过对该镜像的 `registry_mirrors` 重写**，避免把源仓凭据错误发送到代理仓导致 `401` 或凭据泄露；仅当未指定凭证或显式凭证本身指向 Mirror 目标仓域名时才执行重写。
   - **离线模式兼容**：当 `image_auth_policy = local_only` 或有效 `pull_policy = never` 时，目标机预先 `load` 的通常是原始引用或已别名化引用，本地 `image inspect` 优先检查原始/别名引用及 Mirror 重写引用，避免 Mirror 重写掩盖本地已导入镜像。
3. **来源与鉴权判定（`image_auth_policy`，4 种模式）**：
   - `local_only`（离线预装）：不登录、不拉取，只校验目标机 `image inspect` 本地存在。
   - `public`（公开匿名）：不注入凭据直接拉取；遇 Docker Hub `429` 限流或超时时在诊断结果中明确提示配置 Mirror 或认证账号。
   - `auto_by_domain`（默认）：优先级 **`步骤显式 registry_credential > 环境关联仓库中按 (registry_host, repo_prefix) 最长前缀匹配（同优先级按绑定顺序） > 环境 default_registry_credential_id > 匿名拉取`**。支持同一 Registry 域名下按命名空间前缀（如 `harbor.corp/team-a` 与 `harbor.corp/team-b`）或用途（pull/push）绑定不同凭证。
   - `explicit`（强制鉴权）：对未命中步骤显式凭证或环境显式绑定仓库的镜像直接拦截，防止生产环境误从公网匿名拉取同名镜像。

### 3.2 环境级 Image Profile 与关系完整性

在数据库层向后兼容扩展执行环境（存量环境全部使用安全默认值，且遵循 `migrations/*.sql` 0 CRLF 与幂等要求）：

1. **`execution_environments` 新增列**：
   - `default_registry_credential_id`（`UUID NULL REFERENCES credentials(id) ON DELETE RESTRICT`）：环境默认镜像仓库凭证（仅允许绑定 `global` 作用域的 `swr_auth` / `docker_registry`）。
   - `image_profile`（`JSONB NOT NULL DEFAULT '{}'::jsonb`）：结构化镜像治理策略配置。
2. **多仓库关联表 `execution_environment_registries`**（替代无外键保护的 JSONB 数组）：
   - 字段：`(environment_id UUID REFERENCES execution_environments(id) ON DELETE CASCADE, credential_id UUID REFERENCES credentials(id) ON DELETE RESTRICT, repo_prefix TEXT NOT NULL DEFAULT '', priority INT NOT NULL DEFAULT 100, PRIMARY KEY (environment_id, credential_id, repo_prefix))`。
   - **安全与引用完整性**：
     - 与 `environments.rs` 现有规则一致，执行环境仅允许绑定 `scope = 'global'` 的凭证。
     - `credentials::update_scope`（将 `global` 降级为 `project`）与 `credentials::remove` 必须检查凭证是否仍被 `execution_environments.default_registry_credential_id` 或 `execution_environment_registries` 引用，命中则返回 `409 Conflict`。
     - 普通项目成员在流水线编辑器查看环境继承的仓库时，仅返回脱敏摘要（凭证名称、`registry_host`、`repo_prefix`），不暴露全局凭证列表或明文凭据；实际构建注入时仍由 `runner.rs` 统一写入 `record_credential_audit`。
3. **`image_profile` 配置结构与优先级**：

   ```json
   {
     "image_auth_policy": "auto_by_domain",
     "pull_policy": "if_not_present",
     "git_clone_image": "harbor.corp/ci/git:2.45",
     "kaniko_image": "harbor.corp/ci/kaniko-executor:v1.23.2",
     "helm_image": "harbor.corp/ci/alpine-helm:3.17.3",
     "default_build_image": "harbor.corp/ci/builder:latest",
     "default_runtime_image": "harbor.corp/ci/alpine:3.20",
     "image_aliases": {
       "alpine:3.19": "harbor.corp/ci/alpine:3.20"
     },
     "registry_mirrors": {
       "docker.io": "harbor.corp/proxy-dockerhub"
     },
     "required_images": [
       "harbor.corp/ci/alpine:3.20"
     ]
   }
   ```

   - **`pull_policy` 合并规则**：`StepDef` 显式声明（如 `container_deploy.pull_policy` 非空）> `image_profile.pull_policy`（默认 `if_not_present`）；若环境开启 `never`（纯离线保护），除 `always` 被显式拦截或警告外默认禁止外网拉取。
   - **缓存失效**：扩展 `environments.rs` 中的 `connection_config_changed()`，当 `default_registry_credential_id`、关联仓库列表或 `image_profile` 变更时，同步重置上次镜像预检状态，避免列表保留过时的全绿诊断。
   - **Kubernetes 命名空间与多仓库合并 Pull Secret**：
     - 修复 `runner.rs` 中 `lookup_and_create_swr_secret` 硬编码写入 `executor.build_namespace` 的限制，改为写入当前生效环境的目标命名空间（`ext_namespace.unwrap_or(build_namespace)`）。
     - 为 `kaniko_build`（挂载 `/kaniko/.docker/config.json`）及 `kaniko_build`/`shell`/`helm_deploy` 临时 Pod 挂载 `imagePullSecrets` 时，将**当前环境所有已绑定关联仓库 + 步骤显式凭证**按 `registry_host` 键合并生成同一份多 `auths` 条目的临时 `dockerconfigjson`（同域名下步骤显式凭证覆盖环境凭证），一次覆盖工具镜像拉取、`Dockerfile FROM` 基础镜像拉取与 `destination` 推送三个场景；构建结束或取消时连同临时 Secret 一并清理。

### 3.3 无法自动完成时的「人工兜底闭环」与多运行时差异

为兼容现有 `EnvDiagnostics.checks`（`EnvDiagnosticCheck.status` 为 `ok | warn | fail | skip`），在 `EnvDiagnostics` 中新增独立字段 `image_checks` 承载逐项镜像诊断，使用四级就绪状态：

- `READY`（绿）：目标执行器本地已缓存就绪（纯离线无外网同样通过）。
- `PULLABLE`（青）：仓库登录与轻量远端 manifest 探测通过（支持由用户显式触发「预拉取缺失镜像」，与快速连通测试解耦）。
- `ACTION_REQUIRED`（红）：网络阻断 / 自签 CA 未信任 / `401` 鉴权失败 / `429` 限流，按错误分类自动输出可一键复制的手工操作包：
  - **离线导入**：根据预检 `SSH_PREFLIGHT_SCRIPT` 采集的目标机 `uname -m`（映射为 `linux/amd64` / `linux/arm64` 等），生成带 `--platform` 的有网机 `docker pull --platform <arch> <img\> && docker save -o <tar> <img\>` → `scp` → 目标机 `docker/podman load -i <tar>` 命令。
  - **自签证书**：Docker 写入 `/etc/docker/certs.d/<host>/ca.crt`；Podman Rootful 写入 `/etc/containers/certs.d/<host>/ca.crt`（Rootless 写入 `~/.config/containers/certs.d/<host>/ca.crt`），并按需提示 `/etc/containers/registries.conf` 的 Mirror / `insecure` 配置。
  - **K8s 拉取密钥**：生成 `kubectl -n <ns> create secret docker-registry ...` 命令，并提示在执行环境绑定对应仓库凭证或配置 `executor.image_pull_secret`。
- `SKIPPED`（灰）：按策略跳过（如动态产物镜像或未启用镜像检查）。

**多执行器 TLS 能力边界与性能保护**：
- **`tls_verify` / `ca_cert` 运行时差异**：控制面 HTTP `/v2/` 连通测试（`POST /api/credentials/{id}/test`）、**Podman CLI**（支持 `--cert-dir` / `--tls-verify=false`）以及 **Kaniko**（支持 `--registry-certificate` / `--skip-tls-verify`）可直接消费仓库凭证中的 `ca_cert` / `tls_verify`；**Docker CLI** 本身不支持通过命令行临时传 CA 或关闭 TLS 校验，因此 Docker 宿主遇到 x509 证书错误时直接走上述手工兜底命令包引导写入 `/etc/docker/certs.d/<host>/ca.crt`。
- 同步 `/test` 接口只执行只读 `image inspect` 与轻量 manifest/auth 探测（受严格超时保护），不直接在同步 HTTP 请求内执行大镜像 `docker pull`；「缺失时自动预拉取」通过独立异步操作或受限并发队列执行。
- 运维手工处理完成后，点击 **「重新确认」** 触发只读复检，命中本地缓存或仓库登录即转绿落库。
- 对外部托管 Kubernetes 集群，因无法直接扫描工作节点 `containerd` 本地缓存，预检聚焦于 **Registry 连通性、TLS 信任与 `imagePullSecrets` 可创建/可用性**，不将 K8s 节点层缓存误判为 `READY`。

### 3.4 项目流水线镜像的「动静分离」预检

尊重 `crates/sunmao-plan` 零外部依赖的纯计算定位（目前 `sunmao-plan/Cargo.toml` 无第三方及 `sunmao-shared` 依赖）：
- **第一阶段（`sunmao-shared`）**：在 `PipelineDef` 新增 `referenced_image_specs()`（与现有 `referenced_credential_names()` 同源），递归扫描 `steps` 与 `post`（`always` / `on_success` / `on_failure`）及 `for_each` / `if` / `while` 控制流，结合 `pipeline.env` 与 `params[].default` 做一次静态变量展开后，提取各步骤的镜像引用（覆盖 `kaniko_build` 的 `destination`/`kaniko_image`/`git_image`、`shell` 的 `image`、`container_deploy` 的 `image`、`deploy` 的 `image_overrides[].image`、`helm_deploy` 的 `helm_image`/`helm_version`/`oci://` Chart）并转换为纯结构体传给 `sunmao-plan`。
- **第二阶段（`sunmao-plan`）**：提供纯函数 `analyze_pipeline_images(specs, env_profile)` 执行规范化、别名/Mirror 重写、仓库凭证匹配与动静分离判定：

| 类别 | 识别规则 | 预检动作 |
| --- | --- | --- |
| **静态依赖镜像** | `kaniko_build` 所需的 `git_image`/`kaniko_image`、`shell` 默认或显式镜像、`container_deploy` 固定镜像、`helm_deploy` 执行镜像与固定 `oci://` Chart | 校验宿主机本地缓存或远端 manifest 可达；缺失时支持触发预拉取或生成带目标架构的离线 `save/load` 命令 |
| **动态产物镜像** | 静态展开 `env` 与 `params.default` 后仍含 `${VAR}` 模板变量的镜像，或 `kaniko_build.destination` 以及后续紧邻消费该产物的 `deploy.image_overrides` / `container_deploy` | **不要求构建前已存在**；仅校验目标 Registry 域名、TLS 证书与登录/推送凭证有效性 |

---

## 4. 界面落点与生产使用路径

### 4.1 登记执行环境抽屉（`/environments`）
- 由 `620px` Modal 升级为 **右侧 `Drawer`（`width={680}`）**，固定底部 Footer：左侧常驻「测试连接与镜像确认」，右侧常驻「取消 / 保存并测试」。
- **分区 1（基础与宿主连接）**：3 张可视化类型卡片（远程容器主机 Docker·Podman / 外部 K8s / 本地 Docker，结合 `/api/execution-environments/capabilities` 标注不可用项）；`DOCKER_HOST` 结构化/URI 双模式输入与实时校验；SSH 认证支持 **原地一键生成 Ed25519 密钥**（调用已有 `POST /api/credentials/generate-ssh-key`）并内联展示 `install_command`；诊断卡片支持「一键采纳推荐通道」。
- **分区 2（镜像仓库与定制镜像，可折叠）**：默认/关联镜像仓库（按域名/前缀排序）、拉取策略与鉴权策略、自定义镜像槽位 & Mirror 映射、需预检镜像清单（支持 **「从关联流水线自动汇总」** 及导出 **按目标机架构生成的批量离线迁移脚本**）。
- **草稿探测落库闭环**：点击「保存并测试」由前端串联保存后立即触发 `POST /api/execution-environments/{id}/test`（或由服务端在带 `probe=true` 保存事务内复验落库），绝不直接信任客户端回传的未校验诊断 JSON，从根因消除「新建后列表仍显示未探测」问题。

### 4.2 流水线编辑器与触发弹窗（`PipelineEditor` / `PipelineDetail`）
- **保存前预检**：扩展 `POST /api/pipelines/validate` 返回静态镜像分析摘要，`PipelineEditor` 展示 `步骤 → 原始镜像 → 环境重写后实际镜像 → 命中仓库凭证（脱敏名称） → 就绪态`，缺凭证或离线缺镜像即时提示。
- **触发前轻量提示**：`PipelineDetail` 触发弹窗中若目标环境异常或解析出的仓库凭证缺失，展示非阻塞黄色风险提示。

### 4.3 三类典型用户路径
- **开源公网快速上手**：仅填分区 1 宿主连接 → 原地生成 SSH 密钥并写入目标机 → 测试连通 → 保存并落库状态。
- **企业私有仓 + 自研构建镜像**：先在 `/registries` 配 Harbor（含 TLS 选项与连通测试）→ 登记环境时勾选关联 Harbor、配 `registry_mirrors` 与自研 `kaniko_image`/`default_build_image` → 预检验证登录与自研镜像 → 所有流水线零 `credential` 配置自动继承。
- **纯离线隔离机房**：`image_auth_policy` 选 `local_only` / `pull_policy` 选 `never` → 点击「从关联流水线汇总」导出带 `--platform` 的批量 `pull + save / load` 脚本 → 手工导入后点「重新确认」全绿放行。

---

## 5. 生产级安全、工程红线与非目标

1. **零宿主污染与双侧凭据隔离**：
   - **控制面侧**（`local_docker`、`docker_socket`、`tls`、`none`）：所有 `login` / `pull` / `push` 必须通过 `DockerAuthContext` 注入每次探测/构建独立的临时 `DOCKER_CONFIG` 目录（权限 `0700`），结束由 RAII `Drop` 立即销毁，绝不改写服务端宿主 `~/.docker/config.json`。
   - **远端 `ssh_cli_*` 目标机侧**：因本地 `DOCKER_CONFIG` 无法透传 SSH 会话（且 `sudo -n` 默认启用 `env_reset`），远端执行需在目标机通过 `mktemp -d`（权限 `0700`）创建隔离认证目录/文件，Docker 统一使用 CLI 参数 **`docker --config <tmp>`**（彻底绕过 `sudo env_reset`），Podman 使用 **`--authfile <tmp>/auth.json`**，并在远端命令内挂载 `trap` 清理（`sudo` 通道使用 `trap 'sudo -n rm -rf <tmp> 2>/dev/null || rm -rf <tmp>' EXIT`），保障无论成功、失败、超时或 root 属主文件均即时销毁，绝不污染远端 `~/.docker/config.json` 或 `containers/auth.json`。
   - **日志脱敏**：所有命令行参数禁用明文密码（仅走 `--password-stdin`），日志与诊断输出均经 `SecretMasker` 与正则脱敏。
2. **严格白名单校验防注入**：镜像名、Registry 域名、Mirror 前缀均经后端白名单校验，命令一律通过 `argv` 参数数组与 POSIX 单引号安全转义传递；正则需明确兼容端口（`:5000`）、多层仓库路径（`org/sub/app`）、`@sha256:[0-9a-f]{64}` 不可变摘要以及静态校验阶段合法的 `${VAR}` 占位符。
3. **全链路可观测与审计**：构建日志首行打印完整镜像解析链（如 `[image] resolved alpine/git:latest -> harbor.corp/proxy/alpine/git:latest (cred=harbor-corp, policy=if_not_present)`），环境绑定、仓库测试与运行时自动匹配到的全局凭证均写入 `audit_logs`。
4. **向后兼容与迁移规范**：新增字段全部可空或提供开源安全默认值；所有 `migrations/*.sql` 严格保持 LF（0 CRLF）与幂等性。
5. **非目标与已知限制（Phase 1–3 边界）**：
   - Phase 1–3 不在控制面解析用户代码仓 `Dockerfile` 内的 `FROM` 基础镜像（离线环境可通过 `required_images` 显式补充基础镜像）。
   - `ssh_cli_*` 模式延续现有限制，不支持本地上下文 `kaniko_build`（需切换到 `docker_socket` 或 Kubernetes Kaniko）。
   - 外部托管 Kubernetes 集群不支持直接探测节点本地 `containerd` 层缓存。

---

## 6. 分阶段实施追踪与可脚本化验收

| 阶段 | Issue | 范围 | 自动化验证与回滚要点 | 状态 |
| --- | --- | --- | --- | --- |
| Epic | [`#65`](https://github.com/xielforever/SunMao/issues/65) | 全链路架构总控 | `cargo test --workspace -j 1` + `npm --prefix frontend run build` + 端到端回归脚本 | Open |
| Phase 1 | [`#66`](https://github.com/xielforever/SunMao/issues/66) | 登记 Drawer 重构、原地 SSH 密钥生成与保存落库、`/registries` TLS/连通测试、环境-仓库关联表与外键保护、`registry_login` 预检、引擎与 K8s 多仓合并 Secret 凭证继承、`docker --config`/`--authfile` 隔离 | 校验 SQL 0 CRLF；单测覆盖凭证删除/降级 `409` 拦截、跨项目作用域隔离、远端临时认证目录清理与 `KanikoBuild` 可选凭证解析；无配置环境默认行为不变可无缝回滚 | 已完成（`PR #69` 已合入 `main@eca2106`，CCE Helm Rev `24` 验收通过） |
| Phase 2 | [`#67`](https://github.com/xielforever/SunMao/issues/67) | 环境级 `image_profile`（含 `kaniko_image`/`helm_image`/`git_clone_image`）、Mirror 重写（含显式凭证冲突保护）、4 种鉴权与拉取策略、目标架构识别与异步预拉取/离线兜底包 | 单测覆盖规范化（`library/`、`:port`、`@sha256`）、`local_only` 不被 Mirror 遮蔽、显式凭证免重写、`image_auth_policy` 与 `(host, prefix)` 匹配矩阵；`image_profile` 变更自动失效旧预检状态 | 已完成（`PR #74` 已合入 `main@611def1`，CCE Helm Rev `25` 验收通过） |
| Phase 3 | [`#68`](https://github.com/xielforever/SunMao/issues/68) | `sunmao-shared` 镜像提取 + `sunmao-plan` 动静分离分析、`/pipelines/validate` 扩展、`PipelineEditor` 预检视图与触发告警、批量离线迁移脚本导出 | 单测覆盖控制流（`for_each`/`if`/`while`/`post`）递归提取、静态变量展开与动态产物免误报；前后端构建零错误并补齐脚本化验收阶段 | 已编码并完成本地单测与构建，待 CCE 验证后合入 `main` |
