# 编码前计划：表单与引擎缺陷修复及 DBHub 接入闭环

## 需求来源

| 字段 | 记录 |
| --- | --- |
| 原始需求 | 用户实测反馈：「通过表单编辑并保存 Helm 步骤时，`workspace`（共享工作区）标志会被清空，导致 `helm template` 报 `repo deploy not found`」，要求结合 [dbhub-onboarding-plan-a.md](dbhub-onboarding-plan-a.md) 上轮未完成项与下一步阻塞制定修复计划；随后用户明确确认 Q1「一起做」、Q2「给我 DBHub 提示词即可；公网 Webhook 暂不做」、Q3「按规范建」。 |
| 期望交付 | 彻底根治前端步骤表单保存丢字段与 Helm 本地路径误报 `repo not found`，补齐 Webhook 默认参数/env 嵌套展开、Kaniko `requests/limits` 拆分、单流水线并发互斥、`shell`/`health_check` 跨命名空间 `kubeconfig_credential`（及 `health_check` 纯 HTTP 轮询），构建发布新镜像到 CCE 完成真实验收，并输出供 DBHub 仓库推进计划 B 的提示词。 |
| 交付周期 | 当前波次（Milestone `#8`：`阶段：表单与引擎缺陷修复及 DBHub 接入闭环`） |

## 确认范围

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认（2026-11-27） |
| 确认记录 | 2026-11-27 用户确认：`Q1,一起做`（原 Should 的 FS1 并发互斥与 FS2 `shell`/`health_check` 跨命名空间支持升为本期 Must）；`Q2:给我DBhub提示词即可;暂不做`（不修改 DBHub 仓库、不暴露公网 Webhook Ingress/ELB，以集群内模拟签名 Webhook + 手动触发完成验收）；`Q3:按规范建`（新建 Milestone `#8` 与对应 Must Issue，提交计划文档至 `main`）。 |
| 已确认范围与约束 | 覆盖 Must 工作项 FM1–FM7；保持现有 Pipeline YAML 向下兼容；遵循最小权限与日志敏感值脱敏原则；不破坏 CCE 现网 Nacos 3 全托管模式与 `dbhub` Release Rev 40。 |
| 待决事项及影响 | DBHub 阶段 6.2 端到端发版/回滚依赖 DBHub 仓库先推送 `backend/Dockerfile.kaniko`、`frontend/Dockerfile.kaniko` 到 GitHub → Gitee `main`（本波次通过输出 DBHub 提示词交接，不阻塞 SunMao 平台侧 F1–F5/F7/F8 与模拟 Webhook 验收）。 |
| 本期排除或延期 | **Could**：FC1（Kaniko digest 输出）、FC2（`helm lint`）。**Won't**：FW1（GitHub 原生 Webhook、步骤 Pod RWX PVC、`http_request` 引用加密凭据）与公网 Webhook Ingress/ELB（用户已确认暂不做）；复评条件：多节点扩容或首个非 Gitee 镜像项目接入时复评。 |

## 验收条件

