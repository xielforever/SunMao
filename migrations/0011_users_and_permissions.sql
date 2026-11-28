-- 用户管理与 Jenkins 风格项目级权限矩阵

CREATE TABLE users (
    id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    username           TEXT NOT NULL UNIQUE,
    display_name       TEXT NOT NULL DEFAULT '',
    email              TEXT NOT NULL DEFAULT '',
    password_hash      TEXT NOT NULL,
    is_admin           BOOLEAN NOT NULL DEFAULT false,
    global_permissions TEXT[] NOT NULL DEFAULT ARRAY['overall.read']::TEXT[],
    is_active          BOOLEAN NOT NULL DEFAULT true,
    token_version      INTEGER NOT NULL DEFAULT 1,
    last_login_at      TIMESTAMPTZ,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE project_permissions (
    project_id  UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    permissions TEXT[] NOT NULL DEFAULT '{}'::TEXT[],
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, user_id)
);

CREATE INDEX idx_project_permissions_user ON project_permissions(user_id);

ALTER TABLE projects
    ADD COLUMN IF NOT EXISTS inherit_global_permissions BOOLEAN NOT NULL DEFAULT true;
