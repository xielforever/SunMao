# 编码前计划：CCE 上线接入 Nacos 3 与 PG 17

项目：sunmao（GitHub `xielforever/SunMao`）。本文件为独立阶段计划，与 [docs/current-plan.md](current-plan.md)（阶段 Milestone 1：`#1–#20`）并行独立管理，不改动原有 CI/CD 与 12 次部署范围。

## 回顾摘要

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认 |
| 这次要留下的结果 | SunMao 部署到华为云 CCE `sunmao` 命名空间后，接入 `infra` 命名空间下的 Nacos 3 与全新空库 PostgreSQL 17；SunMao 平台配置元数据（含数据库连接与认证/加密凭据）全部收口至 Nacos 托管，支持运行期安全热更新与生产 `fail_fast`，K8s 侧仅保留 Nacos bootstrap 配置与凭据；Helm 模板与上线文档一致，无明文凭据入库。 |
| 停止条件 | 无 |
| 先做哪几件 | 1. CM1 收口 Nacos 全托管配置（含 `encryption_key` 与 `fail_fast`）。2. CM2 实现 Nacos 运行期热更新与 `/readyz` 可观测。3. CM3 改造 Helm Chart、PG 17 基线与 Nacos 配置样例。4. CM4 在 CCE 环境完成 `infra` Nacos 3 + PG 17 全新空库联调验收。 |
| 待确认 | 会改变这次结果或 Must 的事项已全部由用户确认。 |
| 这次不做 | 旧 PG 16 存量数据迁移（W：全新空库上线）；旧版 `deploy/k8s/` 同步改造（建议 W：统一走 Helm）；业务运行表数据迁入 Nacos（建议 W）。 |
| 真实截止日期 | 无 |

## 需求来源

| 字段 | 记录 |
| --- | --- |
| 原始需求 | 2026-11-27 用户提出评估上线 CCE 后接入 CCE `infra` 下 Nacos，将 SunMao 元数据改为从 Nacos 配置，且数据库变更为 PG 17；同日确认：Q1 默认（仅收口平台配置元数据）、Q2 敏感配置放入 Nacos、Q3 PG 17 全新空库、Q4 新建独立阶段 Milestone 且纳入运行期热更新。 |
| 期望交付 | CCE `sunmao` 命名空间通过 Helm 部署后，稳定接入 `infra` Nacos 3 与 PG 17 空库；所有 SunMao 平台配置由 Nacos `sunmao.toml` 托管，支持运行期热更新生效且非法配置自动拒绝回滚保护；PG 17 自动迁移 `0001–0009` 与核心业务冒烟通过。 |
| 真实截止日期 | 无 |

## 确认范围

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认 |
| 确认记录 | 2026-11-27 用户回复「待确认事项,1:默认 2:放入nacos 3:全新空库 4:新建独立阶段Milestone,热更新,按这个推进吧」。独立阶段 Milestone #6，阶段父项 `#21`，Must 工作包为 `#22`（CM1）、`#23`（CM2）、`#24`（CM3）、`#25`（CM4）。 |
| 已确认范围与约束 | 1. 元数据范围：应用运行配置与平台元数据（`server/database/executor/gitee/swr/auth`）全量由 Nacos 托管，业务实体（项目/流水线/构建/凭证/执行环境）保留在 PG 17。<br>2. 敏感配置：`database.url`、`auth.jwt_secret`、`auth.admin_password`、`auth.encryption_key`、`gitee.webhook_secret` 放入 Nacos，K8s 侧在 Nacos 托管模式下不再注入重复环境变量覆盖，仅保留 Nacos bootstrap 与 `sunmao-nacos-secret`。<br>3. 数据库：CCE `infra` PostgreSQL 17 全新空库上线，免存量迁移；Helm 内置 PG 兜底镜像同步升级至 `17-alpine`。<br>4. 热更新：Nacos 变更监听实时解析校验并安全热更新运行期配置（动态项立即生效，静态项记录需重启提示，校验失败保持旧配置不中断服务）。<br>5. 治理：新建独立阶段 Milestone 与对应 Must Issues，不改动原有 `#1–#20`。 |
| 待决事项及影响 | 无。 |
| 这次排除或延期 | 存量 PG 16 数据迁移（W）；旧版 `deploy/k8s/` 同步改造（建议 W）；业务表数据迁入 Nacos（建议 W）。 |

