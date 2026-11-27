-- 执行环境：本地 Docker 或远程 Docker。流水线可点名，未点名时用默认环境。

CREATE TABLE execution_environments (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name         TEXT NOT NULL UNIQUE,
    kind         TEXT NOT NULL CHECK (kind IN ('local_docker', 'remote_docker')),
    docker_host  TEXT,
    is_default   BOOLEAN NOT NULL DEFAULT false,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT remote_docker_requires_host CHECK (
        kind <> 'remote_docker' OR (docker_host IS NOT NULL AND btrim(docker_host) <> '')
    )
);

CREATE UNIQUE INDEX execution_environments_one_default
    ON execution_environments (is_default)
    WHERE is_default;
