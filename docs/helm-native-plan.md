# 编码前计划：Pipeline 原生支持 Helm（`helm_deploy`）

项目：sunmao（GitHub `xielforever/SunMao`）。本文件为独立阶段计划，与 [docs/current-plan.md](current-plan.md)（Milestone 1–5）及已结项的 [docs/cce-nacos-pg17-plan.md](cce-nacos-pg17-plan.md)（Milestone 6）相互独立。

## 回顾摘要

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认 |
| 这次要留下的结果 | SunMao Pipeline 原生支持 `type: helm_deploy` 步骤：通过临时拉起多版本 Helm 执行容器（Pod/Docker）保障版本兼容；支持跨命名空间部署（同集群多命名空间 RBAC 与加密 `kubeconfig` 凭证双模式）；支持代码仓本地 Chart、SunMao 平台托管 Helm 模板、远程 HTTP Helm 仓库及 OCI Chart（含凭据与日志脱敏）；支持 `upgrade`/`rollback`/`uninstall`/`template` 动作与 `atomic`/`wait`/`dry_run`；前后端可视化编排与平台 Helm 模板管理页齐备，并在 CCE 完成真实发布、升级、热切版本与回滚/清理验收。 |
| 停止条件 | 无 |
| 先做哪几件 | 1. HM1 落地 `helm_charts` 数据库迁移、后端 CRUD API 与 `kubeconfig` 凭证加密加固。2. HM2 落地 `StepDef::HelmDeploy` DSL、Nacos 可配多版本 Helm 镜像映射与临时 Helm Pod/Docker 执行引擎。3. HM3 补齐 Helm Chart RBAC 跨命名空间支持与多版本 Helm 基础镜像配置。4. HM4 完成前端 `helm_deploy` 编排器表单、平台 Helm 模板管理页与帮助文档。5. HM5 构建前后端镜像、升级 CCE 并在真实集群完成端到端验收。 |
| 待确认 | 会改变这次结果或 Must 的 Q1–Q4 均已由用户确认。 |
| 这次不做 | Helm v2（Tiller）支持与第三方动态 Helm 插件安装（建议 W）。 |
| 真实截止日期 | 无 |

## 需求来源

| 字段 | 记录 |
| --- | --- |
| 原始需求 | 2026-11-27 用户要求 Pipeline 原生支持 Helm，并确认：Q1 临时拉起 Helm 且支持多版本确保兼容；Q2 支持跨命名空间；Q3 代码仓 Chart、平台配置 Helm 模板、远程 Repo/OCI 及完整动作均需支持；Q4 前端编排与平台模板管理纳入 Must，并在 CCE 做一次真实验收。 |
| 期望交付 | 开发者可在 SunMao 平台维护 Helm Chart 模板或使用代码仓/远程 Chart，通过可视化编排器或 YAML 编写 `helm_deploy` 步骤并指定所需 Helm 版本（如 `3.14`/`3.17`）与目标命名空间，在 CCE 稳定完成安装、升级、失败自动回滚、回滚与卸载，且凭据全程加密与脱敏。 |
| 真实截止日期 | 无 |

## 确认范围

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认 |
| 确认记录 | 2026-11-27 用户回复「Q1,我希望临时拉起helm,同时支持多个helm版本,确保兼容性 / Q2,支持跨命名空间 / Q3,都需要支持,helm模板可通过代码仓,也可以在sunmao平台配置 / Q4,纳入必须,做一次真实验收」。独立阶段 Milestone #7，阶段父项 `#26`，Must 工作包为 `#27`（HM1）、`#28`（HM2）、`#29`（HM3）、`#30`（HM4）、`#31`（HM5）。 |
| 已确认范围与约束 | 1. 执行模式：临时拉起隔离 Helm 容器（K8s Pod / Docker），支持 `helm_version`（按 Nacos/配置表 `executor.helm_images` 映射）与 `helm_image` 覆盖，实现多版本兼容。<br>2. 跨命名空间：支持 `kubeconfig_credential`（AES-256-GCM 加密存库 + 临时 Secret 只读挂载 + 必清理）及同集群 `rbac.helmDeployNamespaces` / `rbac.clusterWideHelm`。<br>3. 模板来源与动作：支持代码仓工作区 Chart、SunMao 平台托管模板（`helm_charts` 表 + CRUD API + UI，`chart_template` 或 `platform://` 引用）、HTTP Repo、OCI Registry；动作支持 `upgrade`（`upgrade --install`）、`rollback`、`uninstall`、`template`。<br>4. 前端与验收：编排器表单、模板管理页、帮助页全部纳入，并在 CCE 做真实端到端验收。 |
| 待决事项及影响 | 无。 |
| 这次排除或延期 | Helm v2 支持与第三方 Helm 插件生态（建议 W）。 |

