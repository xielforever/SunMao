# 编码前计划：开源推广与核心可用性补强

项目：sunmao（GitHub `xielforever/SunMao`）。本文件为独立阶段计划，与 [docs/current-plan.md](current-plan.md)（Milestone 1–5）、已结项的 [docs/cce-nacos-pg17-plan.md](cce-nacos-pg17-plan.md)（Milestone 6）、已结项的 [docs/helm-native-plan.md](helm-native-plan.md)（Milestone 7）及 [docs/sunmao-hardening-fix-plan.md](sunmao-hardening-fix-plan.md)（Milestone 8）相互独立。

## 回顾摘要

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认（2026-11-30） |
| 这次要留下的结果 | 基于 2026-11-30《SunMao CI/CD 平台功能可用性评估与功能性对标报告》并面向**开源推广**定位，分 3 个子波次补齐安全红线、可靠底座、核心 CI 触发与可观测协作能力：1）Sub-Wave 1（`OM1`–`OM4`）：凭据项目级隔离 + 统一解析 + 全局日志脱敏 + 登录/IP 审计清理、单副本崩溃自愈、`container_deploy` 幂等重构、中英文 README 重写与开源默认配置去耦合（零破坏 CCE `values-prod-cce.yaml`）；2）Sub-Wave 2（`OM5`–`OM7`）：Cron 定时触发、Gitee/GitHub 多分支/Tag/PR Webhook 与 Commit Status 回写、步骤级重试/`post` 钩子/流水线总超时；3）Sub-Wave 3（`OM8`–`OM9`）：Prometheus `/metrics` 与 PAT 长期令牌、飞书/钉钉/企微/Slack 卡片通知与 `manual_approval` 审批超时。 |
| 停止条件 | 无 |
| 先做哪几件 | 1. Sub-Wave 1：`OM1` (`#46`)、`OM2` (`#47`)、`OM3` (`#48`)、`OM4` (`#49`)。2. Sub-Wave 2：`OM5` (`#50`)、`OM6` (`#51`)、`OM7` (`#52`)。3. Sub-Wave 3：`OM8` (`#53`)、`OM9` (`#54`)。 |
| 待确认 | 会改变这次结果或 Must 的事项已全部由用户确认（`1:不需调整 2:认可 3:按A推进`）。 |
| 这次不做 | 多副本 HA 控制面 + RWX PVC、OIDC/LDAP/用户组、任意 DAG/多维 Matrix/插件体系、GitLab/SVN 集成、蓝绿/灰度控制器、多租户/OPA、GitOps 控制器、Vault/KMS（见「排除与延期」）。 |
| 真实截止日期 | 无 |

## 需求来源

| 字段 | 记录 |
| --- | --- |
| 原始需求 | 2026-11-30 用户阅读外部评估报告《Sunmao Cicd Functional Usability Benchmark Assessment》后要求研判可采纳项，并最终确认：1）产品定位为「开源推广」；2）采纳分流与 3 子波次打包（Sub-Wave 1–3 / OM1–OM9）；3）按「方案 A」先落盘计划文档与 GitHub Milestone/Issues，再开工 Sub-Wave 1。 |
| 期望交付 | 开源用户可在 5 分钟内通过新版 `README.md` / `README.en.md`、`docker-compose` 或通用 Helm Chart 拉起 SunMao；跨项目凭据隔离与全日志脱敏堵住越权与泄露风险；`container_deploy` 达到生产幂等可用；后续波次补齐 Cron、Gitee/GitHub PR Webhook、Commit Status 回写、`retries`/`post`/总超时、`/metrics`/PAT、IM 卡片与审批超时；全程不破坏现有 CCE 生产配置（`values-prod-cce.yaml`、Nacos 3、PG 17）。 |
| 真实截止日期 | 无 |

