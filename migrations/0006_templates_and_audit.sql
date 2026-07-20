-- Pipeline 模板表
CREATE TABLE pipeline_templates (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name        TEXT NOT NULL UNIQUE,
    description TEXT DEFAULT '',
    definition  JSONB NOT NULL,
    category    TEXT DEFAULT 'general',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 审计日志表
CREATE TABLE audit_logs (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    action     TEXT NOT NULL,
    resource   TEXT NOT NULL,
    resource_id TEXT,
    username   TEXT DEFAULT 'system',
    detail     JSONB DEFAULT '{}',
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_audit_logs_created ON audit_logs(created_at DESC);
CREATE INDEX idx_audit_logs_action ON audit_logs(action);
