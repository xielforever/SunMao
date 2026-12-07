-- Phase 1 (#66): Execution environment registry bindings & image_profile
ALTER TABLE execution_environments
    ADD COLUMN IF NOT EXISTS default_registry_credential_id UUID
        REFERENCES credentials(id) ON DELETE RESTRICT;

ALTER TABLE execution_environments
    ADD COLUMN IF NOT EXISTS image_profile JSONB NOT NULL DEFAULT '{}'::jsonb;

CREATE TABLE IF NOT EXISTS execution_environment_registries (
    environment_id UUID NOT NULL REFERENCES execution_environments(id) ON DELETE CASCADE,
    credential_id UUID NOT NULL REFERENCES credentials(id) ON DELETE RESTRICT,
    repo_prefix TEXT NOT NULL DEFAULT '',
    priority INT NOT NULL DEFAULT 100,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (environment_id, credential_id, repo_prefix)
);

CREATE INDEX IF NOT EXISTS idx_env_registries_credential_id
    ON execution_environment_registries(credential_id);