## 验收条件

| 验收编号 | 可观察的完成条件 | 计划验证 |
| --- | --- | --- |
| H1 | Pipeline YAML 与 `/api/pipelines/validate` 支持 `type: helm_deploy`，校验必填项、Chart 来源互斥、动作参数（`upgrade`/`rollback`/`uninstall`/`template`）及多版本配置，支持 `${VAR}` 替换与 `if`/`while`/`for_each` 嵌套。 | `cargo test` 覆盖解析、校验拒绝、变量替换、多版本镜像解析与控制流展开。 |
| H2 | SunMao 平台支持 Helm Chart 模板 CRUD（`GET/POST/PUT/DELETE /api/helm-charts`），校验必含 `Chart.yaml` 与防路径穿越；`helm_deploy` 引用 `chart_template` 或 `platform://<name>` 时自动物化模板到构建工作区并成功发布。 | 后端单测 + CCE 真实创建平台 Helm 模板并触发流水线发布验证。 |
| H3 | 临时拉起 Helm Pod/容器按 `helm_version` 或 `helm_image` 使用对应版本执行（可通过不同版本验证 `helm version`），执行后临时 Pod 与临时 Secret（含 kubeconfig / 敏感 values / 仓库登录凭据）在成功/失败/取消路径下均被彻底清理。 | 单元测试 + CCE 实测两个不同 Helm 版本镜像执行并确认无残留 Pod/Secret。 |
| H4 | 支持跨命名空间发布（含 `kubeconfig_credential` 加密存储与挂载，及同集群跨命名空间 RBAC 配置），支持代码仓 Chart、平台 Chart、远程 HTTP Repo / OCI Chart 登录与凭据日志脱敏（明文密值不出现在构建日志和 Pod args 中）。 | 单测验证 `kubeconfig` 加密、命令构建、日志脱敏 + CCE 实测跨命名空间或 kubeconfig 发布与日志脱敏检查。 |
| H5 | 完整动作闭环：`upgrade` 首次安装与二次升级成功；故意触发错误镜像时 `atomic: true` 失败并自动回滚到上一健康版本；`rollback` 与 `uninstall` 可正常回滚/卸载清理 Release。 | CCE 真实流水线依次执行安装、升级、失败自动回滚、回滚与卸载验收。 |
| H6 | 前端完成 `helm_deploy` 可视化编排器表单与 YAML 双向同步、`/templates` 增设平台 Helm Chart 模板管理（多文件在线编辑）、帮助页补齐语法示例；`npm run build` 通过并在 CCE 前端页面可正常使用。 | `npm run build` 类型与打包校验 + CCE 新版前后端部署验证。 |

## 任务拆分

