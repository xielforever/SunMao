-- 审计日志补充客户端来源 IP 与操作人索引
ALTER TABLE audit_logs
    ADD COLUMN IF NOT EXISTS client_ip TEXT NOT NULL DEFAULT '';

CREATE INDEX IF NOT EXISTS idx_audit_logs_username
    ON audit_logs (username);
