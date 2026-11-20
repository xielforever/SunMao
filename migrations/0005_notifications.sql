-- 为 pipelines 添加通知 URL 字段
ALTER TABLE pipelines ADD COLUMN notification_url TEXT DEFAULT '';