## 确认范围

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认（2026-11-30） |
| 确认记录 | 2026-11-30 用户回复「1:不需调整 2:认可 3:按A推进」。对应 GitHub Milestone `#9`（`阶段：开源推广与核心可用性补强`），阶段父项 `#45`，Must 工作包为 `#46`（OM1）、`#47`（OM2）、`#48`（OM3）、`#49`（OM4）、`#50`（OM5）、`#51`（OM6）、`#52`（OM7）、`#53`（OM8）、`#54`（OM9）。 |
| 已确认范围与约束 | 1. 凭据作用域兼容：存量凭据迁移默认 `scope='global'`，支持全局内唯一与单项目内同名覆盖，统一经 `runner.rs` 单一入口解析并全局脱敏。<br>2. Webhook 规则向后兼容：在 Pipeline YAML 顶层增加可选 `triggers`，不配置时维持仅默认分支 Push。<br>3. 审批超时默认值：`manual_approval.timeout_secs` 默认 `None`（不超时）。<br>4. 开源去耦合保护：`values.yaml` 与 `config/default.toml` 改为上游开源镜像，原华为云 SWR/CCE/Nacos 显式下沉到 `values-prod-cce.yaml` 与 `values-dev-cce.yaml`，并通过 `helm template` Diff 验证零回归。<br>5. 增量推进：分 3 个 Sub-Wave 依次实施并独立验证合入；`migrations/*.sql` 严格保持 LF 换行。 |
| 待决事项及影响 | 无。 |
| 排除与延期（Won't / Defer） | **Won't / Defer**：多副本 HA 控制面 + RWX PVC（当前由 OM2 单副本崩溃自愈务实替代；复评条件：并发规模扩大且必须多副本部署时）、OIDC/LDAP SSO 与用户组、任意 DAG / 多维 Matrix / 插件扩展系统 / YAML `include`、GitLab/SVN 集成、`http_request` 引用加密凭据、蓝绿/金丝雀控制器、多租户与 OPA 合规引擎、自研 GitOps 控制器、HashiCorp Vault/KMS。 |

## 验收条件

| 验收编号 | 可观察的完成条件 | 计划验证 |
| --- | --- | --- |
| **O1** | `credentials` 支持 `global`/`project` 作用域与部分唯一索引；跨项目引用私有凭据在流水线校验/保存和 Runner 执行前被拒绝；`runner.rs` 所有凭据查询收敛至统一解析入口；`LogCapture` 自动掩码注入凭据值；`auth::login` 记录登录成功/失败及 `client_ip`，`use_credential` 记审计，支持 CSV/JSON 导出；死代码 `audit_middleware` 已删除。 | `cargo test --workspace` + `npm --prefix frontend run build` + 双项目受限账号越权实测 |
| **O2** | `sunmao-server` 重启时自动将遗留 `running` 构建及步骤置为 `failed`（附重启原因），并精准清理对应终态 `build_id` 关联的 `sunmao.dev/managed-by=sunmao` 孤儿 Pod 与临时 Secret。 | `cargo test --workspace` 单测 + 重启恢复核验 |
| **O3** | `container_deploy` 支持 `ports`、`env`、`volumes`、`network`、`restart_policy`、`pull_policy`、`registry_credential`、`extra_args`、`health_check_secs`，执行 `pull` + `rm -f` + `run -d` + `inspect` 验活，连续二次运行幂等成功；前端表单与帮助页同步完成。 | `cargo test --workspace` + `npm --prefix frontend run build` + 同主机连续 2 次容器部署探活 |
| **O4** | 根目录 `README.md` 与 `README.en.md` 完成开源门面重写（无 Gitee 模板残留）；`config/default.toml` 与 `values.yaml` 移除私有仓库硬编码，同时 `values-prod-cce.yaml` / `values-dev-cce.yaml` 显式承接 CCE 配置；内置 PG 非持久化模式在 `NOTES.txt` 显式警告。 | `cargo test --workspace` + `helm lint` + `helm template` CCE 前后 Diff 对比 + 按 README 拉起走查 |
| **O5** | 新增 `pipeline_schedules` 表与 CRUD/立即触发 API，Worker 通过 `FOR UPDATE SKIP LOCKED` 按 Cron 与 IANA 时区准时触发且不重复；前端支持「定时触发」管理。 | `cargo test --workspace` + `npm --prefix frontend run build` + `*/2 * * * *` 连续周期实测 |
| **O6** | 新增 `POST /api/webhooks/github`（HMAC-SHA256 验签）并与 `/api/webhooks/gitee` 统一归一化；支持 Pipeline `triggers`（分支/Tag/PR/路径过滤）与 `PR_NUMBER` 等内置变量；重构并接入 `report_git_commit_status` 在构建起止回写状态。 | `cargo test --workspace` + Gitee/GitHub 模拟与真实仓库触发/回写实测 |
| **O7** | 支持步骤级 `retries`/`retry_delay_secs` 自动重试（响应取消）、`post`（`always`/`on_failure`/`on_success`）清理钩子及流水线级 `timeout_secs` 总超时控制；前端公共字段与帮助文档同步更新。 | `cargo test --workspace` + `npm --prefix frontend run build` |
| **O8** | 支持用户级 PAT 长期令牌（`sm_pat_` 前缀、SHA-256 哈希、权限交集、吊销即 401）与前端管理区；暴露 `GET /metrics` 输出 Prometheus 文本指标（在跑/并发上限/各状态构建/耗时分桶/步骤执行计数）。 | `cargo test --workspace` + `npm --prefix frontend run build` + `curl` 验证 PAT 与 `/metrics` |
| **O9** | `notification` 支持 `auto`/`feishu`/`dingtalk`/`wecom`/`slack`/`generic` 卡片与加签；`manual_approval` 支持 `timeout_secs` 超时自动置 `failed` 与挂起提醒；前端展示倒计时与卡片配置。 | `cargo test --workspace` + `npm --prefix frontend run build` |