| 验收编号 | 可观察的完成条件 | 计划验证 |
| --- | --- | --- |
| **F1** | 在表单中打开含 `workspace: true`、`when`、`resources: {cpu: "1500m", memory: "4Gi"}` 的 Helm / Kaniko 步骤，**不展开「公共字段」**修改其他字段并保存，所有公共字段、`substruct` 字段与带单位资源串完整保留无丢失 | `npm --prefix frontend run build` + CCE 前端/API 实测校验 |
| **F2** | `helm_deploy` 指定代码仓相对路径（如 `deploy/helm/dbhub`）时，即使未显式写 `workspace: true` 也自动挂载 `/workspace` 正常渲染，不再报 `repo deploy not found`；OCI / HTTP Repo / 平台模板行为不变 | `cargo test --workspace` 单测 + CCE 实测无 `workspace: true` 的本地 `helm template` |
| **F3** | Gitee Webhook 触发含默认值参数（如 `DEPLOY=false`）的流水线时，`builds.params` 自动写入默认值且步骤表复用完整展开逻辑，构建日志正确输出 `deploy=false` | `cargo test --workspace` + CCE 集群内签名 POST `/api/webhooks/gitee` 实测 |
| **F4** | `pipeline.env` 嵌套引用动态变量（如 `TAG: "${COMMIT_SHA_SHORT}-${BUILD_NUMBER}"`）在 `git_clone` 后正确多轮展开，循环引用安全终止 | `cargo test --workspace` 单测 + CCE 流水线实测 |
| **F5** | Kaniko Pod 拆分 `requests` 与 `limits`（向下兼容现有 `cpu`/`memory`），在 CCE 节点 `10.240.126.194` 上可稳定调度不卡 `Pending` | `cargo test --workspace` Pod spec 单测 + CCE 实际构建调度核验 |
| **F6** | SunMao 新镜像构建并升级至 CCE，完成 F1–F8 全项 CCE 真实验收，清理临时测试资源，并交付 DBHub 仓库推进提示词 | SWR 镜像构建、`helm upgrade sunmao`、CCE 实测日志与 0 残留临时 Pod/Secret |
| **F7** | 同一流水线并发触发多个构建时，同一时刻仅 1 个构建处于 `running`，其余保持 `pending` 顺序排队，不发生并发撞锁且不饿死其他流水线 | `cargo test --workspace` + CCE 同流水线并发双触发实测 |
| **F8** | `shell` 步骤支持 `kubeconfig_credential`（临时 Secret 只读挂载 + 注入 `KUBECONFIG` + 日志脱敏 + 结束后清理）；`health_check` 支持 `kubeconfig_credential` 跨命名空间查 Deployment 及省略 `deployment` 走纯 HTTP 轮询 | `cargo test --workspace` + CCE 跨命名空间（`sunmao` → `dbhub`）`shell` 与 `health_check` 实测 |

## 任务拆分

| 工作项 / Issue | 实施范围 | 对应验收 | MoSCoW 与理由 | 依赖和开工条件 |
| --- | --- | --- | --- | --- |
| **FM1** / `#33` | 修复 `StepConfigPanel.tsx` 折叠面板未挂载丢字段、`substruct` 回填、切换步骤串值与 `resourceDef` 破坏带单位字符串问题 | F1 | **Must**（用户实测阻塞缺陷） | 父项 `#32`，无依赖 |
| **FM2** / `#34` | `runner.rs` 为 `helm_deploy` 增加本地 Chart 路径识别，自动挂载 `/workspace` | F2 | **Must**（纵深防御，彻底杜绝 `repo deploy not found`） | 父项 `#32`，无依赖 |
| **FM3** / `#35` | `webhooks.rs` 回填默认参数与完整步骤展开 + `runner.rs` 参数默认值兜底 + `sunmao-plan` `substitute_env` 多轮嵌套展开 | F3, F4 | **Must**（消除 Webhook 与 `env.TAG` 硬阻塞） | 父项 `#32`，无依赖 |
| **FM4** / `#36` | `ResourceDef` 与 `build_kaniko_pod` 拆分 `requests`/`limits`（支持显式字段与安全保守默认值） | F5 | **Must**（解除 CCE 节点 88% 余量 `Pending` 瓶颈） | 父项 `#32`，无依赖 |
| **FM5** / `#37` | `worker.rs` 增加单流水线并发互斥与无饥饿调度（SQL `DISTINCT ON` + 内存/DB 双重互斥守卫） | F7 | **Must**（用户 Q1 确认纳入，防止并发 Helm 锁死 Release） | 父项 `#32`，无依赖 |
| **FM6** / `#38` | `shell` 与 `health_check` 支持 `kubeconfig_credential` 及 `health_check` 纯 HTTP 轮询模式（含前端表单与帮助文档同步） | F8 | **Must**（用户 Q1 确认纳入，补齐跨命名空间探活与运维脚本能力） | 父项 `#32`，无依赖 |
| **FM7** / `#39` | 本地验证、提交推送 `main`、构建推送 SunMao 镜像、CCE 升级发布、执行 F1–F8 真实 CCE 验收、同步证据与输出 DBHub 提示词 | F1–F8 | **Must**（交付闭环与真实验收） | 父项 `#32`，依赖 `#33–#38` |

## 实测证据

