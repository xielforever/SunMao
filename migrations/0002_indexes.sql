-- 性能索引

CREATE INDEX idx_builds_pipeline ON builds(pipeline_id, created_at DESC);
CREATE INDEX idx_builds_status ON builds(status) WHERE status IN ('pending', 'running');
CREATE INDEX idx_build_steps_build ON build_steps(build_id, step_order);