## 任务拆分

| 工作项 / Issue | 实施范围 | 对应验收 | MoSCoW 与理由 | 所属波次与依赖 |
| --- | --- | --- | --- | --- |
| **OM1** / `#46` | 凭据项目隔离迁移 `0013`、审计 IP 迁移 `0014`、统一凭据解析与跨项目校验、`SecretMasker` 全局脱敏、登录/凭据审计与导出、清理 `audit_middleware`、前端凭据作用域与审计导出 UI | O1 | **Must**（P0 高危越权与敏感泄露闭环） | Sub-Wave 1；父项 `#45` |
| **OM2** / `#47` | K8s 托管资源统一打标与孤儿清理；`BuildWorker` 启动崩溃自愈回收 `running` 构建/步骤与残留 Pod/Secret | O2 | **Must**（单副本低成本可靠底座） | Sub-Wave 1；父项 `#45` |
| **OM3** / `#48` | `StepDef::ContainerDeploy` 扩展、`sunmao-plan` 幂等命令生成、`runner.rs` 私有凭据拉取/清理/启动/验活、前端表单与帮助页 | O3 | **Must**（修复 Demo 级不可用，支撑样品容器部署） | Sub-Wave 1；父项 `#45`，依赖 `#46` |
| **OM4** / `#49` | 重写中英文 README、去耦合 `config/default.toml`/`config.rs`/`values.yaml`、CCE 配置下沉 `values-prod-cce.yaml`/`values-dev-cce.yaml`、`NOTES.txt` PG 持久化告警 | O4 | **Must**（开源推广门面与零 CCE 回归保障） | Sub-Wave 1；父项 `#45` |
| **OM5** / `#50` | `pipeline_schedules` 迁移与 API、Worker 事务锁 Cron 调度器、前端「定时触发」Tab | O5 | **Must**（核心 CI 定时能力） | Sub-Wave 2；父项 `#45`，依赖 `#47` |
| **OM6** / `#51` | Pipeline `triggers` DSL、`/api/webhooks/github` HMAC 验签、统一 Gitee/GitHub Push/Tag/PR 匹配与 `report_git_commit_status` 回写 | O6 | **Must**（多分支/PR 门禁与状态闭环） | Sub-Wave 2；父项 `#45`，依赖 `#46` |
| **OM7** / `#52` | 步骤级 `retries`/`retry_delay_secs`、`post` 钩子、流水线总 `timeout_secs` 及前端公共字段同步 | O7 | **Must**（流水线失败韧性与统一收尾） | Sub-Wave 2；父项 `#45` |
| **OM8** / `#53` | `api_tokens` PAT 认证与 CRUD API、前端 PAT 管理、`GET /metrics` Prometheus 文本指标 | O8 | **Must**（可观测与外部自动化集成） | Sub-Wave 3；父项 `#45`，依赖 `#46` |
| **OM9** / `#54` | 飞书/钉钉/企微/Slack 通知适配器、`manual_approval` 超时扫描与前端倒计时 | O9 | **Must**（IM 卡片协作与审批防挂死） | Sub-Wave 3；父项 `#45`，依赖 `#46`、`#47` |

## 实测证据