## 验收条件

| 验收编号 | 可观察的完成条件 | 计划验证 |
| --- | --- | --- |
| C1 | `sunmao-server` 在 CCE `sunmao` 命名空间成功鉴权并接入 `infra` Nacos 3（HTTP `8848` + gRPC `9848`），以 Pod IP 注册实例，优雅关闭时自动注销；仅启用配置中心时 `ConfigService` 连接也保持存活不提前释放。 | 查看 CCE Pod 启动与下线日志、Nacos 控制台实例列表，及 `nacos.rs` 单元测试。 |
| C2 | SunMao 平台配置（含 `database.url`、`auth.jwt_secret`、`auth.admin_password`、`auth.encryption_key`、`gitee.webhook_secret` 与非敏感元数据）全部从 Nacos `sunmao.toml` 生效，K8s Helm 托管模式下不再注入覆盖用 Env 或全量 ConfigMap；凭证加密/解密使用来自配置的 `encryption_key`。 | `helm template` 检查渲染出的 Deployment/ConfigMap/Secret，及后端配置合并/加解密单元测试与 CCE 实测日志。 |
| C3 | 生产模式 `nacos.fail_fast=true` 且 `auth.enabled=true` 时，Nacos 不可达、配置语法非法或缺失安全密钥时拒绝启动；运行期热更新遇到非法配置时拒绝应用、保留旧配置并记录错误，且日志不泄露敏感凭据。 | 单元测试覆盖 fail-fast 与热更新失败回滚保护，CCE 实测验证。 |
| C4 | `sunmao-server` 连接 `infra` 全新空库 PostgreSQL 17，自动执行 `migrations/0001`–`0009` 全部成功，`/healthz` 与 `/readyz` 返回 `200 OK`，`/readyz` 可见 PG 版本（17.x）与 Nacos 配置状态（脱敏）。 | 检查 CCE 启动迁移日志、`/readyz` 响应及数据库 `_sqlx_migrations` / `SHOW server_version`。 |
| C5 | 在 PG 17 上完成核心读写冒烟（登录、项目/流水线 CRUD、凭证加密入库与解密读取、执行环境 CRUD、构建触发与日志查询），无 SQL/类型兼容错误。 | 在 CCE 环境通过 API/前端执行冒烟并记录返回结果。 |
| C6 | 运行期修改 Nacos `sunmao.toml` 中的动态配置（如 `executor.max_concurrent`、`executor.kaniko_image`、`gitee.api_base`、`auth.*`、`server.cors_origins` 等），无需重启 Pod 即生效；若修改静态项（如 `server.port`、`database.url`），保留当前连接并明确记录 `pending_restart_fields` 告警。 | 单元测试验证 `AppState`/`BuildWorker`/CORS/Auth/Crypto 热更新及静态项提示；CCE 实测修改 Nacos 配置验证免重启生效。 |
| C7 | Helm Chart（含 `values-prod-cce.yaml`、`values-dev-cce.yaml`、`deploy/nacos/sunmao.toml.example`、`README.md`）无明文凭据，支持 Nacos 托管模式与传统模式切换，PG 默认镜像为 `17-alpine`，`helm lint` 与多场景 `helm template` 通过。 | 执行 `helm lint` 与分别针对 `values.yaml`、`values-dev-cce.yaml`、`values-prod-cce.yaml` 的 `helm template` 检查。 |

## 任务拆分

