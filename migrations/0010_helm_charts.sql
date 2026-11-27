-- SunMao 平台托管的 Helm Chart 模板表
-- 存储多文件 Chart（如 Chart.yaml、values.yaml、templates/*.yaml），供 Pipeline helm_deploy 直接引用

CREATE TABLE helm_charts (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name        TEXT NOT NULL UNIQUE,
    version     TEXT NOT NULL DEFAULT '0.1.0',
    description TEXT NOT NULL DEFAULT '',
    files       JSONB NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
