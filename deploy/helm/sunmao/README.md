# SunMao Helm Chart

用于将 SunMao CI/CD 平台（`sunmao-server` + `sunmao-frontend` + `postgres` + RBAC）部署到华为云 CCE 或标准 Kubernetes 集群。

遵循华为云 CCE Helm v3 模板规范（`apiVersion: v2`、标准目录结构、与 SWR 一致的镜像地址配置）。

## 前提条件

- Kubernetes 1.24+（已验证华为云 CCE 1.34）
- Helm 3.8+
- SWR 镜像仓库中已存在 `sunmao-server`、`sunmao-frontend`、`postgres` 镜像

## 快速部署（CLI）

```bash
helm upgrade --install sunmao deploy/helm/sunmao -n sunmao \
  -f deploy/helm/sunmao/values-dev-cce.yaml \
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
| `postgres.persistence.enabled` | 是否使用 PVC 持久化（`false` 为 `emptyDir` 临时存储） | `false` |
| `config.executor.buildNamespace` | 构建 Pod 所在命名空间（留空默认同 Release 命名空间） | `""` |
| `config.auth.enabled` | 是否开启登录认证 | `true` |
| `service.type` | 集群内 Service 类型 | `ClusterIP` |
| `service.external.enabled` | 是否额外创建外部访问 Service | `false` |
