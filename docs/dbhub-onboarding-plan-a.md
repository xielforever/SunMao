# 计划 A（修订版）：SunMao 平台侧改造与配置

> 状态：已修订并推进中 · 2026-11-27
> 范围：SunMao 平台配置与流水线编排，不含 DBHub 代码仓库改动（DBHub 仓库侧变更由计划 B 承接）
> 本阶段不做：不修改 SunMao 业务代码、不改动现有 SunMao Helm Release、不新建执行环境、不启用 `clusterWideHelm`

---

## 0. 本次修订要点（对照初版）

| 序号 | 初版隐患（已结合代码与 CCE 现网核实） | 修订方案 |
| --- | --- | --- |
| R1 | `env.TAG: "${COMMIT_SHA_SHORT}-${BUILD_NUMBER}"` 不会二次展开（`substitute_env` 为单遍替换，且 `COMMIT_SHA_SHORT` 在 `git_clone` 后才写入），会导致 Kaniko 推送非法 tag | 去掉 `env.TAG`，在 `clone` 之后的步骤直接引用 `${COMMIT_SHA_SHORT}-${BUILD_NUMBER}`；将打印 commit/tag 的 `print` 移至 `clone` 之后 |
| R2 | `verify-frontend` 使用 `health_check`，会用 SunMao 自身 SA 跨命名空间查询 `dbhub` Deployment，必报 `403 Forbidden` | 前置 `helm_deploy` 已带 `wait: true` + `atomic: true` 完成就绪等待；`verify-frontend` 改为 `http_request` 探活 `/healthz`，并前置 5s `wait` 避开 Service 规则同步抖动 |
| R3 | Kaniko `resources: {cpu: "4", memory: 8Gi}` 会同时写入 `requests` 与 `limits`；现网 SunMao 所在节点 `10.240.126.194` 剩余可调度 Requests 仅约 `1765m CPU / 4.58Gi RAM`，必卡 `Pending` | 调整为 `build-backend: {cpu: "1500m", memory: "4Gi"}`、`build-frontend: {cpu: "1", memory: "3Gi"}` 并保持顺序构建；将 Kaniko `requests/limits` 拆分纳入 SunMao 下一轮 P1 改进 |
| R4 | 4.3 节 Webhook 写“与 `SUNMAO_WEBHOOK_SECRET` 一致”，且未明确公网可达路径 | 现网已切入 Nacos 3 全托管模式，Webhook 口令在 Nacos `sunmao.toml` `[gitee].webhook_secret`；SunMao 当前为 `ClusterIP`，公网触发需补仅暴露 `/api/webhooks/gitee` 的 HTTPS Ingress/ELB 入口 |
| R5 | 现网 DBHub Helm Release Rev 40 的 `backend.extraVolumes` 使用 `projected` 卷（同时挂载 `dbhub-datastore-ca` 与 `dbhub-report44-fixture-ca`），初版 `values_inline` 漏掉了后者，升级会破坏现有 CA 信任链 | 按现网 Rev 40 完整保留 `projected` 卷定义，并补齐真实 `ELB_ID` 与 `DBHUB_TARGET_ALLOWLIST`；`render-check` 去掉高权限 `kubeconfig_credential` 并显式锁定 `helm_version: "3.17"` |
| R6 | 第 6 节要求验收回滚流水线，但第 5 节未提供定义 | 补齐独立的 `dbhub-cce-rollback` 流水线（支持默认回滚上一版或通过 `REVISION` 指定目标版本 + 发布后 3 项 HTTP 探活） |

---

## 1. 目标

让 SunMao 承担 DBHub 的完整 CI/CD：从 Gitee 镜像仓检出源码，在集群内用 Kaniko 顺序构建前后端镜像并推送到 SWR，再通过原生 `helm_deploy` + `dbhub-kubeconfig` 凭证发布到 CCE 集群 `xyc` 的 `dbhub` 命名空间，最后完成集群内跨命名空间 HTTP 验收，并具备一键回滚能力。

---

## 2. 现状（已核实 · 2026-11-27）