| 工作项或 Issue | 实施范围 | 对应验收 | MoSCoW 与理由 | 最低验收或硬性约束 | 缺失后果 | 更小实现为何不能按要求交付 | 依赖和开工条件 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| HM1 平台 Helm 模板存储、API 与 kubeconfig 加密加固 | 新增迁移 `0010_helm_charts.sql`；新增 `helm_charts` CRUD API（校验路径安全与 `Chart.yaml`、审计日志）；加固 `credentials` 中 `kubeconfig` 类型 `content` 字段的 AES-256-GCM 加密。 | H2、H4 | Must · 用户要求 Helm 模板可在 SunMao 平台配置且支持安全跨命名空间。 | 平台可增删改查 Helm 模板，`kubeconfig` 入库为 `enc:` 密文。 | 无法在平台管理 Helm 模板或 `kubeconfig` 明文入库。 | 仅放 Git 仓库不能满足平台配置模板的要求。 | 无外部阻塞，可立即开工。 |
| HM2 DSL 语法、多版本镜像解析与临时 Helm 执行引擎 | `pipeline.rs` 新增 `StepDef::HelmDeploy` 与 `HelmAction`；`config.rs` 新增 `executor.helm_image` 与 `executor.helm_images`（支持 Nacos 热更新）；`kubernetes.rs` 新增 `build_helm_pod` 与临时 Opaque Secret 创建/清理；新增 `steps/helm_deploy.rs` 与 `runner.rs` 接入（支持平台模板物化、代码仓、HTTP Repo/OCI、多版本切换、`set_secrets` 脱敏、K8s/Docker/Host 执行）。 | H1、H2、H3、H4、H5 | Must · 核心引擎能力，支撑 Q1–Q3 全部要求。 | 临时拉起指定版本 Helm 容器完成全部动作与来源，零明文泄露、零残留资源。 | 无法执行 `helm_deploy` 或无法兼容多版本。 | 写死单版本内置二进制不满足多版本隔离要求。 | 依赖 HM1 模板表结构与加密加固。 |
| HM3 Helm Chart 跨命名空间 RBAC 与多版本镜像基线 | 更新 `deploy/helm/sunmao/templates/rbac.yaml` 与 `values.yaml` 支持同集群跨命名空间 `helmDeployNamespaces` / `clusterWideHelm` 与细化 Helm 所需 K8s 资源权限；更新 `deploy/nacos/sunmao.toml.example` 增加 `helm_image` / `helm_images` 示例；在 SWR 准备多版本 Helm 执行镜像（如 `3.14` 与 `3.17`）。 | H3、H4 | Must · 保障 CCE 跨命名空间与多版本镜像可拉取。 | CCE 上临时 Helm Pod 具备镜像与目标命名空间权限。 | 线上报镜像拉取失败或 RBAC Forbidden。 | 缺少 RBAC 与镜像则无法在 CCE 实测。 | 可与 HM2 并行。 |
| HM4 前端 Helm 编排表单、平台模板管理页与帮助页 | 更新 `types/index.ts`、`stepConfig.tsx`、`pipelineHelpData.ts`、`api/helmCharts.ts` 与 `pages/Templates.tsx`（增加「Helm Chart 模板」Tab 支持多文件新建/编辑/预览/删除）。 | H6 | Must · Q4 明确将前端纳入必须交付范围。 | `npm run build` 通过，编排器可配 `helm_deploy`，模板页可维护平台 Chart。 | 前端无法可视化编排或配置平台 Helm 模板。 | 仅靠手写 YAML 与调接口无法交付完整平台体验。 | 依赖 HM1 API 与 HM2 DSL 字段定稿。 |
| HM5 镜像构建、CCE 发布与真实端到端验收 | 构建推送新版 `sunmao-server` 与 `sunmao-frontend` 镜像，升级 CCE Release（同步更新 Nacos `helm_image`/`helm_images`），在 CCE 执行真实端到端验收（多版本 Helm、平台模板发布、代码仓 Chart 升级、跨命名空间/kubeconfig、敏感值脱敏、`atomic` 自动回滚与卸载清理）。 | H2、H3、H4、H5、H6 | Must · Q4 明确要求做一次真实验收。 | CCE 真实流水线全部通过并留存可核验构建日志与 Release 证据。 | 仅本地单测无法证明真实 CCE/Helm 兼容性。 | 本地单测无法替代真实 K8s 集群验收。 | 依赖 HM1–HM4 完成。 |
| W1 Helm v2 与第三方插件生态 | 兼容 Helm v2 或动态安装插件。 | — | 建议 W · 聚焦 Helm v3 生态。复评条件：出现明确业务需求。 | 不适用 | 不适用 | 不适用 | 当前不采用。 |

