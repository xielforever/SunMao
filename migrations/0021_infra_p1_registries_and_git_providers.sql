-- P1: 独立制品与镜像仓库资产 (artifact_registries) + 代码托管源 (git_providers)

-- 1. 制品与镜像仓库表（统一覆盖 OCI/Docker 镜像仓库 与 HTTP Helm 仓库）
CREATE TABLE IF NOT EXISTS artifact_registries (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name               TEXT NOT NULL UNIQUE,
    kind               TEXT NOT NULL CHECK (kind IN ('oci', 'helm_http')),
    endpoint           TEXT NOT NULL,
    default_namespace  TEXT NOT NULL DEFAULT '',
    credential_id      UUID REFERENCES credentials(id) ON DELETE RESTRICT,
    tls_verify         BOOLEAN NOT NULL DEFAULT true,
    ca_cert            TEXT,
    is_mirror_proxy    BOOLEAN NOT NULL DEFAULT false,
    mirror_for         TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    scope              TEXT NOT NULL DEFAULT 'global' CHECK (scope IN ('global', 'project')),
    project_id         UUID REFERENCES projects(id) ON DELETE CASCADE,
    description        TEXT NOT NULL DEFAULT '',
    last_tested_at     TIMESTAMPTZ,
    last_test_ok       BOOLEAN,
    last_test_message  TEXT,
    last_test_details  JSONB,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT artifact_registries_scope_project_ck CHECK (
        (scope = 'global' AND project_id IS NULL) OR
        (scope = 'project' AND project_id IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS idx_artifact_registries_credential_id ON artifact_registries(credential_id);
CREATE INDEX IF NOT EXISTS idx_artifact_registries_scope_project ON artifact_registries(scope, project_id);

-- 2. 代码托管源表（GitLab / GitHub / Gitee / Generic 实例）
CREATE TABLE IF NOT EXISTS git_providers (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name               TEXT NOT NULL UNIQUE,
    provider           TEXT NOT NULL CHECK (provider IN ('gitlab', 'github', 'gitee', 'generic')),
    base_url           TEXT NOT NULL,
    api_base_url       TEXT NOT NULL DEFAULT '',
    credential_id      UUID REFERENCES credentials(id) ON DELETE RESTRICT,
    webhook_secret_enc TEXT,
    tls_verify         BOOLEAN NOT NULL DEFAULT true,
    ca_cert            TEXT,
    description        TEXT NOT NULL DEFAULT '',
    last_tested_at     TIMESTAMPTZ,
    last_test_ok       BOOLEAN,
    last_test_message  TEXT,
    last_test_details  JSONB,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_git_providers_credential_id ON git_providers(credential_id);

-- 3. 项目关联代码托管源与独立 Webhook 密钥
ALTER TABLE projects
    ADD COLUMN IF NOT EXISTS git_provider_id UUID REFERENCES git_providers(id) ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS repo_full_name TEXT,
    ADD COLUMN IF NOT EXISTS webhook_secret_enc TEXT;

CREATE INDEX IF NOT EXISTS idx_projects_git_provider_id ON projects(git_provider_id);

-- 4. 执行环境镜像仓关联切换为指向 artifact_registries
ALTER TABLE execution_environments
    ADD COLUMN IF NOT EXISTS default_registry_id UUID REFERENCES artifact_registries(id) ON DELETE RESTRICT;

ALTER TABLE execution_environment_registries
    ADD COLUMN IF NOT EXISTS registry_id UUID REFERENCES artifact_registries(id) ON DELETE RESTRICT;

-- 5. 存量迁移回填：从现有 cred_type = 'registry' 自动建立同名 artifact_registries(kind = 'oci')
INSERT INTO artifact_registries (
    name, kind, endpoint, default_namespace, credential_id, tls_verify, scope, project_id, description
)
SELECT
    c.name,
    'oci',
    COALESCE(NULLIF(btrim(c.data->>'registry'), ''), NULLIF(btrim(c.data->>'registry_host'), ''), 'docker.io'),
    COALESCE(btrim(c.data->>'namespace'), ''),
    c.id,
    CASE WHEN lower(COALESCE(c.data->>'tls_verify', 'true')) = 'false' THEN false ELSE true END,
    c.scope,
    c.project_id,
    c.description
FROM credentials c
WHERE c.cred_type = 'registry'
ON CONFLICT (name) DO NOTHING;

DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'execution_environments' AND column_name = 'default_registry_credential_id'
    ) THEN
        UPDATE execution_environments e
        SET default_registry_id = ar.id
        FROM artifact_registries ar
        WHERE e.default_registry_credential_id = ar.credential_id
          AND e.default_registry_id IS NULL;

        ALTER TABLE execution_environments DROP COLUMN IF EXISTS default_registry_credential_id;
    END IF;

    IF EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_name = 'execution_environment_registries' AND column_name = 'credential_id'
    ) THEN
        UPDATE execution_environment_registries eer
        SET registry_id = ar.id
        FROM artifact_registries ar
        WHERE eer.credential_id = ar.credential_id
          AND eer.registry_id IS NULL;

        DELETE FROM execution_environment_registries WHERE registry_id IS NULL;

        ALTER TABLE execution_environment_registries ALTER COLUMN registry_id SET NOT NULL;
        ALTER TABLE execution_environment_registries DROP CONSTRAINT IF EXISTS execution_environment_registries_pkey;
        ALTER TABLE execution_environment_registries ADD PRIMARY KEY (environment_id, registry_id, repo_prefix);
        ALTER TABLE execution_environment_registries DROP COLUMN IF EXISTS credential_id;
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_env_registries_registry_id
    ON execution_environment_registries(registry_id);
