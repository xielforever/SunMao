# SunMao Helm Chart

用于将 SunMao CI/CD 平台（`sunmao-server` + `sunmao-frontend` + 可选内置 `postgres:17-alpine` + RBAC）部署到华为云 CCE 或标准 Kubernetes 集群。

遵循华为云 CCE Helm v3 模板规范（`apiVersion: v2`、标准目录结构、与 SWR 一致的镜像地址配置）。

## 前提条件

- Kubernetes 1.24+（已验证华为云 CCE 1.34）
- Helm 3.8+
- SWR 镜像仓库中已存在 `sunmao-server`、`sunmao-frontend`（传统内置库模式另需 `postgres:17-alpine`）镜像

## 推荐方式：CCE 生产上线（接入 `infra` Nacos 3 + PostgreSQL 17 全新空库）

在该模式下，`config.nacos.manageAllConfig=true`、`postgres.enabled=false`、`config.nacos.failFast=true`：
- SunMao 所有平台配置元数据（含 `database.url`、`auth.*`、`auth.encryption_key`、`executor.*`、`swr.*`、`gitee.*`）均由 Nacos `sunmao.toml` 托管，并支持运行期安全热更新；
- K8s 侧仅保留 Nacos bootstrap 配置与连接凭据（`sunmao-nacos-secret`），不再注入会覆盖 Nacos 的 `DATABASE_URL` / `SUNMAO_AUTH_*` 环境变量。

### 1. 在 CCE `infra` Nacos 发布配置
在 Nacos 中创建命名空间 `sunmao` 及最小权限账号，参考 [deploy/nacos/sunmao.toml.example](../../nacos/sunmao.toml.example) 发布 `Data ID = sunmao.toml`（`Group = DEFAULT_GROUP`，格式 `TOML`），将 `[database].url` 指向 `infra` 的 PG 17 空库并填好强口令/密钥。

### 2. 使用 Helm 部署
```bash
helm upgrade --install sunmao deploy/helm/sunmao -n sunmao --create-namespace \
  -f deploy/helm/sunmao/values-prod-cce.yaml \
  --set swrPullSecret.username="<SWR_USER>" \
  --set swrPullSecret.password="<SWR_PASS>" \
  --set config.nacos.username="<NACOS_USER>" \
  --set config.nacos.password="<NACOS_PASS>"
```
若集群中已提前创建好 `swr-pull-secret` 和 `sunmao-nacos-secret`：
```bash
helm upgrade --install sunmao deploy/helm/sunmao -n sunmao \
  -f deploy/helm/sunmao/values-prod-cce.yaml \
  --set swrPullSecret.create=false \
  --set config.nacos.existingSecret=sunmao-nacos-secret
```

### 3. 上线验证
- 请求 `/readyz`，确认 `database: "connected"`、`database_version` 为 `17.x`，且 `config.source` 为 `"nacos"`、`config.last_reload_error` 为 `null`。
- 在 Nacos 修改动态项（如 `executor.max_concurrent`）发布，无需重启 Pod，再次查看 `/readyz` 可见 `config.reload_count` 递增且新值生效。

## 传统模式（内置 PostgreSQL 17，不启用 Nacos）

```bash
helm upgrade --install sunmao deploy/helm/sunmao -n sunmao --create-namespace \
  --set swrPullSecret.username="<SWR_USER>" \
  --set swrPullSecret.password="<SWR_PASS>" \
  --set postgres.password="<PG_PASS>" \
  --set config.auth.jwtSecret="<JWT_SECRET>" \
  --set config.auth.adminPassword="<ADMIN_PASS>" \
  --set config.auth.encryptionKey="<64_HEX_KEY>" \
  --set config.auth.webhookSecret="<WEBHOOK_SECRET>"
```

## 打包上传至华为云 CCE 控制台

```bash
helm package deploy/helm/sunmao
# 生成 sunmao-0.1.0.tgz，可在 CCE 控制台「应用模板 -> 我的模板 -> 上传模板」中上传安装
```

## 主要配置项

| 参数 | 说明 | 默认值 |
| --- | --- | --- |
| `server.image.repository` | 后端镜像地址（与 SWR 一致） | `swr.cn-east-2.myhuaweicloud.com/dx_x2era/sunmao-server` |
| `frontend.image.repository` | 前端镜像地址（与 SWR 一致） | `swr.cn-east-2.myhuaweicloud.com/dx_x2era/sunmao-frontend` |
| `postgres.enabled` | 是否启用内置 PostgreSQL（CCE 接外部 PG 17 时设为 `false`） | `true` |
| `postgres.image.tag` | 内置 PostgreSQL 镜像版本基线 | `17-alpine` |
| `config.nacos.enabled` | 是否接入 Nacos 3（配置中心 + 服务注册） | `false` |
| `config.nacos.manageAllConfig` | 是否开启 Nacos 全量配置托管（K8s 仅留 bootstrap 与 Nacos Secret） | `false` |
| `config.nacos.failFast` | Nacos 不可达或配置非法时是否拒绝启动（生产推荐 `true`） | `false` |
| `config.executor.buildNamespace` | 构建 Pod 所在命名空间（留空默认同 Release 命名空间） | `""` |
| `service.type` | 集群内 Service 类型 | `ClusterIP` |
