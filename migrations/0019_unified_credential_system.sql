-- 统一可扩展凭证架构（破坏性重构：元模型 Schema + 能力标签 + 显式 secret_keys）

CREATE TABLE IF NOT EXISTS credential_types (
    type_key           TEXT PRIMARY KEY,
    label              TEXT NOT NULL,
    category           TEXT NOT NULL CHECK (category IN ('git', 'registry', 'infra', 'generic', 'custom')),
    tone               TEXT NOT NULL DEFAULT 'slate' CHECK (tone IN ('indigo', 'teal', 'sky', 'amber', 'emerald', 'slate', 'rose', 'violet')),
    description        TEXT NOT NULL DEFAULT '',
    capabilities       TEXT[] NOT NULL DEFAULT '{}',
    schema_version     SMALLINT NOT NULL DEFAULT 1,
    fields             JSONB NOT NULL,
    injection_defaults JSONB NOT NULL DEFAULT '{}',
    test_driver        TEXT CHECK (test_driver IS NULL OR test_driver IN ('git_host', 'registry')),
    is_builtin         BOOLEAN NOT NULL DEFAULT false,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- 8 个正交内置凭证类型（与自定义类型同构存储于同一张表）
INSERT INTO credential_types (type_key, label, category, tone, description, capabilities, schema_version, fields, test_driver, is_builtin)
VALUES
(
    'git_token',
    'Git 访问令牌',
    'git',
    'indigo',
    '统一 Git HTTPS 访问令牌（支持 GitHub / Gitee / GitLab / 通用自托管 Git）',
    ARRAY['git_clone', 'git_api', 'pipeline_env', 'testable'],
    1,
    '[
        {
            "key": "provider",
            "label": "代码托管平台",
            "input_type": "select",
            "required": true,
            "secret": false,
            "default": "gitlab",
            "options": [
                {"value": "github", "label": "GitHub"},
                {"value": "gitee", "label": "Gitee"},
                {"value": "gitlab", "label": "GitLab (含私有部署)"},
                {"value": "generic", "label": "通用 Git 仓库"}
            ],
            "help": "根据平台选择克隆用户名默认规则与 API 连通性探测驱动"
        },
        {
            "key": "base_url",
            "label": "实例地址 (Base URL)",
            "input_type": "text",
            "required": false,
            "secret": false,
            "placeholder": "https://gitlab.example.com",
            "help": "私有部署 GitLab 或通用 Git 实例地址，留空默认使用官方地址",
            "visible_when": {"field": "provider", "values": ["gitlab", "generic"]}
        },
        {
            "key": "username",
            "label": "用户名",
            "input_type": "text",
            "required": false,
            "secret": false,
            "placeholder": "留空自动使用平台默认克隆用户名"
        },
        {
            "key": "token",
            "label": "访问令牌 (PAT)",
            "input_type": "password",
            "required": true,
            "secret": true,
            "placeholder": "输入 Personal Access Token / 私人令牌"
        }
    ]'::jsonb,
    'git_host',
    true
),
(
    'registry',
    '容器镜像仓库',
    'registry',
    'sky',
    'Docker Registry v2 / Harbor / SWR / ACR 等镜像仓库认证凭证',
    ARRAY['registry_auth', 'pipeline_env', 'testable'],
    1,
    '[
        {
            "key": "registry",
            "label": "仓库地址",
            "input_type": "text",
            "required": true,
            "secret": false,
            "placeholder": "harbor.example.com 或 swr.cn-north-4.myhuaweicloud.com"
        },
        {
            "key": "auth_mode",
            "label": "认证方式",
            "input_type": "select",
            "required": true,
            "secret": false,
            "default": "basic",
            "options": [
                {"value": "basic", "label": "账号密码 / Token"},
                {"value": "anonymous", "label": "匿名访问 (Anonymous)"}
            ]
        },
        {
            "key": "username",
            "label": "用户名",
            "input_type": "text",
            "required": false,
            "secret": false,
            "placeholder": "输入镜像仓库用户名",
            "visible_when": {"field": "auth_mode", "values": ["basic"]}
        },
        {
            "key": "password",
            "label": "密码 / 访问令牌",
            "input_type": "password",
            "required": false,
            "secret": true,
            "placeholder": "输入镜像仓库密码或 CLI 密钥",
            "visible_when": {"field": "auth_mode", "values": ["basic"]}
        },
        {
            "key": "tls_verify",
            "label": "校验证书 (HTTPS TLS)",
            "input_type": "boolean",
            "required": false,
            "secret": false,
            "default": true,
            "help": "自签证书或 HTTP 内网 Harbor 可关闭校验"
        }
    ]'::jsonb,
    'registry',
    true
),
(
    'ssh_key',
    'SSH 私钥',
    'infra',
    'teal',
    '用于 Git SSH 克隆、远程服务器 SSH 滚动部署或远程 Docker 宿主连接',
    ARRAY['git_clone', 'ssh', 'pipeline_file'],
    1,
    '[
        {
            "key": "private_key",
            "label": "私钥内容 (PEM / OpenSSH)",
            "input_type": "file",
            "required": true,
            "secret": true,
            "placeholder": "-----BEGIN OPENSSH PRIVATE KEY-----"
        },
        {
            "key": "passphrase",
            "label": "私钥口令 (Passphrase)",
            "input_type": "password",
            "required": false,
            "secret": true,
            "placeholder": "若私钥无口令可留空"
        },
        {
            "key": "public_key",
            "label": "公钥内容（可选）",
            "input_type": "textarea",
            "required": false,
            "secret": false,
            "placeholder": "ssh-ed25519 AAAA..."
        }
    ]'::jsonb,
    NULL,
    true
),
(
    'kubeconfig',
    'Kubernetes Kubeconfig',
    'infra',
    'amber',
    '用于外部 Kubernetes 执行环境、跨集群部署或 Shell 步骤安全挂载 KUBECONFIG',
    ARRAY['kubeconfig', 'pipeline_file'],
    1,
    '[
        {
            "key": "content",
            "label": "Kubeconfig YAML 内容",
            "input_type": "file",
            "required": true,
            "secret": true,
            "placeholder": "apiVersion: v1\nkind: Config\nclusters: ..."
        }
    ]'::jsonb,
    NULL,
    true
),
(
    'docker_tls',
    'Docker mTLS 证书',
    'infra',
    'emerald',
    '用于远程 Docker Daemon (tcp://...:2376) 的双向 TLS 客户端认证证书',
    ARRAY['docker_tls', 'pipeline_file'],
    1,
    '[
        {
            "key": "ca_cert",
            "label": "CA 根证书 (ca.pem)",
            "input_type": "file",
            "required": true,
            "secret": false,
            "placeholder": "-----BEGIN CERTIFICATE-----"
        },
        {
            "key": "client_cert",
            "label": "客户端证书 (cert.pem)",
            "input_type": "file",
            "required": true,
            "secret": false,
            "placeholder": "-----BEGIN CERTIFICATE-----"
        },
        {
            "key": "client_key",
            "label": "客户端私钥 (key.pem)",
            "input_type": "file",
            "required": true,
            "secret": true,
            "placeholder": "-----BEGIN PRIVATE KEY-----"
        }
    ]'::jsonb,
    NULL,
    true
),
(
    'secret_kv',
    '键值密钥组 (.env / KV)',
    'generic',
    'violet',
    '通用多字段键值对，支持每个键独立标记是否敏感、从 .env 粘贴导入并在 Pipeline 按环境变量或 cred: 消费',
    ARRAY['pipeline_env'],
    1,
    '[
        {
            "key": "*",
            "label": "环境变量键值对",
            "input_type": "kv",
            "required": true,
            "secret": true,
            "help": "支持动态增删键或从 .env 粘贴导入；未勾选敏感的键允许回显"
        }
    ]'::jsonb,
    NULL,
    true
),
(
    'secret_text',
    '单值秘密文本',
    'generic',
    'slate',
    '单一 API Token、Webhook Secret、License Key 或连接字符串',
    ARRAY['pipeline_env'],
    1,
    '[
        {
            "key": "value",
            "label": "密钥值",
            "input_type": "password",
            "required": true,
            "secret": true,
            "placeholder": "输入密钥文本"
        }
    ]'::jsonb,
    NULL,
    true
),
(
    'secret_file',
    '秘密文件 / 证书',
    'generic',
    'rose',
    '签名证书、服务账号 JSON、许可证文件或配置文件，运行时按 0400 只读挂载进构建容器',
    ARRAY['pipeline_file', 'pipeline_env'],
    1,
    '[
        {
            "key": "filename",
            "label": "默认文件名",
            "input_type": "text",
            "required": true,
            "secret": false,
            "default": "secret.txt",
            "placeholder": "例如 service-account.json 或 apiclient_cert.pem"
        },
        {
            "key": "content",
            "label": "文件内容",
            "input_type": "file",
            "required": true,
            "secret": true,
            "filename_field": "filename",
            "placeholder": "上传文件或直接粘贴文件文本内容"
        }
    ]'::jsonb,
    NULL,
    true
)
ON CONFLICT (type_key) DO NOTHING;

