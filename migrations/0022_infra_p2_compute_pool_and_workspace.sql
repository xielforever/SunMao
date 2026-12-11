-- P2: 主机与主机组资产 + execution_environments 原地升级为 container_clusters
--     + 双共享工作区后端 (object_store & kube_pvc) + helm_chart_versions + RBAC 权限迁移

-- 1. SSH 主机台账表（服务 ssh_deploy 与 docker_host SSH 节点复用）
CREATE TABLE IF NOT EXISTS ssh_hosts (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name               TEXT NOT NULL UNIQUE,
    address            TEXT NOT NULL,
    port               INTEGER NOT NULL DEFAULT 22 CHECK (port BETWEEN 1 AND 65535),
    username           TEXT NOT NULL DEFAULT 'root',
    credential_id      UUID NOT NULL REFERENCES credentials(id) ON DELETE RESTRICT,
    env_tag            TEXT NOT NULL DEFAULT 'dev',
    labels             JSONB NOT NULL DEFAULT '{}'::jsonb,
    scope              TEXT NOT NULL DEFAULT 'global' CHECK (scope IN ('global', 'project')),
    project_id         UUID REFERENCES projects(id) ON DELETE CASCADE,
    description        TEXT NOT NULL DEFAULT '',
    os_info            TEXT,
    docker_detected    BOOLEAN NOT NULL DEFAULT false,
    detected_runtime   TEXT,
    last_tested_at     TIMESTAMPTZ,
    last_test_ok       BOOLEAN,
    last_test_message  TEXT,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT ssh_hosts_scope_project_ck CHECK (
        (scope = 'global' AND project_id IS NULL) OR
        (scope = 'project' AND project_id IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS idx_ssh_hosts_credential_id ON ssh_hosts(credential_id);
CREATE INDEX IF NOT EXISTS idx_ssh_hosts_env_tag ON ssh_hosts(env_tag);
CREATE INDEX IF NOT EXISTS idx_ssh_hosts_scope_project ON ssh_hosts(scope, project_id);

-- 2. 主机组与有序成员表（支持灰度/滚动批序编排）
CREATE TABLE IF NOT EXISTS ssh_host_groups (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name               TEXT NOT NULL UNIQUE,
    env_tag            TEXT NOT NULL DEFAULT 'dev',
    description        TEXT NOT NULL DEFAULT '',
    scope              TEXT NOT NULL DEFAULT 'global' CHECK (scope IN ('global', 'project')),
    project_id         UUID REFERENCES projects(id) ON DELETE CASCADE,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT ssh_host_groups_scope_project_ck CHECK (
        (scope = 'global' AND project_id IS NULL) OR
        (scope = 'project' AND project_id IS NOT NULL)
    )
);

CREATE TABLE IF NOT EXISTS ssh_host_group_members (
    group_id           UUID NOT NULL REFERENCES ssh_host_groups(id) ON DELETE CASCADE,
    host_id            UUID NOT NULL REFERENCES ssh_hosts(id) ON DELETE RESTRICT,
    sort_order         INT NOT NULL DEFAULT 100,
    PRIMARY KEY (group_id, host_id)
);

CREATE INDEX IF NOT EXISTS idx_ssh_host_group_members_host_id ON ssh_host_group_members(host_id);

-- 3. 原地将 execution_environments 演进升级为 container_clusters
DO $$
BEGIN
    IF to_regclass('container_clusters') IS NULL AND to_regclass('execution_environments') IS NOT NULL THEN
        ALTER TABLE execution_environments RENAME TO container_clusters;
    END IF;
    IF to_regclass('container_cluster_registries') IS NULL AND to_regclass('execution_environment_registries') IS NOT NULL THEN
        ALTER TABLE execution_environment_registries RENAME TO container_cluster_registries;
    END IF;
    IF EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'container_cluster_registries' AND column_name = 'environment_id'
    ) THEN
        ALTER TABLE container_cluster_registries RENAME COLUMN environment_id TO cluster_id;
    END IF;
END $$;

ALTER TABLE container_clusters
    ADD COLUMN IF NOT EXISTS roles TEXT[] NOT NULL DEFAULT ARRAY['build_runner', 'deploy_target']::TEXT[],
    ADD COLUMN IF NOT EXISTS ssh_host_id UUID REFERENCES ssh_hosts(id) ON DELETE RESTRICT,
    ADD COLUMN IF NOT EXISTS env_tag TEXT NOT NULL DEFAULT 'dev',
    ADD COLUMN IF NOT EXISTS labels JSONB NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN IF NOT EXISTS allowed_namespaces TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    ADD COLUMN IF NOT EXISTS scope TEXT NOT NULL DEFAULT 'global',
    ADD COLUMN IF NOT EXISTS project_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    ADD COLUMN IF NOT EXISTS workspace_mode TEXT NOT NULL DEFAULT 'local_hostpath',
    ADD COLUMN IF NOT EXISTS workspace_config JSONB NOT NULL DEFAULT '{}'::jsonb;

-- 4. 规范化存量 kind 与 auth_mode（local_docker / remote_docker 收口为 docker_host）
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS execution_environments_kind_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS execution_environments_auth_mode_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS remote_docker_requires_host;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS container_clusters_kind_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS container_clusters_auth_mode_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS container_clusters_roles_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS container_clusters_scope_project_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS container_clusters_workspace_mode_check;
ALTER TABLE container_clusters DROP CONSTRAINT IF EXISTS container_clusters_docker_endpoint_check;

UPDATE container_clusters
SET auth_mode = 'local',
    kind = 'docker_host'
WHERE kind = 'local_docker';

UPDATE container_clusters
SET kind = 'docker_host'
WHERE kind = 'remote_docker';

ALTER TABLE container_clusters
    ADD CONSTRAINT container_clusters_kind_check
        CHECK (kind IN ('in_cluster_kubernetes', 'kubernetes', 'docker_host')),
    ADD CONSTRAINT container_clusters_auth_mode_check
        CHECK (auth_mode IN ('service_account', 'kubeconfig', 'local', 'none', 'tls', 'ssh', 'ssh_host')),
    ADD CONSTRAINT container_clusters_roles_check
        CHECK (cardinality(roles) > 0 AND roles <@ ARRAY['build_runner', 'deploy_target']::TEXT[]),
    ADD CONSTRAINT container_clusters_scope_project_check
        CHECK (
            scope IN ('global', 'project') AND
            ((scope = 'global' AND project_id IS NULL) OR (scope = 'project' AND project_id IS NOT NULL))
        ),
    ADD CONSTRAINT container_clusters_workspace_mode_check
        CHECK (workspace_mode IN ('local_hostpath', 'kube_pvc', 'object_store')),
    ADD CONSTRAINT container_clusters_docker_endpoint_check
        CHECK (
            kind <> 'docker_host' OR
            auth_mode = 'local' OR
            (auth_mode = 'ssh_host' AND ssh_host_id IS NOT NULL) OR
            (auth_mode IN ('none', 'tls', 'ssh') AND docker_host IS NOT NULL AND btrim(docker_host) <> '')
        );

DROP INDEX IF EXISTS execution_environments_one_default_per_tier;
DROP INDEX IF EXISTS execution_environments_one_in_cluster;

CREATE UNIQUE INDEX IF NOT EXISTS container_clusters_one_build_default_per_tier
    ON container_clusters ((CASE WHEN kind IN ('kubernetes', 'in_cluster_kubernetes') THEN 'k8s' ELSE 'docker' END))
    WHERE is_default AND 'build_runner' = ANY(roles);

CREATE UNIQUE INDEX IF NOT EXISTS container_clusters_one_in_cluster
    ON container_clusters (kind)
    WHERE kind = 'in_cluster_kubernetes';

CREATE INDEX IF NOT EXISTS idx_container_clusters_ssh_host_id ON container_clusters(ssh_host_id);
CREATE INDEX IF NOT EXISTS idx_container_clusters_scope_project ON container_clusters(scope, project_id);

-- 5. 平台托管 Helm Chart 版本历史表
CREATE TABLE IF NOT EXISTS helm_chart_versions (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    chart_id           UUID NOT NULL REFERENCES helm_charts(id) ON DELETE CASCADE,
    version            TEXT NOT NULL,
    files              JSONB NOT NULL,
    changelog          TEXT NOT NULL DEFAULT '',
    created_by         TEXT NOT NULL DEFAULT 'system',
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (chart_id, version)
);

INSERT INTO helm_chart_versions (chart_id, version, files, changelog)
SELECT id, version, files, 'migrated from initial helm_charts'
FROM helm_charts
ON CONFLICT (chart_id, version) DO NOTHING;

-- 6. 严格权限迁移：将存量 environment.read / environment.manage 迁移为 cluster.read / cluster.manage
UPDATE users
SET global_permissions = ARRAY(
    SELECT DISTINCT CASE
        WHEN p = 'environment.read' THEN 'cluster.read'
        WHEN p = 'environment.manage' THEN 'cluster.manage'
        ELSE p
    END
    FROM unnest(global_permissions) AS p
)
WHERE global_permissions && ARRAY['environment.read', 'environment.manage'];

UPDATE api_tokens
SET scopes = ARRAY(
    SELECT DISTINCT CASE
        WHEN s = 'environment.read' THEN 'cluster.read'
        WHEN s = 'environment.manage' THEN 'cluster.manage'
        ELSE s
    END
    FROM unnest(scopes) AS s
)
WHERE scopes && ARRAY['environment.read', 'environment.manage'];
