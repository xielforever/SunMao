# 编码前计划：容器主机自适应接入与智能诊断

项目：sunmao（GitHub `xielforever/SunMao`）。本文件为独立阶段计划，聚焦解决远程 Docker / Podman（全版本、无 `docker` 组、Rootless/Rootful）主机的自适应接入、结构化诊断与脚本化端到端验收；与既有阶段计划 [docs/oss-hardening-plan.md](oss-hardening-plan.md) 中的 `#48`（OM3 `container_deploy` 幂等生产重构）与 `#44`（执行环境登记增强）形成协同。

## 回顾摘要

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认（2026-12-04） |
| 这次要留下的结果 | 基于「一次探测 + 双传输层 + 结构化诊断」架构，落地 5 个核心能力（`CA1`–`CA5`）：1）执行环境新增白名单 `runtime_adapter`（`auto` / `docker_socket` / `ssh_cli_docker` / `ssh_cli_podman` / `ssh_cli_sudo_docker` / `ssh_cli_sudo_podman`）与诊断持久化字段；2）`POST /api/execution-environments/test` 与 `/{id}/test` 支持单次只读 SSH 预检，返回 `remote_user`、引擎版本、分项检查与可一键复制修复命令；3）`ssh_cli_*` 传输层支持对远端 Docker（含免密 `sudo -n`）及 Podman 3.x/4.x/5.x 执行 `container_deploy` / `shell` / `login`（严格 POSIX 单引号转义 + stdin 传密 + 日志首行打印生效适配器）；4）前端提供通道选择器、结构化诊断卡片及列表诊断回看；5）交付统一脚本化验收工具 `scripts/verify_runtime_adaptive.py`，完成 CCE 部署及真实容器主机端到端闭环（联动完成 `#48` 验收）。 |
| 停止条件 | 无 |
| 先做哪几件 | `CA1` 数据模型与 API 契约 → `CA2` 只读预检与结构化诊断 + `CA3` `ssh_cli_*` 自适应传输层 → `CA4` 前端配置与诊断卡片 → `CA5` 脚本化验收工具、CCE 发布与真实主机实测。 |
| 待确认 | 会改变本次结果或 Must 的设计已由用户确认（2026-12-04：「按照你的建议,我们开始完善GitHub issue,要求为每项任务设置具体的验收条件,验收能够脚本化就用脚本化」）。 |
| 这次不做 | 交互式输入密码的 `sudo`、常驻远程 Agent/Runner 守护进程、`ssh_cli_*` 模式下的本地构建上下文 `image_build`（保留在 `docker_socket` 或 K8s Kaniko）、Windows 远程 Docker 节点。 |
| 真实截止日期 | 无 |

## 需求来源

| 字段 | 记录 |
| --- | --- |
| 原始需求 | 接入远程 Docker 主机过程中暴露出三类典型痛点：1）无 `docker` 组或权限不足时，原生 `DOCKER_HOST=ssh://` 仅报模糊的 `http://docker.example.com` 错误；2）Podman 3.x 缺少 `dial-stdio`，Podman 4.x+ 未装 `podman-docker` 或未开 `podman.socket` 时无法接通；3）希望统一自适应接入 Docker/Podman 全版本并提供清晰排错分析与一键修复命令，同时要求每项任务设置具体且尽可能脚本化的验收条件。 |
| 期望交付 | 开源用户或运维接入任意 SSH 可达的 Docker / Podman 主机时，点「测试连接」即可在 1 次只读探测内自动识别运行时与最佳通道、输出带修复命令的结构化诊断卡片；保存后直接跑通 `container_deploy` 与 `shell`；所有任务均通过自动化脚本与 CI/测试命令可重复验真。 |
| 真实截止日期 | 无 |

## 确认范围

