-- 执行环境登记增强：支持 Docker mTLS / SSH 认证、外部 Kubernetes 集群、启用控制与连通性探测记录

ALTER TABLE execution_environments
    DROP CONSTRAINT IF EXISTS execution_environments_kind_check;

ALTER TABLE execution_environments
    DROP CONSTRAINT IF EXISTS remote_docker_requires_host;

DROP INDEX IF EXISTS execution_environments_one_default;

ALTER TABLE execution_environments
    ADD COLUMN IF NOT EXISTS description TEXT NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS enabled BOOLEAN NOT NULL DEFAULT true,
    ADD COLUMN IF NOT EXISTS auth_mode TEXT NOT NULL DEFAULT 'none',
    ADD COLUMN IF NOT EXISTS credential_id UUID REFERENCES credentials(id) ON DELETE RESTRICT,
    ADD COLUMN IF NOT EXISTS k8s_namespace TEXT,
    ADD COLUMN IF NOT EXISTS last_tested_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS last_test_ok BOOLEAN,
    ADD COLUMN IF NOT EXISTS last_test_message TEXT,
    ADD COLUMN IF NOT EXISTS updated_at TIMESTAMPTZ NOT NULL DEFAULT now();

ALTER TABLE execution_environments
    ADD CONSTRAINT execution_environments_kind_check
        CHECK (kind IN ('local_docker', 'remote_docker', 'kubernetes'));

ALTER TABLE execution_environments
    ADD CONSTRAINT execution_environments_auth_mode_check
        CHECK (auth_mode IN ('none', 'tls', 'ssh', 'kubeconfig'));

ALTER TABLE execution_environments
    ADD CONSTRAINT remote_docker_requires_host
        CHECK (
            kind <> 'remote_docker' OR (docker_host IS NOT NULL AND btrim(docker_host) <> '')
        );

CREATE UNIQUE INDEX execution_environments_one_default_per_tier
    ON execution_environments ((CASE WHEN kind = 'kubernetes' THEN 'k8s' ELSE 'docker' END))
    WHERE is_default;