| 项 | 现状 |
| --- | --- |
| 部署位置 | 与 DBHub 同集群（CCE `xyc`）；SunMao 运行于命名空间 `sunmao`，Pod `sunmao-58bd6b9cbf-6fqfw` 位于节点 `10.240.126.194` |
| 节点余量 | 节点 `10.240.126.194` Allocatable `15890m CPU / 29740Mi RAM`，已分配 Requests `14125m (88%) / 25049Mi (84%)`，**剩余可调度约 `1765m CPU / 4691Mi RAM`** |
| 配置与访问 | Nacos 3 全托管模式（`manageAllConfig: true`，`sunmao/DEFAULT_GROUP/sunmao.toml`）；Service `sunmao` 为 `ClusterIP`（`10.247.153.74`），暂无公网 Ingress/ELB |
| 执行镜像 | Kaniko `swr.cn-east-2.myhuaweicloud.com/dx_x2era/kaniko-executor:v1.23.2`；Git `.../alpine-git:latest`；Helm 多版本镜像 `.../alpine-helm:3.14.4` 与 `3.17.3` |
| SWR | 区域 `cn-east-2`，组织 `dx_x2era`，`sunmao` 命名空间已有 `swr-pull-secret` |
| DBHub 现网 Release | `dbhub`（ns `dbhub`，Rev 40，`deployed`）；已存在 `dbhub-runtime`、`default-secret`、`dbhub-datastore-ca`、`dbhub-report44-fixture-ca`、`dbhub-postgres`、`dbhub-redis` |
| 已支持步骤 | `git_clone`、`kaniko_build`（含 `--cache=true`）、`helm_deploy`、`health_check`、`http_request`、`shell`、`manual_approval`、`notification`、`wait`、`print`、`if/while/for_each`、`render_template`、`container_deploy`、`ssh_deploy` |
| `helm_deploy` 能力 | `upgrade(--install)`、`rollback`、`uninstall`、`template`；`helm_version` 多版本选择；`chart`/`chart_template`/`platform://`/HTTP Repo/OCI；`values_files`、`values_inline`、`set`（`--set-string`）、`set_secrets`、`kubeconfig_credential`、`registry_credential`、`atomic`、`wait`、`dry_run`、`extra_args`、`timeout_secs` |
| Webhook | `POST /api/webhooks/gitee`；按 `repo_url` 匹配项目（兼容带/不带 `.git`）；校验 Nacos `[gitee].webhook_secret`；仅推送到默认分支时触发 |

---

## 3. SunMao 平台侧后续补强清单（不阻塞本阶段，按优先级排期）

| 优先级 | # | 缺口 | 对 DBHub / 后续项目的影响 | 建议的 SunMao 改动 |
| --- | --- | --- | --- | --- |
| **P0** | A3.0a | Webhook 触发未回填 `params.default`，且未复用 `insert_initial_build_steps` | 依赖 `DEPLOY=false` 默认值时仅靠 `eval_legacy` 碰巧未报错，日志会打印 `${DEPLOY}`，用复杂 `when` 或 `if/while` 会异常 | `webhooks.rs` 复用 `resolve_build_params` 与 `insert_initial_build_steps`，`runner.rs` 兜底注入未提供的 `param.default` |
| **P0** | A3.0b | `env` 变量不支持嵌套/多遍展开 | 不能在 `env` 中声明 `TAG: "${COMMIT_SHA_SHORT}-${BUILD_NUMBER}"` | `substitute_env` 支持有限轮次（如最多 3 轮）展开 |
| **P1** | A3.5 | 无单流水线并发互斥（仅全局 `max_concurrent=3`） | 连续 push 并发执行 `helm upgrade` 会撞 `another operation is in progress` 并锁死 Release | 增加 per-pipeline 排队锁或 `cancel-in-progress` |
| **P1** | A3.0c | Kaniko Pod 将 `resources` 同时设为 `requests` 与 `limits` | CCE 节点高分配率下大内存/高核构建易卡 `Pending`，无法并行构建前后端 | `build_kaniko_pod` 拆分 `requests` 与 `limits`（支持 DSL 独立配置或按比例下调 `requests`） |
| **P1** | A3.0d | `health_check` 不支持 `kubeconfig_credential` 且强依赖 K8s Deployment 查询 | 无法直接用于跨命名空间就绪 + HTTP 轮询探活 | 为 `health_check` 增加可选 `kubeconfig_credential`，并允许省略 `deployment` 走纯 HTTP 轮询模式 |
| **P1** | A3.2 | `shell` 步骤无 `kubeconfig_credential` 参数 | 流水线内无法 `kubectl exec` 比对 `schema_migrations` | 复用 `helm_deploy` 的临时 Secret 挂载逻辑，为 `shell` 增加 `kubeconfig_credential` |
| **P2** | A3.1 | 无步骤输出，Kaniko 推送后的 digest 无法回传后续步骤 | 只能按不可变 tag 发布，无法 `@sha256` 固定 | 轻量实现 Kaniko `--digest-file` 写入并回填 `<STEP>_DIGEST` 到 `env` |
| **P2** | A3.4 | 无 `helm lint` | 严格 Chart 校验只能在本地做 | `HelmAction` 增加 `Lint` 分支 |
| **P3** | A3.3 / A3.6 / A3.7 | GitHub Webhook / 步骤 Pod 挂 RWX PVC / `http_request` 引用加密凭据 | 多节点调度与自动化登录验收受限（注：Helm Chart 已预留 `config.executor.workspacePvcClaim`，仅缺步骤 Pod 挂载 PVC） | 按需迭代 |

