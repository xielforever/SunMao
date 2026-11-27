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
| F1 | FM1 | 待记录 | 待执行 | 待记录 |
| F2 | FM2 | 待记录 | 待执行 | 待记录 |
| F3 | FM3 | 待记录 | 待执行 | 待记录 |
| F4 | FM3 | 待记录 | 待执行 | 待记录 |
| F5 | FM4 | 待记录 | 待执行 | 待记录 |
| F7 | FM5 | 待记录 | 待执行 | 待记录 |
| F8 | FM6 | 待记录 | 待执行 | 待记录 |
| F6 | FM7 | 待记录 | 待执行 | 待记录（DBHub 阶段 6.2 端到端发版待 DBHub 侧按提示词推送 `Dockerfile.kaniko` 后补验） |
