-- 交互式审批：挂起恢复检查点（suspend-to-DB）
-- resume_state: 暂停时的 env 快照；paused_step_order: 恢复起点（步骤索引）
ALTER TABLE builds ADD COLUMN IF NOT EXISTS resume_state JSONB;
ALTER TABLE builds ADD COLUMN IF NOT EXISTS paused_step_order SMALLINT;
