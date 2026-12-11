-- P0: 支持 in_cluster_kubernetes 一等公民、修复默认环境分档、新增平台工具链基线表

-- 1. 扩展 execution_environments 的 kind 与 auth_mode 约束
ALTER TABLE execution_environments
    DROP CONSTRAINT IF EXISTS execution_environments_kind_check;

ALTER TABLE execution_environments
    DROP CONSTRAINT IF EXISTS execution_environments_auth_mode_check;

ALTER TABLE execution_environments
    ADD CONSTRAINT execution_environments_kind_check
        CHECK (kind IN ('local_docker', 'remote_docker', 'kubernetes', 'in_cluster_kubernetes'));

ALTER TABLE execution_environments
    ADD CONSTRAINT execution_environments_auth_mode_check
        CHECK (auth_mode IN ('none', 'tls', 'ssh', 'kubeconfig', 'service_account'));

-- 2. 修复分档唯一默认约束：in_cluster_kubernetes 与 kubernetes 同属 k8s 档
DROP INDEX IF EXISTS execution_environments_one_default_per_tier;

CREATE UNIQUE INDEX execution_environments_one_default_per_tier
    ON execution_environments ((CASE WHEN kind IN ('kubernetes', 'in_cluster_kubernetes') THEN 'k8s' ELSE 'docker' END))
    WHERE is_default;

-- 3. 限制最多存在一条 in_cluster_kubernetes 记录（代表当前 SunMao 自身所在集群）
CREATE UNIQUE INDEX IF NOT EXISTS execution_environments_one_in_cluster
    ON execution_environments (kind)
    WHERE kind = 'in_cluster_kubernetes';

-- 4. 平台级配置键值表（承载 toolchain_baseline 等可视化基础设施基线）
CREATE TABLE IF NOT EXISTS platform_settings (
    setting_key TEXT PRIMARY KEY,
    value       JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_by  TEXT NOT NULL DEFAULT 'system',
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