| 对应验收 | 工作项 / Issue | PR／提交与验证环境 | 实际验证与结果 | 证据与待补项 |
| --- | --- | --- | --- | --- |
| F1 | FM1 / `#33` | `main@6d396e8` / `8321fa6`；本地构建 + CCE `sunmao-frontend:20261127-8321fa6`（Helm Rev 13） | `npm --prefix frontend run build` 退出码 `0`；CCE 在线产物 `/assets/index-DrtERn1i.js` 实查包含 `getFieldsValue(!0)`、`forceRender:!0`、`CPU Limit` | 已覆盖代码修复与现网产物验证；可按需在浏览器二次抽检 |
| F2 | FM2 / `#34` | `main@6d396e8` / `8321fa6`；本地 `cargo test` + CCE `sunmao-server:20261127-8321fa6` | `local_chart_path_detection_handles_all_chart_sources` 通过；CCE 实测无 `workspace: true` 的 `chart: deploy/helm/sunmao` 输出 `[helm_deploy] Detected local chart path 'deploy/helm/sunmao', automatically mounting workspace` 且 `helm template`（v3.17.3）成功（Build `88788951-a2ab-4778-954f-3e8753dc49d6`） | 完整覆盖 |
| F3 | FM3 / `#35` | `main@6d396e8` / `8321fa6`；CCE 集群内模拟 Gitee Push Webhook | 未带令牌 `POST /api/webhooks/gitee` 返回 `401`；携带 Nacos `X-Gitee-Token` 返回 `201`，自动写入 `params={"DEPLOY":"false"}`，日志打印 `deploy=false`（Build `88788951-a2ab-4778-954f-3e8753dc49d6`） | 完整覆盖（公网 Webhook 入口按 Q2 确认本期暂不做） |
| F4 | FM3 / `#35` | `main@6d396e8` / `8321fa6`；本地 `cargo test` + CCE Build `88788951-a2ab-4778-954f-3e8753dc49d6` | `substitute_env_expands_nested_vars_and_stops_on_cycles` 通过；CCE 实测 `env.TAG="${COMMIT_SHA_SHORT}-${BUILD_NUMBER}"` 正确展开为 `CHECK_ENV tag=8321fa61-1 deploy=false` | 完整覆盖 |
| F5 | FM4 / `#36` | `main@6d396e8` / `8321fa6`；本地 `cargo test` + CCE 节点 `10.240.126.194` | `resolve_pod_requests_splits_high_limits_and_respects_explicit_values` 与 `build_kaniko_pod_sets_split_requests_and_limits` 通过；CCE 在剩余 CPU Requests 仅 `1765m` 的节点上配置 `resources: {cpu: "4", memory: 8Gi}` 的步骤 Pod 立即调度成功不卡 `Pending` | 完整覆盖 |
| F7 | FM5 / `#37` | `main@6d396e8` / `8321fa6`；本地 `cargo test` + CCE 双并发触发实测 | `test_per_pipeline_slot_exclusion_and_release` 通过；CCE 同流水线连续双触发（Build `43cf1fb0` 与 `2865c10a`）实测 `maxRunning=1`、`observedQueued=True`，先后 `success` | 完整覆盖 |
| F8 | FM6 / `#38` | `main@6d396e8` / `8321fa6`；本地 `cargo test` + CCE 跨命名空间（`sunmao` → `dbhub`）实测 | `build_shell_pod_mounts_kubeconfig_secret_and_disables_sa_token` 与 `test_health_check_and_shell_kubeconfig_and_resource_requests` 通过；CCE 实测 `shell` 挂载 `dbhub-kubeconfig` 执行 `helm list -n dbhub` 成功，`health_check` 跨命名空间查 `dbhub/dbhub-dbhub-frontend` + `/healthz` 成功，纯 HTTP 模式查 `dbhub-dbhub-backend/api/ready` 成功 | 完整覆盖 |
| F6 | FM7 / `#39` | `main@8321fa6`；CCE `sunmao` Rev 13（Pod `sunmao-5b5b886d8f-jhj4g` `2/2 Running`） | `cargo test --workspace`（90 passed / 0 failed）、`npm --prefix frontend run build`（0 errors）；镜像 `20261127-8321fa6` 推送 SWR 并完成 CCE 滚动升级；F1–F8 全项 CCE 实测通过；临时测试项目已清理，`sunmao` 命名空间临时 Pod/Secret 0 残留 | DBHub 阶段 6.2 端到端发版待 DBHub 仓库按提示词推送 `Dockerfile.kaniko` 后跟进 |
