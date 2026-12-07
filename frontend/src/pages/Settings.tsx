import React, { useState } from 'react';
import { Link, Navigate, useSearchParams } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Alert, Table, Button, Modal, Form, Input, Select, message, Popconfirm, Tag, Card, Space, Typography, Radio, Tooltip } from 'antd';
import { ApiOutlined, CloudServerOutlined, CopyOutlined, EditOutlined, KeyOutlined, PlusOutlined } from '@ant-design/icons';
import {
  createCredential,
  deleteCredential,
  generateSshKeyCredential,
  getCredentials,
  updateCredentialScope,
} from '../api/credentials';
import { getProjects } from '../api/projects';
import { testGiteeConnection } from '../api/gitee';
import { useAuth } from '../hooks/useAuth';
import type { Credential } from '../types';
import { palette, tintStyle, tokens, type ToneName } from '../theme';
import dayjs from 'dayjs';

function buildSshInstallCommand(publicKey: string): string {
  const normalized = publicKey.split(/\r?\n/)[0].trim();
  const escaped = normalized.replace(/'/g, "'\\''");
  return `mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && (grep -qxF '${escaped}' ~/.ssh/authorized_keys || echo '${escaped}' >> ~/.ssh/authorized_keys)`;
}

async function copyText(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text);
    message.success(`已复制${label}`);
  } catch {
    message.warning(`自动复制失败，请手动全选复制${label}`);
  }
}

const credTypeLabels: Record<string, string> = {
  github_token: 'GitHub Token',
  gitee_token: 'Gitee Token',
  swr_auth: 'SWR / Registry 认证',
  kubeconfig: 'Kubeconfig',
  ssh_key: 'SSH 密钥',
  docker_tls: 'Docker TLS 证书',
};

const credTypeTones: Record<string, ToneName> = {
  github_token: 'gray',
  gitee_token: 'orange',
  swr_auth: 'blue',
  kubeconfig: 'purple',
  ssh_key: 'teal',
  docker_tls: 'green',
};