---

## 4. 平台侧配置（零改代码即可完成）

### 4.1 凭证

| 名称 | 类型 | 字段 | 用途与安全要求 |
| --- | --- | --- | --- |
| `gitee` | `gitee_token` | `token`（已存在） | 检出 Gitee 镜像仓 `Forget-Me-Not/DBHub.git` |
| `swr-auth` | `swr_auth` | `registry=swr.cn-east-2.myhuaweicloud.com`、`username=cn-east-2@<AK>`、`password=<SK>` | Kaniko 推送前后端镜像与缓存到 SWR |
| `dbhub-kubeconfig` | `kubeconfig` | `content`（仅限 `dbhub` 命名空间权限的专用 SA kubeconfig） | `helm_deploy.kubeconfig_credential` 跨命名空间发布与回滚；AES-256-GCM 加密存储 |

### 4.2 项目

- 名称：`DBHub`
- 仓库：`https://gitee.com/Forget-Me-Not/DBHub.git`（由 GitHub Actions 同步，SHA 与 GitHub `main` 一致）
- 默认分支：`main`
- 凭证：`gitee`

### 4.3 Gitee WebHook（公网暴露后配置）

- URL：`https://<SunMao Webhook 公网域名或 ELB>/api/webhooks/gitee`（建议仅路由 `/api/webhooks/gitee`，避免公网暴露管理面）
- 口令：与 Nacos `sunmao` / `DEFAULT_GROUP` / `sunmao.toml` 中 `[gitee].webhook_secret` 保持一致（Nacos 修改后热生效，无需重启 SunMao）
- 触发事件：Push（仅默认分支 `main` 触发）

### 4.4 流水线参数与变量

- 发布流水线 `params`：`DEPLOY`（`bool`，默认 `"false"`）
- 回滚流水线 `params`：`REVISION`（`string`，默认 `""`，留空回滚上一版本，填正整数回滚至指定 revision）
- 发布流水线 `env`：
  - `REGISTRY=swr.cn-east-2.myhuaweicloud.com/dx_x2era`
  - `NAMESPACE=dbhub`、`RELEASE=dbhub`
  - `KUBECONFIG_CRED=dbhub-kubeconfig`
  - `ELB_ID=80bf4df4-0b7c-459d-9539-fbd2242ce2a7`
  - `TARGET_ALLOWLIST=10.240.0.0/16,dbhub-report44-fixture.dbhub.svc:5432`
  - 不再定义嵌套的 `TAG`，镜像标签在 `clone` 之后统一写作 `${COMMIT_SHA_SHORT}-${BUILD_NUMBER}`