| 字段 | 记录 |
| --- | --- |
| 计划状态 | 已确认（2026-12-04） |
| 确认记录 | 2026-12-04 用户认可「一次探测 + 双传输层 + 结构化诊断」设计方案并指示按该方案完善 GitHub Issues 与脚本化验收条件。 |
| 已确认范围与约束 | 1. **白名单传输适配器**：仅允许 `auto`、`docker_socket`、`ssh_cli_docker`、`ssh_cli_podman`、`ssh_cli_sudo_docker`、`ssh_cli_sudo_podman` 6 个枚举值；默认决策优先级 `docker_socket > ssh_cli_docker > ssh_cli_podman > ssh_cli_sudo_docker > ssh_cli_sudo_podman`。<br>2. **安全边界**：绝不拼接用户输入作为命令前缀；所有 `ssh_cli_*` 参数经严格 POSIX 单引号转义；`login` 密码严格走 `--password-stdin` 不入命令行/日志；不支持交互式 `sudo` 密码输入；严禁私钥泄漏进响应或日志。<br>3. **向后兼容**：`migrations/0017_env_runtime_adapter.sql` 默认 `runtime_adapter = 'auto'`，所有存量 TLS/无认证/SSH Docker 环境无缝兼容并默认走 `docker_socket`。<br>4. **边界清晰**：`image_build` 需要本地上下文目录打包，在 `ssh_cli_*` 下直接返回明确中文提示（建议切换 K8s Kaniko 或配置 `docker_socket`），不静默失败。<br>5. **迁移换行规范**：所有 `migrations/*.sql` 保持 LF（0 CRLF）。 |
| 待决事项及影响 | 无。 |
| 排除与延期（Won't / Defer） | 交互式密码 `sudo`、自托管常驻 Agent/Runner（NAT 反向隧道，待后续纯内网主机需求触发时单独立项）、`ssh_cli_*` 远程 tar 流式 `image_build`。 |

## 验收条件（可脚本化矩阵）