## 实测证据

| 对应验收 | 工作项或 Issue | PR／提交与验证环境 | 实际验证与结果 | 证据与待补项 |
| --- | --- | --- | --- | --- |
| H1 | HM2 #28 | 提交 `4ee3ac2`（Windows 本地单测 + CCE 线上 `/api/projects/{id}/pipelines`） | `cargo test --workspace` 退出码 0（83 passed / 0 failed），覆盖 `test_helm_deploy_parse_and_validate`、`test_resolve_helm_image_multi_version`、`steps::helm_deploy::tests` 4 项及 `for_each` 展开。 | 已通过（见 #28）。 |
| H2 | HM1 #27 / HM2 #28 / HM5 #31 | 提交 `4ee3ac2`；CCE Release rev 9（Pod `sunmao-58bd6b9cbf-6fqfw`，PG `17.12`，`_sqlx_migrations = 10`） | 实测 `POST /api/helm-charts` 创建 `cce-accept-chart`（含 `Chart.yaml`/`values.yaml`/`templates/*`），分别以 `chart_template: cce-accept-chart`（Test A）和 `chart: platform://cce-accept-chart`（Test B）自动物化到工作区并成功发布/升级。 | 已通过（见 #27、#28、#31）。 |
| H3 | HM2 #28 / HM3 #29 / HM5 #31 | 同上；SWR 多版本镜像 `alpine-helm:3.14.4` 与 `alpine-helm:3.17.3`，Nacos `sunmao.toml`（MD5 `899a9ea80600a0b4fcf5b9ff2ff2df71`） | Test A 日志确认 `v3.14.4`，Test B/C 日志确认 `v3.17.3`；执行完毕后确认 CCE `sunmao` 命名空间零残留 `sunmao.dev/component=helm-deploy` 临时 Pod 与临时 Secret。 | 已通过（见 #28、#29、#31）。 |
| H4 | HM1 #27 / HM2 #28 / HM3 #29 / HM5 #31 | 提交 `4ee3ac2`；CCE Release rev 9 + `helm template` 跨命名空间 RBAC 校验 | PG 17 核验 `kubeconfig` 凭证 `content` 字段以 `enc:` 密文落库；Test A 通过 `kubeconfig_credential` + `set_secrets` 渲染成功（ConfigMap `secret_len=23`）且构建日志零明文泄露（`secret_leaked=False`）；Test C 验证代码仓 Chart（`git_clone` + `values_files` + `helm template`）；`helm template` 验证 `rbac.helmDeployNamespaces` 与 `rbac.clusterWideHelm` 渲染正确；单测覆盖 OCI `helm registry login --password-stdin` 与 HTTP Repo 认证。 | 已通过（见 #27、#28、#29、#31）。 |
| H5 | HM2 #28 / HM5 #31 | 提交 `4ee3ac2`；CCE Release rev 9 | 完整闭环实测：Test A 首次安装（rev 1 `install-v1-helm314`）→ Test B 升级（rev 2 `upgraded-v2-helm317`）→ Test D 错误镜像 `atomic: true` 构建失败并自动回滚（rev 3 failed → rev 4 `Rollback to 2`，ConfigMap 保持 `upgraded-v2-helm317`）→ Test E 显式 `rollback` 到 rev 1（ConfigMap 恢复 `install-v1-helm314`）→ Test F `uninstall` 卸载清理完成。 | 已通过（见 #28、#31）。 |
| H6 | HM4 #30 / HM5 #31 | 提交 `4ee3ac2`；前端镜像 `swr.cn-east-2.myhuaweicloud.com/dx_x2era/sunmao-frontend:20261127-4ee3ac2` | `npm --prefix frontend run build`（`tsc -b && vite build`）退出码 0；CCE 前端容器 `GET /` 返回 `200 OK`；`STEP_TYPE_CONFIG`、`Templates.tsx`（含「Helm Chart 模板」多文件管理 Tab）与 `pipelineHelpData.ts` 均已上线。 | 已通过（见 #30、#31）。 |