| 工作项或 Issue | 实施范围 | 对应验收 | MoSCoW 与理由 | 最低验收或硬性约束 | 缺失后果 | 更小实现为何不能按要求交付 | 依赖和开工条件 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| CM1 Nacos 全托管配置收口 #22 | `AuthConfig` 新增 `encryption_key`；`crypto.rs` 支持运行时密钥（兼容环境变量覆盖）；生产校验支持 Nacos 提供的密钥；`AppConfig` 合并与安全脱敏日志；修复仅启用配置中心时 `ConfigService` 生命周期保持。 | C2、C3 | Must · 用户确认敏感与非敏感平台配置全量放入 Nacos。 | 不设 `SUNMAO_ENCRYPTION_KEY` 等 Env 时，仅靠 Nacos `sunmao.toml` 即可通过生产校验并正常加解密凭证。 | 密钥无法放入 Nacos，或启动被生产校验拦截。 | 仅改 ConfigMap 无法做到 Nacos 托管与密钥收口。 | 无外部阻塞，已完成本地实现与单测，待提交及 CCE 实测。 |
| CM2 Nacos 运行期热更新与可观测 #23 | `AppState` 改为原子可替换共享配置；`nacos.rs` 实现校验保护的热更新监听器；`BuildWorker`（含动态并发上限）、认证中间件/登录、Webhook、Gitee/Credentials Handler、CORS 均读取最新配置；`/readyz` 暴露 PG 版本与脱敏配置状态。 | C1、C3、C6 | Must · 用户明确要求纳入热更新。 | 运行期推送合法新配置立即生效，推送非法配置保持旧配置；静态项变更显式告警。 | 修改 Nacos 配置仍需手工重启 Pod，不满足热更新要求。 | 仅打印日志无法使运行中并发数、镜像、鉴权等配置生效。 | 依赖 #22，已完成本地实现与单测，待提交及 CCE 实测。 |
| CM3 Helm 模板瘦身与 PG 17 基线 #24 | Helm 新增 `config.nacos.manageAllConfig`；托管模式下 ConfigMap 仅留 Nacos bootstrap、Deployment 不再注入覆盖用 DB/Auth Env、Secrets 跳过重复 DB/Auth Secret；PG 镜像基线升至 `17-alpine`；新增 `values-prod-cce.yaml`、`deploy/nacos/sunmao.toml.example` 并更新 `README.md`。 | C2、C7 | Must · 消除 Helm Env 覆盖 Nacos 的冲突，固化 PG 17 与 CCE 上线标准。 | `helm lint` 与多套 values 渲染通过，托管模式无覆盖 Env、无明文密钥。 | Helm Env 会覆盖 Nacos 配置导致改造失效。 | 手工改集群 Deployment 无法复用且易漂移。 | 已完成模板改造与本地 `helm lint`/`helm template` 校验，待提交及 CCE 发布验证。 |
| CM4 CCE `infra` Nacos 3 + PG 17 空库联调验收 #25 | 在 CCE `sunmao` 命名空间发布含本次改造的镜像与 Helm Release，接入 `infra` Nacos 3 与全新 PG 17 空库，逐项验证 C1–C6 并记录实测证据。 | C1、C2、C3、C4、C5、C6 | Must · 本地单测与模板渲染不能替代真实 CCE 集群上线验收。 | CCE 实测注册/下线、热更新、PG 17 迁移与冒烟全通过。 | 无法确认线上真实网络、Nacos 3 鉴权与 PG 17 行为。 | 本地单测无法覆盖真实 CCE 集群环境。 | 依赖 #22–#24 提交、构建推送新镜像、在 Nacos 发布 `sunmao.toml` 及 CCE 发布授权。 |
| W1 旧 PG 16 存量数据迁移 | `pg_dump` / `pg_restore` 存量迁移与回滚演练。 | — | W · 2026-11-27 用户确认全新空库上线。复评条件：上线前改为需要保留旧库数据。 | 不适用 | 不适用 | 不适用 | 当前不采用。 |
| W2 旧版 `deploy/k8s/` 同步改造 | 静态 YAML 适配 Nacos 与 PG 17。 | — | 建议 W · CCE 统一走 Helm Chart 发布。复评条件：明确要求非 Helm 发布方式。 | 不适用 | 不适用 | 不适用 | 当前不采用。 |
| W3 业务表数据迁入 Nacos | 项目/流水线/构建等表迁至 Nacos。 | — | 建议 W · 2026-11-27 用户确认仅收口平台配置元数据。复评条件：新增需放 Nacos 的业务配置项。 | 不适用 | 不适用 | 不适用 | 当前不采用。 |

