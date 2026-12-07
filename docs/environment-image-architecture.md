# 执行环境登记体验与全链路镜像治理架构设计

> 关联父项：[`#65`](https://github.com/xielforever/SunMao/issues/65) ｜ 分阶段子任务：Phase 1 [`#66`](https://github.com/xielforever/SunMao/issues/66) · Phase 2 [`#67`](https://github.com/xielforever/SunMao/issues/67) · Phase 3 [`#68`](https://github.com/xielforever/SunMao/issues/68)

---

## 1. 背景与目标

SunMao 已具备容器运行时自适应探测（Docker / Podman / sudo 通道）与分组导航、独立「镜像仓库（`/registries`）」页面，但在生产级交付中仍存在三类断层：

1. **接入体验断层**：登记执行环境时，缺少 SSH 密钥原地生成与公钥一键写入、宿主能力感知、表单结构化校验，以及草稿探测结果保存后丢失（列表仍显示「未探测」）。
2. **环境与镜像治理断层**：执行环境只验证「宿主连通」，未关联「镜像仓库认证」与「基础/工具/构建镜像」；开源用户无法按环境定制 `git_clone` 镜像、企业自研构建镜像或镜像源重写（Mirror Rewrite）。
3. **离线/弱网与流水线闭环缺失**：内网隔离或私有证书场景下缺少可复制的手工兜底操作包；项目流水线 YAML 声明的静态依赖镜像与动态构建产物镜像尚未在保存/触发前纳入预检闭环。

本方案以 **生产标准、开源可定制、零供应商锁定、向后兼容** 为原则，建立 **镜像仓库（`/registries`） ↔ 执行环境（`/environments`） ↔ 项目流水线（`/projects`）** 的全链路镜像治理架构。

---

## 2. 四层职责边界与覆盖优先级

所有镜像与仓库认证解析严格遵循 **`步骤 > 流水线 > 执行环境 > 平台全局默认`** 四级优先级：

| 层级 | 配置落点 | 核心职责 | 典型场景 |
| --- | --- | --- | --- |
| **1. 平台全局默认** | Helm `values.yaml` / Server 配置 | 开源开箱默认工具镜像（如 `alpine/git:latest`、`alpine:3.20`），零私有仓库地址硬编码 | 开源用户首次部署即用 |
| **2. 镜像仓库** | `/registries` | **只管仓库连接与鉴权**：Registry 域名、认证方式（匿名公开 / 账号密码 / SWR）、作用域、TLS 校验选项、独立连通测试 | 集中维护 Harbor / GHCR / SWR 账号与密钥轮换 |
| **3. 执行环境** | `/environments` | **管宿主与该环境的镜像策略**：关联多个仓库（按域名自动匹配 + 默认仓）、自定义基础镜像槽位、Mirror 重写、拉取策略与 Preflight 预检 | 生产机房走内网 Harbor + 自研构建镜像；隔离机房走离线模式 |
| **4. 项目流水线 / 模板** | 流水线 YAML / `/templates` | **管具体业务镜像**：声明业务构建/部署镜像；未显式写 `registry_credential` 时自动按镜像域名继承环境绑定仓库 | 同一套通用 YAML 跨测试/生产环境零修改复用 |

---

## 3. 核心机制设计

### 3.1 镜像来源判定与凭证自动匹配

引擎在解析任意镜像引用（如 `harbor.corp.local/ci/go-builder:1.23` 或 `nginx:alpine`）时，按确定性流程执行：

1. **引用规范化**：拆解 `(registry_host, repository, tag/digest)`；无域名短镜像名默认归属 `docker.io`。
2. **别名与 Mirror 重写**：先匹配环境 `image_aliases`（如 `go` → `harbor.corp/ci/golang:1.23-corp`），再按 `registry_mirrors` 执行仓库前缀重写（如 `docker.io` → `harbor.corp/proxy-dockerhub`）。
3. **来源与鉴权判定（4 种模式）**：
   - `local_only`（离线预装）：不登录、不拉取，只校验目标机 `image inspect` 本地存在。
   - `public`（公开匿名）：不注入凭据直接拉取；遇 Docker Hub 429 限流或超时时明确提示配置 Mirror 或认证账号。
   - `auto_by_domain`（默认）：优先级 `步骤显式 registry_credential > 环境绑定仓库中按 registry_host 精确匹配 > 环境默认仓库 > 公开匿名`。
   - `explicit`（强制鉴权）：未命中显式凭证直接拦截，防止生产环境误拉公网同名镜像。

### 3.2 开源可定制：环境级 Image Profile

在 `execution_environments` 表扩展可选字段（向后兼容，存量环境全部使用安全默认值）：

- `default_registry_credential_id`（`UUID NULL`）：环境默认镜像仓库凭证（仅允许 `swr_auth` / `docker_registry`）。
- `registry_credential_ids`（`JSONB` 数组）：环境关联的多个镜像仓库凭证，供按域名自动匹配。
- `image_profile`（`JSONB`）：
  - `pull_policy`：`if_not_present`（默认）｜ `always` ｜ `never`（纯离线模式）
  - `git_clone_image`：覆盖 `git_clone` 步骤默认镜像
  - `default_build_image`：容器构建步骤未指定镜像时的默认构建镜像
  - `default_runtime_image`：默认运行/探活基础镜像
  - `image_aliases`：语义名/标准镜像到企业自研加固镜像的映射表
  - `registry_mirrors`：上游 Registry 域名到内网代理仓前缀的映射表
  - `required_images`：管理员声明或从关联流水线汇总的必检静态镜像清单

### 3.3 无法自动完成时的「人工兜底闭环」

预检诊断卡片（`diagnostics.checks`）将 `registry_login` 与逐项 `image_check` 纳入统一四级状态：

- `READY`（绿）：本地已缓存就绪（纯离线无外网同样通过）。
- `PULLABLE`（青）：仓库登录通过且远端 manifest 可达（支持勾选「缺失时自动预拉取」）。
- `ACTION_REQUIRED`（红）：网络阻断 / 自签 CA 未信任 / 401 鉴权失败 / 429 限流，自动输出可一键复制的手工操作包：
  - **离线导入**：有网机 `docker pull <img\> && docker save -o <tar> <img\>` → `scp` → 目标机 `docker/podman load -i <tar>`。
  - **自签证书**：写入 `/etc/docker/certs.d/<host>/ca.crt` 或 `/etc/containers/registries.conf` 的精确命令。
  - **K8s 拉取密钥**：`kubectl -n <ns> create secret docker-registry ...` 命令。
- `SKIPPED`（灰）：按策略跳过。

运维手工处理完成后，点击 **「重新确认」** 触发只读复检，命中本地缓存或仓库登录即转绿落库。

### 3.4 项目流水线镜像的「动静分离」预检

在 `sunmao-plan` 中提供 `extract_pipeline_images(definition, env)` 静态分析器，避免对构建期才会产出的镜像产生误报：

| 类别 | 识别规则 | 预检动作 |
| --- | --- | --- |
| **静态依赖镜像** | `git_clone`、`shell`/容器步骤构建镜像、无模板变量的固定部署镜像 | 校验宿主机本地缓存或远端 manifest 可达；缺失时给出预拉取或离线 `save/load` 命令 |
| **动态产物镜像** | 含 `${VAR}` 模板变量（如 `${COMMIT_SHA}`）的镜像，或 `image_build` 推送目标镜像 | **不要求构建前已存在**；仅校验目标 Registry 域名、TLS 证书与登录/推送凭证有效性 |

---

## 4. 界面落点与生产使用路径

### 4.1 登记执行环境抽屉（`/environments`）
- 由 620px Modal 升级为 **右侧 `Drawer`（`width={680}`）**，固定底部 Footer：左侧常驻「测试连接与镜像确认」，右侧常驻「取消 / 保存并测试」。
- **分区 1（基础与宿主连接）**：3 张可视化类型卡片（远程容器主机 Docker·Podman / 外部 K8s / 本地 Docker，结合 `/capabilities` 标注不可用项）；`DOCKER_HOST` 结构化/URI 双模式输入与实时校验；SSH 认证支持 **原地一键生成 Ed25519 密钥** 并内联展示单行写入命令；诊断卡片支持「一键采纳推荐通道」。
- **分区 2（镜像仓库与定制镜像，可折叠）**：关联镜像仓库、拉取策略、自定义镜像槽位 & Mirror 映射、需预检镜像清单（支持 **「从关联流水线自动汇总」** 及导出 **批量离线迁移脚本**）。

### 4.2 流水线编辑器与触发弹窗（`PipelineEditor` / `PipelineDetail`）
- **保存前预检**：`PipelineEditor` 展示 `步骤 → 原始镜像 → 环境重写后实际镜像 → 命中仓库凭证 → 就绪态`，缺凭证或离线缺镜像即时提示。
- **触发前轻量提示**：`PipelineDetail` 触发弹窗中若目标环境异常或解析出的仓库凭证缺失，展示非阻塞黄色风险提示。

### 4.3 三类典型用户路径
- **开源公网快速上手**：仅填分区 1 宿主连接 → 原地生成 SSH 密钥并写入目标机 → 测试连通 → 保存并落库状态。
- **企业私有仓 + 自研构建镜像**：先在 `/registries` 配 Harbor → 登记环境时勾选关联 Harbor、配 `registry_mirrors` 与 `default_build_image` → 预检验证登录与自研镜像 → 所有流水线自动继承。
- **纯离线隔离机房**：拉取策略选 `never` → 点击「从关联流水线汇总」导出批量 `pull + save / load` 脚本 → 手工导入后点「重新确认」全绿放行。

---

## 5. 生产级安全与工程红线

1. **零宿主污染与零凭据泄露**：目标机执行 `login` / `pull` 必须使用每次探测/构建独立的临时 `DOCKER_CONFIG` 目录（权限 `0700`），结束立即销毁，绝不改写宿主机 `~/.docker/config.json`；所有日志与诊断输出经过脱敏。
2. **严格白名单校验防注入**：镜像名、Registry 域名、Mirror 前缀均经后端白名单正则校验，命令一律通过 argv 参数数组传递。
3. **全链路可观测与审计**：构建日志首行打印完整镜像解析链（如 `[image] resolved alpine/git:latest -> harbor.corp/proxy/alpine/git:latest (cred=harbor-corp, policy=if_not_present)`），环境与镜像仓变更全部写入审计日志。
4. **向后兼容**：新增字段全部可空或提供开源安全默认值，不破坏既有环境与流水线 YAML。

---

## 6. 分阶段实施追踪

| 阶段 | Issue | 范围 | 状态 |
| --- | --- | --- | --- |
| Epic | [`#65`](https://github.com/xielforever/SunMao/issues/65) | 全链路架构总控 | Open |
| Phase 1 | [`#66`](https://github.com/xielforever/SunMao/issues/66) | 登记 Drawer 重构、原地 SSH 密钥生成、默认/关联镜像仓绑定与 `registry_login` 预检、引擎凭证继承 | 待实施（分支 `feat/env-onboarding-phase1` 已创建） |
| Phase 2 | [`#67`](https://github.com/xielforever/SunMao/issues/67) | 开源镜像定制槽位、Mirror 重写、拉取策略与离线/弱网人工兜底预检 | 待实施 |
| Phase 3 | [`#68`](https://github.com/xielforever/SunMao/issues/68) | `sunmao-plan` 流水线动静分离镜像提取、`PipelineEditor` 预检与批量离线迁移脚本 | 待实施 |
