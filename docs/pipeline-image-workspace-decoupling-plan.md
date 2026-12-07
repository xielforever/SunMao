# 编码前评估计划：Pipeline 语法与 Docker 镜像解耦及跨宿主远程工作区演进

> 关联总控 Issue：[`#70`](https://github.com/xielforever/SunMao/issues/70) ｜ 分阶段子任务：阶段一 [`#71`](https://github.com/xielforever/SunMao/issues/71) · 阶段二 [`#72`](https://github.com/xielforever/SunMao/issues/72) · 阶段三 [`#73`](https://github.com/xielforever/SunMao/issues/73)  
> 协同基线：[`#65`](https://github.com/xielforever/SunMao/issues/65)（`#66` Phase 1 / `#67` Phase 2 / `#68` Phase 3）及 [docs/environment-image-architecture.md](environment-image-architecture.md)

---

## 1. 回顾摘要

| 字段 | 记录 |
| --- | --- |
| 计划状态 | **草案 / 待确认**（新建 Issue 仅作需求与评估记录，待用户确认设计选型与范围后转为正式实施计划） |
| 这次要留下的结果 | 理顺「Pipeline YAML 语法 ↔ 执行环境 ↔ Docker/OCI 镜像 ↔ 工作区」四者边界：1）`shell` 支持 `${VAR}` 变量替换、可选 `registry_credential` 与环境私有仓鉴权，同时以 `image_build` 别名解耦 `kaniko_build` 实现细节，并对 `Host` 档静默忽略显式 `image` 做出明确拦截或告警；2）支持流水线顶层 `default_image`，与 `#67` 环境 `image_profile` 及 `#68` 动静分离预检闭环，消除硬编码 `"alpine:3.19"`；3）打通跨宿主远程工作区（Remote Docker 与外部 Kubernetes）源码检出与产物跨步骤流转闭环，不再因控制面本地 `hostPath` 限制导致远程步骤失败。 |
| 停止条件 | 无 |
| 先做哪几件 | 阶段一 `#71`（语义与鉴权短板修复）→ 阶段二 `#72`（顶层 `default_image` 与 `#67`/`#68` 四级解析闭环）→ 阶段三 `#73`（跨宿主远程工作区源码与产物流转闭环）。 |
| 待确认 | 见第 6 节「待确认事项」：`Host` 档处理策略、Remote Docker 工作区传输方案（`git_clone` 下沉 vs `tar-over-SSH`）、外部 K8s 跨步骤共享机制（临时 PVC vs 对象存储中转）、是否纳入正式 Milestone。 |
| 这次不做 | 引入常驻远程 Agent/Runner 守护进程；强迫无容器 `git_clone -> ssh_deploy` 流水线依赖 Docker；多容器 `services`/`sidecar` 编排；跨 Kubernetes 集群分布式缓存共享。 |
| 真实截止日期 | 无 |

---

## 2. 现状基线与代码断层核对

基于 `main@5d6681f` 与 `#66`（`feat/env-onboarding-phase1@3780fbc`）代码核对，当前 Pipeline 语法与 Docker Image 呈「按步骤分层的混合绑定」状态：

| 步骤类型 | 代码落点 | 现状与镜像的关系 | 存在的架构断层 |
| --- | --- | --- | --- |
| `git_clone` / `ssh_deploy` / `render_template` / `http_request` / `notification` / `health_check` / 控制流 | `crates/sunmao-engine/src/steps/` | 无绑定（控制面进程或宿主直跑） | `git_clone`（`steps/git_clone.rs`）始终写控制面本地 `executor.work_dir/{build_id}`，无法自动到达远程执行环境 |
| `shell` | `crates/sunmao-engine/src/runner.rs:1687-1760`、`crates/sunmao-plan/src/lib.rs:290-318` | 弱绑定容器运行时（`image: Option<String>`） | 1）`shell.image` 未经过 `substitute_env`（`${VAR}` 不展开）；<br>2）无 `registry_credential` 且 Docker/远程 Docker 档无前置 `docker login`，K8s 档仅读全局 `executor.image_pull_secret`；<br>3）缺省硬编码 `"alpine:3.19"`；<br>4）`Host` 档直接忽略 `image` 在宿主机跑 `sh`；<br>5）`RemoteDocker` 下 `plan_shell_run` 不挂载 `-v`，外部 K8s 下 `workspace: true` 直接报错拒绝 |
| `kaniko_build` | `crates/sunmao-shared/src/pipeline.rs`、`runner.rs` | 工具名泄漏 + 产出强依赖 | Docker 档实际调用 `plan_image_build` 走 `docker build/push`，但 YAML 仍强制写 `type: kaniko_build` |
| `helm_deploy` | `steps/helm_deploy.rs`、`config.rs` | 弱绑定（`helm_image` / `helm_version`） | 已有 `ExecutorConfig::resolve_helm_image`；K8s 临时 Pod `image_pull_secret` 尚待随 `#66` 统一接入环境多仓 |
| `container_deploy` / `deploy` | `runner.rs`、`steps/deploy.rs` | 业务产物强依赖（合理） | 缺失 `image_aliases` / `registry_mirrors`（将在 `#67` 补齐） |

---

## 3. 分阶段技术评估与方案对比

### 阶段一（[`#71`](https://github.com/xielforever/SunMao/issues/71)）：`shell` 镜像能力补齐、`image_build` 别名解耦与 `Host` 告警

1. **`StepDef::Shell` 变量替换与私有仓鉴权**：
   - 在 `runner.rs` 对 `shell.image` 执行 `substitute_env(&raw_img, env)`；
   - 在 `StepDef::Shell` 新增可选 `registry_credential: Option<String>`（并在 `PipelineDef::referenced_credential_names()` 与 `validate_pipeline_credentials()` 纳入校验）；
   - 运行前按 `#66` 已建成的 `(registry_host, repo_prefix)` + `default_registry_credential_id` 解析凭据：Docker / `ssh_cli_*` 复用 `docker --config <tmp>` / `--authfile <tmp>/auth.json` 隔离登录；K8s 档复用 `generate_multi_registry_docker_config` 生成目标命名空间临时 `imagePullSecrets` 并在步骤/构建结束后清理。
2. **`image_build` 语义别名解耦**：
   - 在 `StepDef::KanikoBuild` 上添加 `#[serde(alias = "image_build")]`，确保现有 `kaniko_build` 100% 向后兼容；
   - 评估序列化策略：新建/模板优先展示「镜像构建（`image_build` / `kaniko_build`）」，旧流水线原样保留不破坏版本比对。
3. **`Host` 档遇到显式 `shell.image` 的处理（待用户确认）**：
   - **选项 A（推荐默认）**：日志首行打印明确警告 `[shell] WARNING: Host runtime ignores explicit image '...'`，保持既有一切纯主机演示/部署向后兼容；同时支持流水线或环境级 `strict_image_runtime: bool` 按需拦截。
   - **选项 B**：只要步骤显式写了 `image` 且实际落到 `RuntimeChoice::Host`，直接报错拒绝执行，防止静默环境漂移。

### 阶段二（[`#72`](https://github.com/xielforever/SunMao/issues/72)）：Pipeline 顶层 `default_image` 与四级解析闭环

1. **语法与优先级**：
   - `PipelineDef` 新增 `default_image: Option<String>`（支持 `${VAR}` 替换），前端 `PipelineEditor` 全局属性表单补入该输入框。
   - `shell` 步骤镜像完整解析链：**`step.image` > `pipeline.default_image` > `env.image_profile.default_runtime_image`（或 `default_build_image`）> `ExecutorConfig.default_shell_image`（替换 `runner.rs` 硬编码 `"alpine:3.19"`）**。
2. **与 `#67` / `#68` 协同**：
   - 解析得到原始镜像后，统一进入 `#67` 的 `image_aliases` 与 `registry_mirrors` 改写；
   - `#68` 的 `PipelineDef::referenced_image_specs()` 在提取 `shell` 步骤时需继承 `pipeline.default_image`，确保省略步骤 `image` 仅填顶层 `default_image` 时仍被纳入静态依赖预检与批量离线迁移脚本。

### 阶段三（[`#73`](https://github.com/xielforever/SunMao/issues/73)）：跨宿主远程工作区（Remote Docker / 外部 K8s）闭环

#### 3.1 Remote Docker（`docker_socket` / `ssh_cli_*`）方案对比

| 维度 | 方案 A：在远程主机执行 `git_clone` + 原地挂载 `-v`（推荐评估） | 方案 B：控制面 `git_clone` 后按需 `tar-over-SSH` 同步 |
| --- | --- | --- |
| **适用前提** | 远程容器主机具备出网/内网 Git 访问能力 | 远程容器主机完全隔离、只有控制面能连 Git 仓库 |
| **大仓库/增量性能** | 远端直接浅克隆，无需在控制面与目标机之间二次传包 | 每次 `workspace: true` 步骤需打包上传并回传产物，大项目耗时高 |
| **安全与无残留** | 需将 Git Token/SSH Key 注入远端一次性容器或 `mktemp -d` + `trap` 清理（参考 `#66` 隔离模式） | Git 凭据不出控制面，仅传输工作区文件 tar 流 |
| **混合流水线兼容性** | 若后接控制面 `ssh_deploy`（需读控制面 `work_dir`），仍需回传产物或让 `ssh_deploy` 支持从远端拉取 | 控制面与远端双向同步简单，混合步骤兼容好 |
| **与现有约束冲突** | 无需本地构建上下文，连同 `ssh_cli_*` 下的远程 `docker build` 也有机会打通 | 若要支持 `ssh_cli_*` 构建，还需把整个上下文流式送入远端 |

> **评估建议**：`tar-over-SSH`（方案 B）无需目标机访问 Git 仓库且 Git 凭据绝不离开控制面，同时天然兼容控制面已有的 `ssh_deploy` / `render_template`；而方案 A 适合源码大、目标机可直连内网 GitLab/Gitee 的场景。**建议优先评估「方案 B 为兜底 + 可选 `git_clone` 远端下沉（或远程构建时只传一次上下文）」，由用户在第 6 节拍板首选方案。**

#### 3.2 外部 Kubernetes 执行环境工作区方案对比

| 维度 | 方案 A：每构建临时 PVC + 构建结束回收（推荐评估） | 方案 B：控制面 / 对象存储中转工作区归档包 |
| --- | --- | --- |
| **基础设施要求** | 外部 K8s 集群需提供可用的默认 `StorageClass`（RWX 或同节点 RWO + Pod 亲和） | 不要求集群 StorageClass，但需配置 S3/MinIO 或由控制面提供一次性下载/上传通道 |
| **性能与体验** | Pod 原生挂载 `/workspace`，`git-clone` initContainer + 多步 `shell` + `kaniko` 零额外传包 | 每个 `workspace: true` Pod 启动前需拉取包、结束前需回传产物 |
| **资源清理** | 依赖 `build_id` 标签 + `finally` / GC 定时器清理临时 PVC | 临时对象按 `build_id` TTL 自动过期清理 |

---

## 4. MoSCoW 优先级评估、依赖与风险矩阵

| 阶段 / Issue | 建议 MoSCoW | 实施前提 / 依赖 | 主要技术风险与缓解策略 |
| --- | --- | --- | --- |
| 阶段一 [`#71`](https://github.com/xielforever/SunMao/issues/71) | **Must（建议优先）** | 依赖 `#66`（`PR #69`） | **低风险**：`shell.image` 变量替换与凭证继承直接复用 `#66` 逻辑；`image_build` 别名对旧 YAML 完全无损。 |
| 阶段二 [`#72`](https://github.com/xielforever/SunMao/issues/72) | **Should** | 依赖 `#71`、`#67`、`#68` | **低风险**：注意在 `PipelineDef::validate()` 明确 `default_image` 格式校验与 `PipelineEditor` YAML/表单双向同步。 |
| 阶段三 [`#73`](https://github.com/xielforever/SunMao/issues/73) | **Must（若需完整远程容器构建） / Should（若当前只跑控制面/同集群）** | 依赖 `#71`、`#72` 及用户选型确认 | **中高风险**：涉及跨节点工作区一致性和失败/取消/超时场景下的远端临时目录与 K8s PVC/Secret GC 清理，必须先锁定传输协议与失败回收策略再编码。 |

---

## 5. 可脚本化验收条件与验证计划

| 阶段 | Issue | 可观察验收条件 | 计划验证方式 |
| --- | --- | --- | --- |
| **阶段一** | `#71` | 1. `shell.image` 含 `${VAR}` 时在容器启动参数中正确展开；<br>2. `shell` 省略或指定 `registry_credential` 时可从环境绑定私有仓拉取镜像（`docker --config` / `--authfile` / K8s `imagePullSecrets` 无残留）；<br>3. `type: image_build` 与 `type: kaniko_build` 均通过校验与调度；<br>4. `Host` 档执行显式 `shell.image` 时按确认策略告警或拦截。 | `cargo test --workspace -j 1`（新增别名、变量替换、`Host` 策略单测）；<br>CCE 回归脚本验证 `/api/pipelines/validate` 与真实私有仓 `shell` 构建日志。 |
| **阶段二** | `#72` | 1. 设 `default_image` 且步骤省略 `image` 时自动继承，步骤显式设置时可覆盖；<br>2. 四级优先级与 `image_aliases`/`registry_mirrors` 一致；<br>3. `referenced_image_specs()` 完整提取继承镜像。 | `cargo test --workspace -j 1`；<br>`npm --prefix frontend run build`；<br>校验接口返回完整预检镜像清单。 |
| **阶段三** | `#73` | 1. `git_clone -> shell(workspace: true) -> image_build/container_deploy` 在远程容器主机（含 `ssh_cli_podman`）真实打通源码与产物流转，构建后远端无临时目录与 Git 凭据残留；<br>2. 外部 K8s 环境触发含 `workspace: true` 的流水线可跨步骤流转源码与产物且自动清理临时资源。 | 单元测试覆盖路径映射、POSIX 转义与超时清理 `trap`；<br>在 `113-docker` 与外部 K8s 环境运行端到端源码编译部署流水线验证并检查清理结果。 |

---

## 6. 待确认事项（需用户拍板后锁定正式计划）

| 编号 | 待确认问题 | 可选方案 | 对计划与工作量的影响 | 用户回应 |
| --- | --- | --- | --- | --- |
| **D1** | `Host` 执行档遇到显式 `shell.image` 时的默认行为？ | **A（推荐）**：默认在日志输出强告警并保持向后兼容，另提供严格开关拦截；<br>**B**：默认直接失败拒绝，防止环境静默不一致。 | 仅影响阶段一 `#71` 默认分支与单测断言。 | 待确认 |
| **D2** | Remote Docker 工作区传输首选架构（`#73`）？ | **A（推荐）**：控制面 `git_clone` 后按需 `tar-over-SSH` 同步（Git 凭据不出控制面、兼容 `ssh_deploy`）；<br>**B**：`git_clone` 下沉到远程容器/主机执行（适合超大仓库且目标机直连 Git）。 | 决定 `#73` 核心传输实现与是否同时解锁 `ssh_cli_*` 本地构建上下文。 | 待确认 |
| **D3** | 外部 Kubernetes 跨步骤工作区首选架构（`#73`）？ | **A（推荐）**：基于 `StorageClass` 的每构建临时 PVC（自动回收）；<br>**B**：对象存储 / 控制面归档中转（无 `StorageClass` 依赖）。 | 决定外部 K8s 集群前置要求与 `kubernetes.rs` Pod 挂载改造范围。 | 待确认 |
| **D4** | 实施授权与 Milestone 安排？ | **A**：合并 `PR #69` 后按 `#71 -> #72 -> #73` 逐阶段推进；<br>**B**：仅先将 `#71` 纳入当前迭代，`#72` 随 `#67`/`#68` 推进，`#73` 单独排期。 | 决定后续正式 `must` 标签、Milestone 归属与编码启动顺序。 | 待确认 |
