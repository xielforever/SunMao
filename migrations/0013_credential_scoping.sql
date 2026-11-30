-- 凭证项目级作用域隔离（global / project）
ALTER TABLE credentials
    ADD COLUMN IF NOT EXISTS scope TEXT NOT NULL DEFAULT 'global'
        CHECK (scope IN ('global', 'project')),
    ADD COLUMN IF NOT EXISTS project_id UUID REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE credentials
    DROP CONSTRAINT IF EXISTS chk_credentials_scope_project;

ALTER TABLE credentials
    ADD CONSTRAINT chk_credentials_scope_project CHECK (
        (scope = 'global' AND project_id IS NULL)
        OR (scope = 'project' AND project_id IS NOT NULL)
    );

-- 替换全局唯一名称约束为：全局内唯一 + 单项目内唯一
ALTER TABLE credentials DROP CONSTRAINT IF EXISTS credentials_name_key;

CREATE UNIQUE INDEX IF NOT EXISTS uq_credentials_global_name
    ON credentials (name) WHERE scope = 'global';

CREATE UNIQUE INDEX IF NOT EXISTS uq_credentials_project_name
    ON credentials (project_id, name) WHERE scope = 'project';

CREATE INDEX IF NOT EXISTS idx_credentials_project_id
    ON credentials (project_id) WHERE project_id IS NOT NULL;
