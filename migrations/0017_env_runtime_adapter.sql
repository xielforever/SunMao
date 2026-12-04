-- 0017_env_runtime_adapter.sql
-- 执行环境自适应传输适配器、已识别运行时摘要与最近结构化诊断明细

ALTER TABLE execution_environments
    ADD COLUMN IF NOT EXISTS runtime_adapter VARCHAR(32) NOT NULL DEFAULT 'auto',
    ADD COLUMN IF NOT EXISTS detected_runtime VARCHAR(64),
    ADD COLUMN IF NOT EXISTS last_test_details JSONB;
