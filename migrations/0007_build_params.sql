-- 构建参数：触发时传入的参数快照（加法列，带默认，零破坏）
ALTER TABLE builds ADD COLUMN IF NOT EXISTS params JSONB NOT NULL DEFAULT '{}';