-- 升级 credentials 表字段（显式敏感键清单、描述、扩展元数据、过期时间、最近使用时间、更新时间）
ALTER TABLE credentials
    ADD COLUMN IF NOT EXISTS description  TEXT NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS secret_keys  TEXT[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS metadata     JSONB NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS expires_at   TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS last_used_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS updated_at   TIMESTAMPTZ NOT NULL DEFAULT now();

-- 迁移存量旧类型凭证记录（确保无损升级并满足外键约束）
UPDATE credentials
SET cred_type = 'git_token',
    data = jsonb_set(data, '{provider}', '"github"'::jsonb, true),
    secret_keys = ARRAY['token'],
    updated_at = now()
WHERE cred_type = 'github_token';

UPDATE credentials
SET cred_type = 'git_token',
    data = jsonb_set(data, '{provider}', '"gitee"'::jsonb, true),
    secret_keys = ARRAY['token'],
    updated_at = now()
WHERE cred_type = 'gitee_token';

UPDATE credentials
SET cred_type = 'git_token',
    data = jsonb_set(data, '{provider}', '"gitlab"'::jsonb, true),
    secret_keys = ARRAY['token'],
    updated_at = now()
WHERE cred_type = 'gitlab_token';

UPDATE credentials
SET cred_type = 'registry',
    data = jsonb_set(
        CASE
            WHEN (data ? 'password') THEN data
            WHEN (data ? 'token') THEN (data - 'token') || jsonb_build_object('password', data->'token')
            ELSE data
        END,
        '{auth_mode}',
        CASE
            WHEN COALESCE(data->>'auth_mode', '') = 'anonymous'
              OR (COALESCE(data->>'username', '') = '' AND COALESCE(data->>'password', '') = '' AND COALESCE(data->>'token', '') = '')
            THEN '"anonymous"'::jsonb
            ELSE '"basic"'::jsonb
        END,
        true
    ),
    secret_keys = ARRAY['password'],
    updated_at = now()
WHERE cred_type IN ('swr_auth', 'docker_registry');

UPDATE credentials
SET secret_keys = ARRAY['private_key', 'passphrase']
WHERE cred_type = 'ssh_key' AND (secret_keys IS NULL OR cardinality(secret_keys) = 0);

UPDATE credentials
SET data = CASE
        WHEN (data ? 'content') THEN data
        WHEN (data ? 'kubeconfig') THEN (data - 'kubeconfig') || jsonb_build_object('content', data->'kubeconfig')
        ELSE data
    END,
    secret_keys = ARRAY['content']
WHERE cred_type = 'kubeconfig';

UPDATE credentials
SET data = CASE
        WHEN (data ? 'client_key') THEN data
        WHEN (data ? 'client_private_key') THEN (data - 'client_private_key') || jsonb_build_object('client_key', data->'client_private_key')
        ELSE data
    END,
    secret_keys = ARRAY['client_key']
WHERE cred_type = 'docker_tls';

-- 兜底：若历史存在未知 cred_type，全部按默认安全关闭迁移为 secret_kv
UPDATE credentials c
SET cred_type = 'secret_kv',
    secret_keys = COALESCE(
        (SELECT array_agg(k ORDER BY k) FROM jsonb_object_keys(COALESCE(c.data, '{}'::jsonb)) AS k),
        '{}'::text[]
    ),
    updated_at = now()
WHERE NOT EXISTS (
    SELECT 1 FROM credential_types ct WHERE ct.type_key = c.cred_type
);

-- 增加外键约束（强制所有凭证实例引用已注册凭证类型）
ALTER TABLE credentials
    DROP CONSTRAINT IF EXISTS fk_credentials_cred_type;

ALTER TABLE credentials
    ADD CONSTRAINT fk_credentials_cred_type
    FOREIGN KEY (cred_type) REFERENCES credential_types(type_key) ON DELETE RESTRICT;

CREATE INDEX IF NOT EXISTS idx_credentials_cred_type ON credentials (cred_type);
CREATE INDEX IF NOT EXISTS idx_credentials_expires_at ON credentials (expires_at) WHERE expires_at IS NOT NULL;