| 对应验收 | 工作项 / Issue | PR／提交与验证环境 | 实际验证与结果 | 证据与待补项 |
| --- | --- | --- | --- | --- |
| O1 | OM1 / `#46` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16`（`sunmao-server:20261130-880d8a9`，`sha256:4e1c312c9bc94f67e0f611a5d42fb3b5d982236197e2018e2f8bdf5ff4fb7b0d`；`sunmao-frontend:20261130-880d8a9`，`sha256:1f6b92ae93dc1ffbe4328773d9d9340fce3f5b5b97e122440ad43d8ffb60fc62`） | `migrations/0013`–`0014` 为纯 LF（0 CRLF）；`cargo test --workspace -j 1`（120 passed / 0 failed，10 `api_tests` ignored）；`npm --prefix frontend run build` 退出码 0；CCE PG 17.12 自动应用迁移，未认证 `/api/projects` 返回 `401` | 待管理员登录 CCE 后补做双项目受限账号越权与导出实测（当前 kubeconfig 无 `infra` Nacos 读权限读取 admin 口令） |
| O2 | OM2 / `#47` | PR `#55` / `main@880d8a9`；CCE `sunmao-server-75f9fc4cf4-p5blz`（Rev `16`） | `cargo test --workspace -j 1` 通过 `attach_build_id_label_and_resource_matching`；CCE 滚动替换重启后 Pod `1/1 Running`（`RESTARTS=0`），`Build worker started` 正常启动且构建 Pod 清理完毕（0 残留） | 已满足阶段验收口径（`#47` 可关闭） |
| O3 | OM3 / `#48` | PR `#55` / `main@880d8a9`；CCE `sunmao-frontend-5fb645c44-mmmss`（Rev `16`） | `cargo test --workspace -j 1` 通过 `plan_container_deploy_builds_idempotent_ordered_commands` 与 `plan_container_deploy_rejects_non_docker_and_invalid_policies`；`npm --prefix frontend run build` 退出码 0；CCE 前端已发布 | 待在本地/远程 Docker 宿主实测连续两次 `container_deploy` 探活 |
| O4 | OM4 / `#49` | PR `#55` / `main@880d8a9`；CCE `values-prod-cce.yaml` Helm Rev `16` | `helm lint deploy/helm/sunmao` 0 failed；通用开源模板渲染 `ghcr.io`、`postgres:17-alpine`；CCE 使用 `values-prod-cce.yaml` 升级至 Rev `16` 全程零 `ghcr.io` 泄露、`sunmao-nacos-secret` 与 PG 17.12 / Nacos 连接正常，`/healthz` `/readyz` 返回 `200`；中英文 README 已合并至 `main` | 待在全新空白环境按新版 README 独立走查并复核 `NOTES.txt` 输出 |
| O5 | OM5 / `#50` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `migrations/0015_pipeline_schedules.sql`（0 CRLF）已在 CCE PG 17.12 应用；`cargo test --workspace -j 1` 通过 `test_normalize_cron_expr_supports_5_and_6_fields`、`test_compute_next_run_respects_iana_timezone`；CCE `/metrics` 显示 `sunmao_schedules_enabled 0`、前端 JS 含 `定时触发` | 待登录 CCE 创建 `*/2 * * * *` 调度实测连续周期不重复触发 |
| O6 | OM6 / `#51` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `cargo test --workspace -j 1` 通过 `test_verify_github_signature_hmac_sha256`、`test_normalize_github_pr_payload`、`test_trigger_matching_default_branches_tags_paths_and_pr`；CCE 实测 `POST /api/webhooks/github`（`X-GitHub-Event: ping`）返回 `401 Invalid GitHub webhook signature`（路由与签名校验已激活） | 待结合真实 Gitee/GitHub 仓库联调 PR Webhook 触发与 Commit Status 起止回写 |
| O7 | OM7 / `#52` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `cargo test --workspace -j 1` 通过 `test_retries_timeout_and_post_hooks_validation`、`execute_step_with_retries_records_attempts_and_respects_cancel`；`npm --prefix frontend run build` 退出码 0；CCE 前端 `/assets/index-c9Mhp--a.js` 已含 `retry_delay_secs`、`timeout_secs` | 已满足阶段验收口径（`#52` 可关闭）；真实超时与 `post` 钩子可随后续业务流水线运行抽检 |
| O8 | OM8 / `#53` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `migrations/0016_api_tokens.sql`（0 CRLF）已在 CCE PG 17.12 应用；`cargo test --workspace -j 1` 通过 `test_generate_and_hash_pat_format`、`test_pat_scope_intersection_restricts_admin_and_regular_user`、`test_render_prometheus_metrics_format_and_buckets`；CCE `GET /metrics` 返回 `200 text/plain; version=0.0.4; charset=utf-8` 含全部 7 组指标，前端含 `个人访问令牌 (PAT)` | 待管理员登录 CCE 后用 `curl` 实测 `sm_pat_*` 签发/越权 403/吊销 401 |
| O9 | OM9 / `#54` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `cargo test --workspace -j 1` 通过 `test_notification_channels_and_manual_approval_timeout_validation`、`test_detect_channel_auto_urls`、`test_feishu_card_and_hmac_sign`、`test_dingtalk_markdown_and_url_sign`、`test_wecom_and_slack_card_payloads`、`test_compute_approval_deadline`；`npm --prefix frontend run build` 退出码 0；CCE 前端含 `approval_deadline`、`dingtalk` | 已满足阶段验收口径（`#54` 可关闭）；真实飞书/钉钉/企微/Slack Webhook 与审批超时扫描待接入业务通道后复核 |