## 实测证据

| 对应验收 | 工作项或 Issue | PR／提交与验证环境 | 实际验证与结果 | 证据与待补项 |
| --- | --- | --- | --- | --- |
| C1 | CM2 #23 / CM4 #25 | 基线 `f2b38c5` + 本地工作区未提交快照（Windows 本地单测） | `cargo test --workspace` 退出码 0（76 passed / 0 failed；含 `nacos::tests` 3 项，验证登录协议、地址与命名空间规范化，并已修复仅开配置中心时 `ConfigService` 生命周期保持）。 | 本地单测已通过；**待补**：CCE 实测 `infra` Nacos 3 注册、心跳与优雅注销（#25）。 |
| C2 | CM1 #22 / CM3 #24 / CM4 #25 | 基线 `f2b38c5` + 本地工作区未提交快照（Windows 本地） | `cargo test --workspace` 通过 `test_nacos_full_managed_production_security_without_env`、`test_runtime_encryption_key_hot_reload`；`helm template`（`values-prod-cce.yaml`、`values-dev-cce.yaml`）确认无 `DATABASE_URL` / `SUNMAO_AUTH_*` / `sunmao-db-secret` / `sunmao-auth-secret` 覆盖。 | 本地实现与模板校验通过；**待补**：CCE 集群实测 Nacos `sunmao.toml` 生效（#25）。 |
| C3 | CM1 #22 / CM2 #23 / CM4 #25 | 基线 `f2b38c5` + 本地工作区未提交快照（Windows 本地） | `cargo test --workspace` 通过 `test_remote_nacos_empty_content_rejected`、`test_hot_reload_rejects_invalid_or_insecure_config_and_keeps_previous`、`test_validate_production_security_fails_on_defaults`。 | 本地单测通过；**待补**：CCE 实测 `fail_fast=true` 与错误推送回滚保护（#25）。 |
| C4 | CM4 #25 | 待执行（CCE `sunmao` + `infra` PG 17 空库） | 待执行。已实现启动时查询 `SHOW server_version` 并在 `/readyz` 输出 `database_version` 与脱敏 `config` 状态。 | 待 CCE 部署新镜像并执行空库迁移 `0001–0009` 验证（#25）。 |
| C5 | CM4 #25 | 待执行（CCE `sunmao` + `infra` PG 17 空库） | 待执行。 | 待 CCE 环境完成登录、项目/流水线/凭证/执行环境 CRUD 与构建冒烟（#25）。 |
| C6 | CM2 #23 / CM4 #25 | 基线 `f2b38c5` + 本地工作区未提交快照（Windows 本地） | `cargo test --workspace` 通过 `test_hot_reload_updates_dynamic_fields_and_tracks_static_fields`、`test_diff_static_fields`、`test_dynamic_concurrency_slot_scale_up_and_down`。 | 本地单测通过；**待补**：CCE 实测修改 Nacos 配置免重启生效（#25）。 |
| C7 | CM3 #24 | 基线 `f2b38c5` + 本地工作区未提交快照（Windows 本地 Helm） | `helm lint deploy/helm/sunmao` 退出码 0（0 failed）；`values-prod-cce.yaml`、`values-dev-cce.yaml` 与传统内置 `postgres:17-alpine` 模式三套 `helm template` 校验全部通过。 | 本地模板与无明文检查通过；待随代码提交并用于 CCE 部署。 |

## 变更记录（按需）

| 确认依据 | 原约定 | 已确认的调整与原因 | 受影响的任务和验收 |
| --- | --- | --- | --- |
| 2026-11-27 用户确认 Q1–Q4 | 草案默认敏感凭据留 K8s Secret、热更新列 Could、存量迁移待定 | 1. 敏感配置统一放入 Nacos（CM1/CM3 适配 `encryption_key` 与托管模式）；2. PG 17 按全新空库执行（迁移置 W）；3. 新建独立阶段 Milestone；4. Nacos 热更新升级为 Must（CM2 / C6）。 | CM1–CM4，C1–C7 |