| 验收编号 | 对应任务 | 可观察与可脚本化的完成条件 | 计划验证与脚本入口 |
| --- | --- | --- | --- |
| **C1** | **CA1** | 1. `migrations/0017_env_runtime_adapter.sql` 保持 0 CRLF 且幂等（`ADD COLUMN IF NOT EXISTS`），新增 `runtime_adapter`（默认 `'auto'`）、`detected_runtime`、`last_test_details`（`JSONB`）。<br>2. `RuntimeAdapter` 解析与序列化覆盖全部 6 种枚举；非法输入返回 HTTP `400`；存量 `auto` 在 TLS/无认证或未知远程环境下兼容回落 `docker_socket`。<br>3. 创建/更新/列表 API 完整读写新字段且向后兼容旧请求体（不传 `runtime_adapter` 默认 `'auto'`）。 | `cargo test -p sunmao-plan -p sunmao-shared -p sunmao-server`<br>`python scripts/verify_runtime_adaptive.py --stage ca1`（校验 0 CRLF、默认 `'auto'`、非法枚举 `400` 拒绝、合法枚举 `201` 与 `GET` 读回、全量清理，退出码 `0`） |
| **C2** | **CA2** | 1. 只读 SSH 预检单次完成远端用户/属组、Docker CLI/daemon/socket/`dial-stdio`/免密 `sudo -n`、Podman 版本/`podman.socket`/`linger`/免密 `sudo -n` 采集，受 10 秒超时保护，响应与日志零私钥泄露。<br>2. 纯函数诊断决策矩阵覆盖 >= 8 类画像（Docker 直连、Docker 无组有免密 `sudo -n`、Docker 无权限无免密 `sudo`、Podman 4.x 有/无 `podman.socket` 与 `linger`、Podman 3.x、未装引擎、SSH 登录/用户异常），输出 `recommended_adapter`、分项 `checks` 与可复制 `fix_commands`。<br>3. 失败场景返回清晰根因与修复命令，不再仅裸露 `http://docker.example.com`；测试接口落库 `detected_runtime` 与 `last_test_details`。 | `cargo test --workspace -j 1`（含 >= 8 组诊断矩阵单测）<br>`python scripts/verify_runtime_adaptive.py --stage ca2`（校验 `/test` 响应结构含 `diagnostics.{remote_user,checks,recommended_adapter,fix_commands}`、落库字段及零私钥泄露，退出码 `0`） |
| **C3** | **CA3** | 1. 执行传输层支持 `docker_socket` 与 4 种 `ssh_cli_*` 白名单命令装配（`container_deploy`、`shell`、`docker_login`），单引号/空格/`$()`/反引号/分号参数严格转义并拒绝畸形 `DOCKER_HOST`（如 `-oProxyCommand=`）。<br>2. `login` 密码仅经 stdin 传输、命令行与日志零敏感值；`ssh_cli_*` 下调用 `image_build` 返回清晰引导错误。<br>3. 构建日志首行显式输出生效通道（`[runtime] adapter=<adapter>`）。<br>4. 在真实主机执行 `container_deploy` 连续 2 次幂等成功、第 2 次替换同名容器且验活通过。 | `cargo test -p sunmao-engine -p sunmao-plan`<br>`python scripts/verify_runtime_adaptive.py --stage ca3 --env-name <env>`（触发 2 次测试流水线，断言双 `success`、日志含 `[runtime] adapter=` 且无密码/私钥，测试后清理临时项目与流水线，退出码 `0`） |
| **C4** | **CA4** | 1. 登记/编辑环境弹窗对 `remote_docker` 提供「执行通道」选择器（默认「自动适配（推荐）」+ 5 个白名单选项）。<br>2. 点击「测试连接」展示结构化诊断卡片（引擎版本、远端用户、推荐/生效通道、分项状态标签、一键复制修复命令）。<br>3. 环境列表页显示已识别运行时与生效通道，并支持查看上次诊断详情。 | `npm --prefix frontend run build`（退出码 `0`）<br>`python scripts/verify_runtime_adaptive.py --stage ca4`（校验前端类型/UI契约及线上已发布静态资源包覆盖新枚举与诊断字段，退出码 `0`） |
| **C5** | **CA5** | 1. 仓库提供可复用、幂等、全链路 `finally` 自清理的验收脚本 `scripts/verify_runtime_adaptive.py`（支持 `--stage ca1\|ca2\|ca3\|ca4\|all`，凭证均走环境变量/命令行参数，零硬编码密钥）。<br>2. 全量单测 `cargo test --workspace -j 1` 0 failed 且 `npm --prefix frontend run build` 退出码 `0`。<br>3. CCE Kaniko 构建并 Helm 升级后，`/healthz` `/readyz` 返回 `200`，执行 `ca1,ca2,ca4` 线上自动化验证退出码 `0`。<br>4. 在至少 1 台真实 Docker 或 Podman 主机上执行 `--stage ca3` 退出码 `0`，同步回写并推动 `#48` 验收闭环。 | `cargo test --workspace -j 1`<br>`npm --prefix frontend run build`<br>`python scripts/verify_runtime_adaptive.py --stage all [--env-name <env>]` |

## 任务拆分

| 工作项 | 实施范围 | 对应验收 | MoSCoW 与理由 | 依赖与联动 |
| --- | --- | --- | --- | --- |
| **CA1** | `migrations/0017_env_runtime_adapter.sql`、`sunmao-shared`（`ExecutionEnvironment` 模型与 DTO）、`sunmao-plan`（`RuntimeAdapter` 解析/选择）、`environments.rs` CRUD | C1 | **Must**（数据契约与白名单安全边界地基） | 父项：`阶段：容器主机自适应接入与智能诊断` |
| **CA2** | `docker.rs` 单次只读 SSH 预检脚本与纯函数诊断/修复建议引擎、`environments.rs` `/test` 落库 `detected_runtime` 与 `last_test_details` | C2 | **Must**（解决排错盲区与自动选型核心） | 依赖 `CA1` |
| **CA3** | `docker.rs` `ssh_cli_*` POSIX 安全转义包装与 `stdin` 传密、`runner.rs` 适配器分发与 `[runtime] adapter=` 日志、`image_build` 边界提示 | C3 | **Must**（兼容无 `docker` 组与 Podman 3.x/4.x/5.x 实际跑通构建/部署） | 依赖 `CA1`、`CA2`；联动 `#48` |
| **CA4** | `frontend/src/types/index.ts`、`frontend/src/api/environments.ts`、`frontend/src/pages/Environments.tsx` 通道选择、结构化诊断卡片、修复命令复制与列表详情 | C4 | **Must**（开源用户直接可感知的控制台排错与配置入口） | 依赖 `CA1`、`CA2`；关联 `#44` |
| **CA5** | `scripts/verify_runtime_adaptive.py` 一体化验收脚本、CCE 镜像构建与 Helm 发布、真实容器主机端到端验收与 `#48` 证据回填 | C5 | **Must**（脚本化验证保障与生产上线闭环） | 依赖 `CA1`–`CA4`；联动 `#48`、`#45` |