---

## 5. 流水线定义

### 5.1 发布流水线：`dbhub-cce-release`

> 建议与计划 B 中 DBHub 仓库的 `deploy/sunmao/pipeline.yaml` 同步；待计划 B 补充 `deploy/helm/dbhub/values-cce.yaml` 后，可进一步将静态 values 抽离到 `values_files` 简化内联片段。

```yaml
name: dbhub-cce-release
description: "DBHub：Gitee 检出 → Kaniko 构建 → Helm 渲染校验 / 发布到 CCE dbhub（Webhook 默认仅校验，手动 DEPLOY=true 才发布）"

env:
  REGISTRY: swr.cn-east-2.myhuaweicloud.com/dx_x2era
  NAMESPACE: dbhub
  RELEASE: dbhub
  KUBECONFIG_CRED: dbhub-kubeconfig
  ELB_ID: "80bf4df4-0b7c-459d-9539-fbd2242ce2a7"
  TARGET_ALLOWLIST: "10.240.0.0/16,dbhub-report44-fixture.dbhub.svc:5432"

params:
  - name: DEPLOY
    type: bool
    default: "false"
    description: "true 时执行 Helm 发布并探活；false 仅构建镜像并执行 helm template 校验"

steps:
  - type: git_clone
    name: clone
    url: ""
    branch: main
    credential: gitee
    workspace: true

  - type: print
    name: build-info
    message: "DBHub branch=${BRANCH} commit=${COMMIT_SHA_SHORT} build=#${BUILD_NUMBER} tag=${COMMIT_SHA_SHORT}-${BUILD_NUMBER} deploy=${DEPLOY}"

  - type: kaniko_build
    name: build-backend
    dockerfile: backend/Dockerfile.kaniko
    context: backend
    destination: ${REGISTRY}/dbhub-backend:${COMMIT_SHA_SHORT}-${BUILD_NUMBER}
    credential: swr-auth
    workspace: true
    timeout_secs: 1800
    resources: {cpu: "1500m", memory: 4Gi}

  - type: kaniko_build
    name: build-frontend
    dockerfile: frontend/Dockerfile.kaniko
    context: frontend
    destination: ${REGISTRY}/dbhub-frontend:${COMMIT_SHA_SHORT}-${BUILD_NUMBER}
    credential: swr-auth
    workspace: true
    timeout_secs: 1800
    resources: {cpu: "1", memory: 3Gi}

  - type: helm_deploy
    name: render-check
    action: template
    helm_version: "3.17"
    release: ${RELEASE}
    namespace: ${NAMESPACE}
    chart: deploy/helm/dbhub
    workspace: true
    values_inline: &dbhub_cce_values |
      imagePullSecrets:
        - name: default-secret
      existingSecret: dbhub-runtime
      config:
        DBHUB_TARGET_ALLOWLIST: "${TARGET_ALLOWLIST}"
      backend:
        replicas: 1
        image:
          repository: ${REGISTRY}/dbhub-backend
          tag: "${COMMIT_SHA_SHORT}-${BUILD_NUMBER}"
          pullPolicy: IfNotPresent
        audit:
          size: 2Gi
          storageClass: csi-disk
          existingClaim: ""
        extraVolumes:
          - name: datastore-ca
            projected:
              sources:
                - configMap:
                    name: dbhub-datastore-ca
                - configMap:
                    name: dbhub-report44-fixture-ca
                    items:
                      - key: report44-fixture-ca.pem
                        path: report44-fixture-ca.pem
        extraVolumeMounts:
          - name: datastore-ca
            mountPath: /etc/dbhub/trust
            readOnly: true
      frontend:
        replicas: 1
        image:
          repository: ${REGISTRY}/dbhub-frontend
          tag: "${COMMIT_SHA_SHORT}-${BUILD_NUMBER}"
          pullPolicy: IfNotPresent
        service:
          type: LoadBalancer
          externalTrafficPolicy: Cluster
          nodePort: 30591
          annotations:
            kubernetes.io/elb.class: union
            kubernetes.io/elb.health-check-flag: "off"
            kubernetes.io/elb.id: ${ELB_ID}
            kubernetes.io/elb.lb-algorithm: ROUND_ROBIN
            kubernetes.io/elb.security-pool-protocol: "off"
      ingress:
        enabled: false
      jdbc:
        enabled: false
      backup:
        enabled: false

  - type: helm_deploy
    name: release
    action: upgrade
    helm_version: "3.17"
    release: ${RELEASE}
    namespace: ${NAMESPACE}
    chart: deploy/helm/dbhub
    workspace: true
    kubeconfig_credential: ${KUBECONFIG_CRED}
    when: '${DEPLOY} == "true"'
    atomic: true
    wait: true
    timeout_secs: 900
    values_inline: *dbhub_cce_values

  - type: wait
    name: wait-settle
    duration_secs: 5
    when: '${DEPLOY} == "true"'

  - type: http_request
    name: verify-frontend
    url: http://dbhub-dbhub-frontend.dbhub.svc.cluster.local/healthz
    method: GET
    expect_status: 200
    when: '${DEPLOY} == "true"'

  - type: http_request
    name: verify-api-ready
    url: http://dbhub-dbhub-backend.dbhub.svc.cluster.local:8080/api/ready
    method: GET
    expect_status: 200
    when: '${DEPLOY} == "true"'

  - type: http_request
    name: verify-api-health
    url: http://dbhub-dbhub-backend.dbhub.svc.cluster.local:8080/api/health
    method: GET
    expect_status: 200
    when: '${DEPLOY} == "true"'

  - type: print
    name: done
    message: "DBHub 完成：images=${REGISTRY}/dbhub-*:${COMMIT_SHA_SHORT}-${BUILD_NUMBER} deploy=${DEPLOY}"
```

