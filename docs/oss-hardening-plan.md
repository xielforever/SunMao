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
| O1 | OM1 / `#46` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16`（`sunmao-server:20261130-880d8a9`） | `migrations/0013`–`0014`（0 CRLF）；`cargo test --workspace -j 1`（120 passed / 0 failed）；CCE 实测新建受限非管理员账号与项目 A 私有凭据后，`GET /api/credentials` 未泄露项目 A 私有凭据，受限账号与管理员在项目 B 引用该项目 A 私有凭据均被拒绝（`403`），项目 A 同域引用成功（`201`）；错误密码登录 `401` 后审计日志含 `login_success`/`login_failed` 及 `client_ip`，`/api/audit-logs/export?format=csv`（`200`，120 行）与 `format=json`（`200`）正常，临时数据已清理 | 完整覆盖（`#46` 已关闭） |
| O2 | OM2 / `#47` | PR `#55` / `main@880d8a9`；CCE `sunmao-server-75f9fc4cf4-p5blz`（Rev `16`） | `cargo test --workspace -j 1` 通过 `attach_build_id_label_and_resource_matching`；CCE 滚动替换重启后 Pod `1/1 Running`（`RESTARTS=0`），`Build worker started` 正常启动且构建 Pod 清理完毕（0 残留） | 完整覆盖（`#47` 已关闭） |
| O3 | OM3 / `#48` | `main@2de8339` + 本次修复；CCE Helm Rev `21`（`sunmao-server:20261207-2de8339-fix`，`113-docker` Podman 5.8.2） | `cargo test --workspace -j 1` 通过 `plan_container_deploy_builds_idempotent_ordered_commands` 与 `plan_container_deploy_rejects_non_docker_and_invalid_policies`；`npm --prefix frontend run build` 退出码 `0`；经 `CA2`/`CA3` 在真实远程容器主机 `113-docker` 实测连续 2 次幂等 `container_deploy` 全部 `success`（`adapters=['ssh_cli_podman', 'ssh_cli_podman']`），日志包含 `[runtime] adapter=ssh_cli_podman`，临时项目/流水线已清理 | 完整覆盖（`#48` 与阶段父项 `#45` 已闭环） |
| O4 | OM4 / `#49` | PR `#55` / `main@880d8a9`；CCE `values-prod-cce.yaml` Helm Rev `16` | `helm lint deploy/helm/sunmao` 0 failed；`helm upgrade sunmao deploy/helm/sunmao -n sunmao --dry-run --set postgres.enabled=true --set postgres.persistence.enabled=false ...` 退出码 0，完整渲染 `ghcr.io/xielforever/sunmao-frontend:latest`、`ghcr.io/xielforever/sunmao-server:latest`、`alpine/git:latest`、`postgres:17-alpine`、`emptyDir: {}`（零 `swr.cn-east-2` 泄露）并输出 `NOTES.txt` 非持久化 `emptyDir` 告警；CCE 使用 `values-prod-cce.yaml` 升级至 Rev `16` 全程零 `ghcr.io` 泄露，`/healthz` `/readyz` 返回 `200`；中英文 README 已合并至 `main` | 完整覆盖（`#49` 已验收关闭） |
| O5 | OM5 / `#50` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `migrations/0015_pipeline_schedules.sql`（0 CRLF）已应用；CCE 创建 `*/2 * * * *`（`Asia/Shanghai`）调度 `5b3d9a0f-f52c-4cdb-8f1b-106b0815270d`，`/metrics` 输出 `sunmao_schedules_enabled 1`；连续两轮于 `2026-11-30T14:50:09Z`（Build `90155b91`，`#1`）与 `14:52:09Z`（Build `8c570f04`，`#2`）准时触发且每窗口仅 1 条（0 重复），双双 `success`，临时调度与项目已清理 | 完整覆盖（`#50` 已关闭） |
| O6 | OM6 / `#51` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `cargo test --workspace -j 1` 通过 `test_verify_github_signature_hmac_sha256`、`test_normalize_github_pr_payload`、`test_trigger_matching_default_branches_tags_paths_and_pr`；CCE 实测 `POST /api/webhooks/github` 返回 `401 Invalid GitHub webhook signature`、`POST /api/gitee/test` 校验 `github_token`（`login=xielforever`）返回 `200`；CCE 构建 `00edd3fe-4901-4fa8-91cf-f5812789c729`（经同源同步的 Gitee 镜像完成 `git_clone`，规避 CCE 到 `github.com` Git TLS 重置）生成 `commit_sha=ce812bed4c026b92537a924ff174624ba5f07da4` 并 `success`，实测回写 `api.github.com` Commit Status `context="sunmao-ci"` / `state="success"` / `description="SunMao Build: success"`（`2026-11-30T15:11:06Z`），临时凭证与项目已清理 | 完整覆盖（`#51` 已验收关闭；注：CCE 网络直连 `github.com` Git 克隆受 `GnuTLS recv error (-110)` 限制） |
| O7 | OM7 / `#52` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `cargo test --workspace -j 1` 通过重试与校验单测；CCE 实测流水线（含 `timeout_secs: 60`、`post.on_success`、`post.always`）两次运行 Build `90155b91` 与 `8c570f04`，步骤 `('hello', 'success')`、`('post:on_success:ok-hook', 'success')`、`('post:always:always-hook', 'success')` 均落库成功 | 完整覆盖（`#52` 已关闭） |
| O8 | OM8 / `#53` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `migrations/0016_api_tokens.sql`（0 CRLF）；CCE 实测签发仅含 `["project.read"]` 的 PAT（`a9635754-973c-465f-abef-f0586c6ef17f`，前缀 `sm_pat_dc167a5a`）：`/api/projects` 返回 `200`、越权 `/api/users` 返回 `403`、受限 PAT 自建 PAT 返回 `403`、`DELETE /api/auth/tokens/{id}` 返回 `204`、吊销后立即访问 `/api/projects` 返回 `401`；`GET /metrics` 返回 `200` 含 7 组 Prometheus 指标 | 完整覆盖（`#53` 已关闭） |
| O9 | OM9 / `#54` | PR `#55` / `main@880d8a9`；CCE Helm Rev `16` | `cargo test --workspace -j 1` 通过 `test_notification_channels_and_manual_approval_timeout_validation`、`test_detect_channel_auto_urls`、`test_feishu_card_and_hmac_sign`、`test_dingtalk_markdown_and_url_sign`、`test_wecom_and_slack_card_payloads`、`test_compute_approval_deadline`；`npm --prefix frontend run build` 退出码 0；CCE 前端含 `approval_deadline`、`dingtalk` | 完整覆盖（`#54` 已关闭） |
