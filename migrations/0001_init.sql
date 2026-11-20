-- SunMao 核心表结构
-- 项目、流水线、构建、构建步骤、凭证

CREATE TABLE projects (
    id             UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name           TEXT NOT NULL UNIQUE,
    description    TEXT DEFAULT '',
    repo_url       TEXT NOT NULL,
    default_branch TEXT NOT NULL DEFAULT 'master',
    credential_id  UUID,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE pipelines (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id  UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    definition  JSONB NOT NULL,
    version     INTEGER NOT NULL DEFAULT 1,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE(project_id, name)
);

CREATE TABLE builds (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    pipeline_id  UUID NOT NULL REFERENCES pipelines(id) ON DELETE CASCADE,
    number       INTEGER NOT NULL,
    status       TEXT NOT NULL DEFAULT 'pending',
    branch       TEXT NOT NULL DEFAULT 'master',
    commit_sha   TEXT,
    commit_msg   TEXT,
    triggered_by TEXT NOT NULL DEFAULT 'manual',
    started_at   TIMESTAMPTZ,
    finished_at  TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE build_steps (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    build_id    UUID NOT NULL REFERENCES builds(id) ON DELETE CASCADE,
    step_name   TEXT NOT NULL,
    step_type   TEXT NOT NULL,
    step_order  SMALLINT NOT NULL,
    status      TEXT NOT NULL DEFAULT 'pending',
    log_output  TEXT DEFAULT '',
    metadata    JSONB DEFAULT '{}',
    started_at  TIMESTAMPTZ,
    finished_at TIMESTAMPTZ
);

CREATE TABLE credentials (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name       TEXT NOT NULL UNIQUE,
    cred_type  TEXT NOT NULL,
    data       JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