### 5.2 回滚流水线：`dbhub-cce-rollback`

```yaml
name: dbhub-cce-rollback
description: "DBHub：通过 Helm 原生 rollback 回滚 CCE dbhub 发布并执行服务探活"

env:
  NAMESPACE: dbhub
  RELEASE: dbhub
  KUBECONFIG_CRED: dbhub-kubeconfig

params:
  - name: REVISION
    type: string
    default: ""
    description: "目标 Helm revision（留空回滚到上一版本，填正整数如 40 回滚到指定版本）"

steps:
  - type: print
    name: start
    message: "DBHub rollback release=${RELEASE} namespace=${NAMESPACE} target_revision=${REVISION}"

  - type: helm_deploy
    name: rollback
    action: rollback
    helm_version: "3.17"
    release: ${RELEASE}
    namespace: ${NAMESPACE}
    kubeconfig_credential: ${KUBECONFIG_CRED}
    wait: true
    timeout_secs: 600
    extra_args:
      - "${REVISION}"

  - type: wait
    name: wait-settle
    duration_secs: 5

  - type: http_request
    name: verify-frontend
    url: http://dbhub-dbhub-frontend.dbhub.svc.cluster.local/healthz
    method: GET
    expect_status: 200

  - type: http_request
    name: verify-api-ready
    url: http://dbhub-dbhub-backend.dbhub.svc.cluster.local:8080/api/ready
    method: GET
    expect_status: 200

  - type: http_request
    name: verify-api-health
    url: http://dbhub-dbhub-backend.dbhub.svc.cluster.local:8080/api/health
    method: GET
    expect_status: 200

  - type: print
    name: done
    message: "DBHub rollback 完成：release=${RELEASE} namespace=${NAMESPACE}"
```

### 5.3 设计说明

- 无论 `DEPLOY=false` 还是 `DEPLOY=true`，均先执行离线 `render-check`（不挂 `kubeconfig_credential`），模板异常在动集群前即快速失败。
- 正式发布由页面手动触发并传入 `DEPLOY=true`；`helm upgrade --install` 搭配 `atomic: true` 与 `wait: true` 保证失败自动回滚且等待 Deployment 就绪。
- 刻意不使用 `extra_args: ["--reuse-values"]`，通过完整 `values_inline` 保持配置声明式一致，避免历史值漂移；且 `nodePort`、嵌套 `projected` 卷等类型化/结构化字段走 values 更可靠。
- 镜像 tag 含提交短 SHA 与构建号（`${COMMIT_SHA_SHORT}-${BUILD_NUMBER}`），不使用 `latest`。
- 数据库迁移由 DBHub 后端启动自动执行，`/api/ready` 返回 `200` 作为就绪判据；补齐 A3.2 后可追加流水线内 `schema_migrations` 核对。