## 实测证据

| 对应验收 | 工作项 / Issue | PR／提交与验证环境 | 实际验证与结果 | 证据与待补项 |
| --- | --- | --- | --- | --- |
| C1 | CA1 / `#58` | `main@2de8339` + 本次修复；CCE Helm Rev `21`（`sunmao-server:20261207-2de8339-fix`） | `migrations/0017_env_runtime_adapter.sql` 0 CRLF；`cargo test --workspace -j 1`（131 passed / 0 failed，含 `runtime_adapter_whitelist_and_fallback_work` 与 `test_connection_config_changed_detects_only_connection_edits`）；`scripts/run_regression.ps1` `CA1` PASS（默认 `'auto'`、非法枚举 `400`、`ssh_cli_*` 创建/更新/列表读回与清理） | 完整覆盖（`#58` 已闭环） |
| C2 | CA2 / `#59` | `main@2de8339` + 本次修复；CCE Helm Rev `21`（`113-docker` 主机） | `cargo test --workspace -j 1` 通过 11 组 `test_parse_ssh_probe_output_and_matrix_diagnostics`；`scripts/run_regression.ps1` `CA2` PASS（草稿及落库 `diagnostics`、零私钥泄露、`113-docker` 实机探测选用 `ssh_cli_podman`）；浏览器在 `113-docker` 点击「测试」连通并弹出结构化诊断卡片（识别 `podman 5.8.2 (rootful)`） | 完整覆盖（`#59` 已闭环） |
| C3 | CA3 / `#60` | `main@2de8339` + 本次修复；CCE Helm Rev `21`（`113-docker` Podman 5.8.2） | `cargo test --workspace -j 1` 通过 `test_build_ssh_cli_argv_whitelist_and_strict_quoting` 与 `image_build_rejects_ssh_cli_adapters_with_clear_message`；`scripts/run_regression.ps1` `CA3` PASS（`113-docker` 连续 2 次 `container_deploy` 均 `success`，日志含 `[runtime] adapter=ssh_cli_podman`、零私钥/密码泄露，临时项目/流水线已清理） | 完整覆盖（`#60` 已闭环，联动 `#48` 完成） |
| C4 | CA4 / `#61` | `main@2de8339` + 本次修复；CCE Helm Rev `21`（`sunmao-frontend:20261207-2de8339-fix`） | `npm --prefix frontend run build` 退出码 `0`；`scripts/run_regression.ps1` `CA4` PASS（线上 `/assets/index-DC1bTSyZ.js` 含 `ssh_cli_podman`/`recommended_adapter`/`fix_commands`）；浏览器 `1440x900` 实测 `/environments` 无横向溢出遮挡、6 个 `执行通道` 选项及 `诊断详情` 卡片完整可用（0 JS 报错 / 0 4xx/5xx） | 完整覆盖（`#61` 已闭环） |
| C5 | CA5 / `#62` | `main@2de8339` + 本次修复；CCE Helm Rev `21` + `113-docker` | 落地 [verify_runtime_adaptive.py](../scripts/verify_runtime_adaptive.py)、[verify_regression.py](../scripts/verify_regression.py) 与 [run_regression.ps1](../scripts/run_regression.ps1)；`scripts/run_regression.ps1 -BaseUrl http://127.0.0.1:8888 -EnvName 113-docker -KubeconfigFile sunmao-kubeconfig.yaml -RequireAuth` 全量 **10/10 PASS**（0 SKIP / 0 FAIL） | 完整覆盖（`#62` 与阶段父项 `#57` 已闭环） |
