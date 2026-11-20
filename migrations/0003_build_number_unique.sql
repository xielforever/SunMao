-- 为构建编号添加唯一约束，防止并发竞态产生重复编号
-- 注意：如果已有重复数据，需先清理：
-- DELETE FROM builds a USING builds b
-- WHERE a.pipeline_id = b.pipeline_id AND a.number = b.number AND a.created_at < b.created_at;

ALTER TABLE builds ADD CONSTRAINT uq_builds_pipeline_number UNIQUE (pipeline_id, number);