---

## 6. 分阶段验收

### 阶段 6.1：平台侧就绪验收（2026-11-27 已完成实测）
- [x] SunMao 凭证 `gitee`（`99c0f6ba-4540-430c-968b-67b4ba999ce2`）、`swr-auth`（`10c9113e-3655-4fcb-b959-9941043ce2b7`）、`dbhub-kubeconfig`（`55234dbf-1609-4048-bdd7-69bcee83a92f`）保存成功且敏感字段脱敏/加密。
- [x] 项目 `DBHub`（`deebc7a5-89fb-462c-bfd8-3703acb974d5`）与流水线 `dbhub-cce-release`（`2ea185aa-e24e-4d6d-8a8a-c2304074a3a9`，v1，11 步；YAML 锚点 `&dbhub_cce_values`/`*dbhub_cce_values` 展开核验一致且包含 `dbhub-report44-fixture-ca`）、`dbhub-cce-rollback`（`72565850-5056-40d3-a856-fb6aff5c62bd`，v1，7 步）保存并通过 DSL 校验。
- [x] 从 `sunmao` Pod（`sunmao-58bd6b9cbf-6fqfw`，`10.0.0.64`）实测跨命名空间访问 `dbhub` 三个探活端点均返回 `HTTP/1.1 200 OK`（确认无 NetworkPolicy 阻断）。
- [x] 使用 `dbhub-kubeconfig` 核验最小权限：`can-i list secrets -n dbhub = yes`、`can-i update deployments -n dbhub = yes`、`can-i list pods -n sunmao = no`、`can-i list nodes = no`。

### 阶段 6.2：端到端发版与回滚验收（待计划 B 推送 `Dockerfile.kaniko` 及配置公网 Webhook 后执行）
- [ ] Webhook（或手动 `DEPLOY=false`）触发 `dbhub-cce-release`：Gitee 检出、前后端镜像推送到 SWR、`helm template` 渲染通过，集群 Release Rev 不变。
- [ ] 手动 `DEPLOY=true` 触发 `dbhub-cce-release`：Helm revision 递增，前后端各 1 副本就绪，3 个 HTTP 探活均返回 `200`，且 `datastore-ca` 仍包含 `dbhub-report44-fixture-ca`。
- [ ] 触发 `dbhub-cce-rollback`：Helm revision 递增，回退至上一镜像并全部探活通过。
- [ ] 若后续补齐 A3.2，追加流水线内 `schema_migrations` 比对。

---

## 7. 风险与控制

- **前置资源核对**：`dbhub-runtime`、`default-secret`、`dbhub-datastore-ca`、`dbhub-report44-fixture-ca`、`dbhub-postgres`、`dbhub-redis` 经核实均已存在于 `dbhub` 命名空间。
- **节点容量风险**：节点 `10.240.126.194` CPU Requests 已达 88%，本阶段前后端 Kaniko 必须**顺序执行**，不可配置并行；如后端 CGO 构建内存/CPU 吃紧，应优先实施 A3.0c（拆分 Kaniko `requests`/`limits`）或清理 `sunmao` 命名空间早期测试样本 Pod。
- **高权限凭证治理**：`dbhub-kubeconfig` 绑定 `dbhub` 命名空间独立 SA，经 SunMao AES-256-GCM 加密落库，并在 `render-check` 中不予挂载。
- **并发发布风险**：A3.5 落地前，连续推送或并发手动发布可能冲突，需人工错峰操作。
- **镜像不可变性**：A3.1 落地前无 digest 固定，严禁覆盖已发布的 `${COMMIT_SHA_SHORT}-${BUILD_NUMBER}` tag。