const Settings: React.FC = () => {
  const [searchParams] = useSearchParams();
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManageGlobal = hasGlobalPerm('credential.manage');

  const [modalOpen, setModalOpen] = useState(false);
  const [scopeModalCred, setScopeModalCred] = useState<Credential | null>(null);
  const [credType, setCredType] = useState('ssh_key');
  const [sshKeyMode, setSshKeyMode] = useState<'generate' | 'manual'>('generate');
  const [sshGuide, setSshGuide] = useState<{
    name: string;
    publicKey: string;
    installCommand: string;
  } | null>(null);
  const [createScope, setCreateScope] = useState<'global' | 'project'>(canManageGlobal ? 'global' : 'project');
  const [scopeFilter, setScopeFilter] = useState<'global' | 'project' | undefined>();
  const [projectFilter, setProjectFilter] = useState<string | undefined>();
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [form] = Form.useForm();
  const [scopeForm] = Form.useForm();
  const [testingIds, setTestingIds] = useState<Record<string, boolean>>({});
  const [testingDraft, setTestingDraft] = useState(false);

  const { data: projectsData } = useQuery({
    queryKey: ['projects-options'],
    queryFn: () => getProjects(1, 100),
  });
  const projectOptions = (projectsData?.items ?? []).map((p) => ({ value: p.id, label: p.name }));
  const canCreateAny = canManageGlobal || projectOptions.length > 0;

  const { data, isLoading } = useQuery({
    queryKey: ['credentials', page, pageSize, scopeFilter, projectFilter],
    queryFn: () => getCredentials(page, pageSize, { scope: scopeFilter, project_id: projectFilter }),
  });

  const createMut = useMutation({
    mutationFn: createCredential,
    onSuccess: () => {
      message.success('凭证创建成功');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
      setModalOpen(false);
      form.resetFields();
      setCredType('ssh_key');
      setSshKeyMode('generate');
      setCreateScope(canManageGlobal ? 'global' : 'project');
    },
    onError: (e: Error) => message.error(e.message),
  });

  const generateSshMut = useMutation({
    mutationFn: generateSshKeyCredential,
    onSuccess: (res) => {
      message.success('SSH 密钥凭证已生成');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
      setModalOpen(false);
      form.resetFields();
      setCredType('ssh_key');
      setSshKeyMode('generate');
      setCreateScope(canManageGlobal ? 'global' : 'project');
      setSshGuide({
        name: res.credential.name,
        publicKey: res.public_key,
        installCommand: res.install_command,
      });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateScopeMut = useMutation({
    mutationFn: ({ id, scope, project_id }: { id: string; scope: 'global' | 'project'; project_id?: string | null }) =>
      updateCredentialScope(id, { scope, project_id }),
    onSuccess: () => {
      message.success('凭证作用域已更新');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
      setScopeModalCred(null);
      scopeForm.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteCredential,
    onSuccess: () => {
      message.success('凭证已删除');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  // 兼容旧链接 /settings?tab=tokens，统一跳转到个人中心 PAT 页签
  if (searchParams.get('tab') === 'tokens') {
    return <Navigate to="/account?tab=tokens" replace />;
  }

  const columns = [
    {
      title: '名称',
      dataIndex: 'name',
      key: 'name',
      width: 155,
      render: (v: string) => (
        <Typography.Text strong ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '作用域',
      dataIndex: 'scope',
      key: 'scope',
      width: 155,
      render: (scope: string | undefined, record: Credential) =>
        scope === 'project' ? (
          <Tag
            bordered={false}
            style={{ ...tintStyle('blue'), maxWidth: '100%', overflow: 'hidden', textOverflow: 'ellipsis' }}
          >
            项目: {record.project_name || record.project_id?.slice(0, 8)}
          </Tag>
        ) : (
          <Tag bordered={false} style={tintStyle('purple')}>
            全局 (Global)
          </Tag>
        ),
    },
    {
      title: '仓库 / 端点地址',
      dataIndex: 'account_url',
      key: 'account_url',
      render: (url: string | null) => {
        if (!url) {
          return <span style={{ color: palette.textTertiary }}>-</span>;
        }
        if (/^https?:\/\//i.test(url)) {
          return (
            <Tooltip title={url}>
              <Typography.Link
                href={url}
                target="_blank"
                rel="noopener noreferrer"
                ellipsis
                style={{ maxWidth: '100%', display: 'inline-block' }}
              >
                {url}
              </Typography.Link>
            </Tooltip>
          );
        }
        return (
          <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {url}
          </Typography.Text>
        );
      },
    },
    {
      title: '类型',
      dataIndex: 'cred_type',
      key: 'cred_type',
      width: 155,
      render: (t: string) => (
        <Tag bordered={false} style={tintStyle(credTypeTones[t] || 'gray')}>
          {credTypeLabels[t] || t}
        </Tag>
      ),
    },
    {
      title: '创建时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 145,
      render: (v: string) => <span style={{ whiteSpace: 'nowrap' }}>{dayjs(v).format('YYYY-MM-DD HH:mm')}</span>,
    },
    {
      title: '操作',
      key: 'actions',
      width: 255,
      render: (_: unknown, record: Credential) => {
        const canModifyThis = canManageGlobal || record.scope === 'project';
        return (
          <Space size={4}>
            {(record.cred_type === 'gitee_token' || record.cred_type === 'github_token') && (
              <Button
                size="small"
                icon={<ApiOutlined />}
                loading={Boolean(testingIds[record.id])}
                onClick={async () => {
                  setTestingIds((prev) => ({ ...prev, [record.id]: true }));
                  try {
                    const result = await testGiteeConnection({ credential_id: record.id });
                    if (result.ok) {
                      message.success(result.message);
                      queryClient.invalidateQueries({ queryKey: ['credentials'] });
                    } else message.error(result.message);
                  } catch (e: unknown) {
                    message.error(e instanceof Error ? e.message : '连接测试失败');
                  } finally {
                    setTestingIds((prev) => {
                      const next = { ...prev };
                      delete next[record.id];
                      return next;
                    });
                  }
                }}
              >
                测试连接
              </Button>
            )}
            {record.cred_type === 'ssh_key' && record.public_key && (
              <Button
                size="small"
                icon={<KeyOutlined />}
                onClick={() =>
                  setSshGuide({
                    name: record.name,
                    publicKey: record.public_key as string,
                    installCommand: buildSshInstallCommand(record.public_key as string),
                  })
                }
              >
                公钥
              </Button>
            )}
            {canManageGlobal && (
              <Button
                size="small"
                icon={<EditOutlined />}
                onClick={() => {
                  setScopeModalCred(record);
                  scopeForm.setFieldsValue({
                    scope: record.scope || 'global',
                    project_id: record.project_id || undefined,
                  });
                }}
              >
                作用域
              </Button>
            )}
            {canModifyThis && (
              <Popconfirm title="确认删除该凭证？" onConfirm={() => deleteMut.mutate(record.id)}>
                <Button size="small" danger>
                  删除
                </Button>
              </Popconfirm>
            )}
          </Space>
        );
      },
    },
  ];

  const handleFinish = (values: Record<string, unknown>) => {
    const { name, cred_type, scope, project_id, comment, ...rest } = values;
    const targetScope = (scope as 'global' | 'project') || createScope;
    const resolvedType = String(cred_type);
    if (resolvedType === 'ssh_key' && sshKeyMode === 'generate') {
      generateSshMut.mutate({
        name: String(name),
        scope: targetScope,
        project_id: targetScope === 'project' ? (project_id as string) : undefined,
        comment: typeof comment === 'string' && comment.trim() ? comment.trim() : undefined,
      });
      return;
    }
    createMut.mutate({
      name: String(name),
      cred_type: resolvedType,
      scope: targetScope,
      project_id: targetScope === 'project' ? (project_id as string) : undefined,
      data: rest,
    });
  };

  return (
    <div>
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          alignItems: 'flex-start',
          gap: tokens.space.sm,
          marginBottom: tokens.space.md,
          flexWrap: 'wrap',
        }}
      >
        <div>
          <h2 className="sm-page-title" style={{ margin: 0 }}>
            凭据管理
          </h2>
          <Typography.Text type="secondary" style={{ fontSize: 13 }}>
            管理 SSH 密钥、Git Token、Kubeconfig 与 Docker TLS 证书；容器镜像仓库认证可在{' '}
            <Link to="/registries">
              <CloudServerOutlined style={{ marginRight: 4 }} />
              镜像仓库
            </Link>{' '}
            专页集中查看
          </Typography.Text>
        </div>
        {canCreateAny && (
          <Space>
            <Button
              icon={<KeyOutlined />}
              onClick={() => {
                const defaultScope = canManageGlobal ? 'global' : 'project';
                setCreateScope(defaultScope);
                setCredType('ssh_key');
                setSshKeyMode('generate');
                form.resetFields();
                form.setFieldsValue({ scope: defaultScope, cred_type: 'ssh_key' });
                setModalOpen(true);
              }}
            >
              一键生成 SSH 密钥
            </Button>
            <Button
              type="primary"
              icon={<PlusOutlined />}
              onClick={() => {
                const defaultScope = canManageGlobal ? 'global' : 'project';
                setCreateScope(defaultScope);
                setCredType('github_token');
                setSshKeyMode('generate');
                form.resetFields();
                form.setFieldsValue({ scope: defaultScope, cred_type: 'github_token' });
                setModalOpen(true);
              }}
            >
              新建凭证
            </Button>
          </Space>
        )}
      </div>

      <Space style={{ marginBottom: tokens.space.md }} wrap>
        <Select
          placeholder="按作用域筛选"
          allowClear
          style={{ width: 160 }}
          value={scopeFilter}
          onChange={(v) => {
            setScopeFilter(v);
            if (v === 'global') setProjectFilter(undefined);
            setPage(1);
          }}
          options={[
            { value: 'global', label: '全局 (Global)' },
            { value: 'project', label: '项目私有 (Project)' },
          ]}
        />
        <Select
          placeholder="按归属项目筛选"
          allowClear
          showSearch
          optionFilterProp="label"
          style={{ width: 220 }}
          value={projectFilter}
          onChange={(v) => {
            setProjectFilter(v);
            if (v) setScopeFilter('project');
            setPage(1);
          }}
          options={projectOptions}
        />
      </Space>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          scroll={{ x: 960 }}
          columns={columns}
          dataSource={data?.items}
          loading={isLoading}
          pagination={{
            current: page,
            pageSize,
            total: data?.total ?? 0,
            showSizeChanger: true,
            hideOnSinglePage: true,
            onChange: (p, ps) => {
              setPage(ps !== pageSize ? 1 : p);
              setPageSize(ps);
            },
            showTotal: (t) => `共 ${t} 条`,
          }}
        />
      </Card>

      <Modal
        title="新建凭证"
        open={modalOpen}
        width={620}
        onCancel={() => {
          setModalOpen(false);
          form.resetFields();
          setCredType('ssh_key');
          setSshKeyMode('generate');
        }}
        onOk={() => form.submit()}
        okText={credType === 'ssh_key' && sshKeyMode === 'generate' ? '生成密钥并保存' : '确定'}
        confirmLoading={createMut.isPending || generateSshMut.isPending}
      >
        <Form form={form} layout="vertical" onFinish={handleFinish}>
          <Form.Item name="name" label="凭证名称" rules={[{ required: true }]}>
            <Input
              placeholder={
                credType === 'github_token'
                  ? 'github-token'
                  : credType === 'gitee_token'
                    ? 'gitee-token'
                    : credType === 'docker_tls'
                      ? 'edge-docker-tls'
                      : credType === 'ssh_key'
                        ? 'edge-docker-ssh'
                        : 'registry-auth'
              }
            />
          </Form.Item>
          <Form.Item name="scope" label="凭证作用域" initialValue={createScope} rules={[{ required: true }]}>
            <Radio.Group
              onChange={(e) => {
                setCreateScope(e.target.value);
                if (e.target.value === 'global') {
                  form.setFieldValue('project_id', undefined);
                }
              }}
            >
              <Radio value="global" disabled={!canManageGlobal}>
                全局共享（仅全局凭证管理员）
              </Radio>
              <Radio value="project">项目私有（仅该项目流水线可用）</Radio>
            </Radio.Group>
          </Form.Item>
          {createScope === 'project' && (
            <Form.Item name="project_id" label="归属项目" rules={[{ required: true, message: '请选择归属项目' }]}>
              <Select
                showSearch
                optionFilterProp="label"
                placeholder="选择绑定项目"
                options={projectOptions}
              />
            </Form.Item>
          )}
          <Form.Item name="cred_type" label="类型" initialValue="ssh_key" rules={[{ required: true }]}>
            <Select
              onChange={(v) => setCredType(v)}
              options={Object.entries(credTypeLabels).map(([k, v]) => ({ value: k, label: v }))}
            />
          </Form.Item>

          {credType === 'swr_auth' && (
            <>
              <Form.Item name="registry" label="Registry" rules={[{ required: true }]}>
                <Input placeholder="ghcr.io / registry.example.com" />
              </Form.Item>
              <Form.Item name="username" label="用户名 (AK)" rules={[{ required: true }]}>
                <Input />
              </Form.Item>
              <Form.Item name="password" label="密码 (SK)" rules={[{ required: true }]}>
                <Input.Password />
              </Form.Item>
            </>
          )}

          {(credType === 'gitee_token' || credType === 'github_token') && (
            <>
              <Form.Item name="token" label="Access Token" rules={[{ required: true }]}>
                <Input.Password
                  placeholder={credType === 'github_token' ? 'ghp_... 或 github_pat_...' : '请输入 Gitee 私人令牌'}
                />
              </Form.Item>
              <Button
                icon={<ApiOutlined />}
                loading={testingDraft}
                onClick={async () => {
                  const token = form.getFieldValue('token');
                  const currentCredType = form.getFieldValue('cred_type') || credType;
                  if (!token) {
                    message.error('请先填写 Access Token');
                    return;
                  }
                  setTestingDraft(true);
                  try {
                    const result = await testGiteeConnection({
                      cred_type: currentCredType,
                      token,
                    });
                    if (result.ok) message.success(result.message);
                    else message.error(result.message);
                  } catch (e: unknown) {
                    message.error(e instanceof Error ? e.message : '连接测试失败');
                  } finally {
                    setTestingDraft(false);
                  }
                }}
              >
                测试连接
              </Button>
            </>
          )}

          {credType === 'kubeconfig' && (
            <Form.Item name="content" label="Kubeconfig 内容" rules={[{ required: true }]}>
              <Input.TextArea rows={6} className="sm-mono" />
            </Form.Item>
          )}

          {credType === 'ssh_key' && (
            <>
              <Form.Item label="密钥来源" style={{ marginBottom: 12 }}>
                <Radio.Group
                  value={sshKeyMode}
                  onChange={(e) => setSshKeyMode(e.target.value)}
                >
                  <Radio value="generate">一键生成 Ed25519 密钥对（推荐）</Radio>
                  <Radio value="manual">手动粘贴已有私钥</Radio>
                </Radio.Group>
              </Form.Item>
              {sshKeyMode === 'generate' ? (
                <>
                  <Alert
                    type="info"
                    showIcon
                    style={{ marginBottom: 12 }}
                    message="服务端将自动生成 Ed25519 密钥对，私钥加密存库，创建后立即给出写入目标主机的单行公钥命令。"
                  />
                  <Form.Item name="comment" label="公钥备注（可选）">
                    <Input placeholder="默认 sunmao-<凭证名称>" />
                  </Form.Item>
                </>
              ) : (
                <>
                  <Form.Item name="private_key" label="SSH 私钥" rules={[{ required: true }]}>
                    <Input.TextArea rows={6} className="sm-mono" placeholder="-----BEGIN OPENSSH PRIVATE KEY-----" />
                  </Form.Item>
                  <Form.Item name="passphrase" label="私钥口令（可选）">
                    <Input.Password />
                  </Form.Item>
                </>
              )}
            </>
          )}

          {credType === 'docker_tls' && (
            <>
              <Form.Item name="ca_cert" label="CA 证书 (ca.pem)" rules={[{ required: true }]}>
                <Input.TextArea rows={4} className="sm-mono" placeholder="-----BEGIN CERTIFICATE-----" />
              </Form.Item>
              <Form.Item name="client_cert" label="客户端证书 (cert.pem)" rules={[{ required: true }]}>
                <Input.TextArea rows={4} className="sm-mono" placeholder="-----BEGIN CERTIFICATE-----" />
              </Form.Item>
              <Form.Item name="client_key" label="客户端私钥 (key.pem)" rules={[{ required: true }]}>
                <Input.TextArea rows={4} className="sm-mono" placeholder="-----BEGIN RSA PRIVATE KEY-----" />
              </Form.Item>
            </>
          )}
        </Form>
      </Modal>

      <Modal
        title={`调整凭证作用域：${scopeModalCred?.name ?? ''}`}
        open={Boolean(scopeModalCred)}
        onCancel={() => {
          setScopeModalCred(null);
          scopeForm.resetFields();
        }}
        onOk={() => scopeForm.submit()}
        confirmLoading={updateScopeMut.isPending}
      >
        <Form
          form={scopeForm}
          layout="vertical"
          onFinish={(vals: { scope: 'global' | 'project'; project_id?: string }) => {
            if (!scopeModalCred) return;
            updateScopeMut.mutate({
              id: scopeModalCred.id,
              scope: vals.scope,
              project_id: vals.scope === 'project' ? vals.project_id ?? null : null,
            });
          }}
        >
          <Form.Item name="scope" label="作用域" rules={[{ required: true }]}>
            <Radio.Group
              onChange={(e) => {
                if (e.target.value === 'global') {
                  scopeForm.setFieldValue('project_id', undefined);
                }
              }}
            >
              <Radio value="global">全局共享 (Global)</Radio>
              <Radio value="project">项目私有 (Project)</Radio>
            </Radio.Group>
          </Form.Item>
          <Form.Item noStyle shouldUpdate={(prev, cur) => prev.scope !== cur.scope}>
            {({ getFieldValue }) =>
              getFieldValue('scope') === 'project' ? (
                <Form.Item name="project_id" label="归属项目" rules={[{ required: true, message: '请选择项目' }]}>
                  <Select showSearch optionFilterProp="label" options={projectOptions} />
                </Form.Item>
              ) : null
            }
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={`SSH 公钥配置指引：${sshGuide?.name ?? ''}`}
        open={Boolean(sshGuide)}
        width={680}
        onCancel={() => setSshGuide(null)}
        footer={[
          <Button key="close" type="primary" onClick={() => setSshGuide(null)}>
            完成
          </Button>,
        ]}
      >
        {sshGuide && (
          <Space direction="vertical" size="middle" style={{ width: '100%' }}>
            <Alert
              type="info"
              showIcon
              message="私钥已使用 AES-256-GCM 加密保存在 SunMao 服务端，不会再次明文展示。"
              description="请在目标 Docker 主机以对应登录用户执行下方一行命令；若非 root 用户，请同时执行 sudo usermod -aG docker $USER。"
            />
            <div>
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 6 }}>
                <Typography.Text strong>一行写入目标主机命令（可重复执行，不会重复追加）</Typography.Text>
                <Button
                  type="primary"
                  size="small"
                  icon={<CopyOutlined />}
                  onClick={() => copyText(sshGuide.installCommand, '一行写入命令')}
                >
                  复制一行命令
                </Button>
              </div>
              <Input.TextArea
                readOnly
                autoSize={{ minRows: 2, maxRows: 4 }}
                className="sm-mono"
                value={sshGuide.installCommand}
              />
            </div>
            <div>
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 6 }}>
                <Typography.Text strong>SSH 公钥（id_ed25519.pub）</Typography.Text>
                <Button
                  size="small"
                  icon={<CopyOutlined />}
                  onClick={() => copyText(sshGuide.publicKey, '公钥')}
                >
                  复制公钥
                </Button>
              </div>
              <Input.TextArea
                readOnly
                autoSize={{ minRows: 2, maxRows: 4 }}
                className="sm-mono"
                value={sshGuide.publicKey}
              />
            </div>
            <Typography.Text type="secondary" style={{ fontSize: 12 }}>
              写入后请前往「执行环境」→ 登记「远程 Docker」→ 选择「SSH 隧道（ssh:// + ssh_key 凭证）」并关联此凭证，点击「测试连接」验证。
            </Typography.Text>
          </Space>
        )}
      </Modal>
    </div>
  );
};

export default Settings;
