-- 添加外键约束：projects.credential_id -> credentials.id
-- 删除凭证时，关联项目的 credential_id 自动置空

ALTER TABLE projects
  ADD CONSTRAINT fk_projects_credential
  FOREIGN KEY (credential_id) REFERENCES credentials(id) ON DELETE SET NULL;
