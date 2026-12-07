import React, { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Alert,
  App,
  Button,
  Card,
  Form,
  Input,
  Modal,
  Popconfirm,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from 'antd';
import {
  ApiOutlined,
  CheckCircleOutlined,
  CloseCircleOutlined,
  ClusterOutlined,
  CopyOutlined,
  EditOutlined,
  InfoCircleOutlined,
  PlusOutlined,
  StarOutlined,
} from '@ant-design/icons';
import dayjs from 'dayjs';
import { getCredentials } from '../api/credentials';
import {
  createExecutionEnvironment,
  deleteExecutionEnvironment,
  getExecutionCapabilities,
  getExecutionEnvironments,
  testDraftExecutionEnvironment,
  testExecutionEnvironment,
  updateExecutionEnvironment,
} from '../api/environments';
import { useAuth } from '../hooks/useAuth';
import { tintStyle, tokens, type ToneName } from '../theme';
import type {
  EnvDiagnostics,
  ExecutionEnvAuthMode,
  ExecutionEnvKind,
  ExecutionEnvironment,
  RuntimeAdapter,
  TestExecutionEnvResult,
} from '../types';

const kindLabel: Record<ExecutionEnvKind, { label: string; tone: ToneName }> = {
  local_docker: { label: '本地 Docker', tone: 'blue' },
  remote_docker: { label: '远程 Docker', tone: 'teal' },
  kubernetes: { label: 'Kubernetes', tone: 'purple' },
};

const authModeLabel: Record<ExecutionEnvAuthMode, string> = {
  none: '无认证',
  tls: 'mTLS 证书',
  ssh: 'SSH 密钥',
  kubeconfig: 'Kubeconfig',
};

const runtimeAdapterMeta: Record<RuntimeAdapter, { label: string; short: string; tone: ToneName }> = {
  auto: { label: '自动适配（推荐）', short: 'auto', tone: 'blue' },
  docker_socket: { label: 'Docker Socket（支持 image_build）', short: 'docker_socket', tone: 'green' },
  ssh_cli_docker: { label: 'SSH CLI · Docker（无 dial-stdio）', short: 'ssh_cli_docker', tone: 'teal' },
  ssh_cli_podman: { label: 'SSH CLI · Podman（兼容 3.x/4.x/5.x）', short: 'ssh_cli_podman', tone: 'purple' },
  ssh_cli_sudo_docker: { label: 'SSH CLI · sudo -n docker', short: 'ssh_cli_sudo_docker', tone: 'orange' },
  ssh_cli_sudo_podman: { label: 'SSH CLI · sudo -n podman', short: 'ssh_cli_sudo_podman', tone: 'orange' },
};

const checkStatusTone: Record<string, { label: string; tone: ToneName }> = {
  ok: { label: '通过', tone: 'green' },
  warn: { label: '告警', tone: 'orange' },
  fail: { label: '失败', tone: 'red' },
  skip: { label: '跳过', tone: 'gray' },
};

async function copyCmdText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    message.success('修复命令已复制');
  } catch {
    message.warning('自动复制失败，请手动选中复制');
  }
}

function renderDiagnosticsCard(diag: EnvDiagnostics) {
  const effectiveMeta = diag.effective_adapter
    ? runtimeAdapterMeta[diag.effective_adapter as RuntimeAdapter]
    : undefined;
  const recommendedMeta = diag.recommended_adapter
    ? runtimeAdapterMeta[diag.recommended_adapter as RuntimeAdapter]
    : undefined;

  return (
    <Card size="small" style={{ marginTop: 8, background: 'rgba(0, 0, 0, 0.02)' }}>
      <Space direction="vertical" size="small" style={{ width: '100%' }}>
        <Space wrap size={[6, 6]}>
          {diag.detected_runtime && (
            <Tag bordered={false} style={tintStyle('blue')}>
              运行时：{diag.detected_runtime}
            </Tag>
          )}
          {diag.remote_user && (
            <Tag bordered={false} style={tintStyle('teal')}>
              远端用户：{diag.remote_user}
            </Tag>
          )}
          {recommendedMeta && (
            <Tag bordered={false} style={tintStyle(recommendedMeta.tone)}>
              推荐通道：{recommendedMeta.short}
            </Tag>
          )}
          {effectiveMeta && (
            <Tag bordered={false} style={tintStyle('green')}>
              生效通道：{effectiveMeta.short}
            </Tag>
          )}
        </Space>

        {diag.checks && diag.checks.length > 0 && (
          <Space direction="vertical" size={6} style={{ width: '100%' }}>
            {diag.checks.map((chk) => {
              const st = checkStatusTone[chk.status] || { label: chk.status, tone: 'gray' as ToneName };
              return (
                <div
                  key={`${chk.key}-${chk.label}`}
                  style={{ display: 'flex', alignItems: 'flex-start', gap: 8, fontSize: 13 }}
                >
                  <Tag bordered={false} style={{ ...tintStyle(st.tone), flexShrink: 0 }}>
                    {st.label}
                  </Tag>
                  <div>
                    <Typography.Text strong style={{ marginRight: 6 }}>
                      {chk.label}：
                    </Typography.Text>
                    <Typography.Text type="secondary">{chk.detail}</Typography.Text>
                  </div>
                </div>
              );
            })}
          </Space>
        )}

        {diag.fix_commands && diag.fix_commands.length > 0 && (
          <div style={{ marginTop: 4 }}>
            <Typography.Text strong style={{ fontSize: 13, display: 'block', marginBottom: 6 }}>
              排查与一键修复建议
            </Typography.Text>
            <Space direction="vertical" size="small" style={{ width: '100%' }}>
              {diag.fix_commands.map((fx) => (
                <div key={fx.title}>
                  <div
                    style={{
                      display: 'flex',
                      justifyContent: 'space-between',
                      alignItems: 'center',
                      marginBottom: 4,
                    }}
                  >
                    <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                      {fx.title}
                    </Typography.Text>
                    <Button
                      size="small"
                      icon={<CopyOutlined />}
                      onClick={() => copyCmdText(fx.command)}
                    >
                      复制命令
                    </Button>
                  </div>
                  <Input.TextArea
                    readOnly
                    autoSize={{ minRows: 1, maxRows: 3 }}
                    className="sm-mono"
                    value={fx.command}
                  />
                </div>
              ))}
            </Space>
          </div>
        )}
      </Space>
    </Card>
  );
}

const Environments: React.FC = () => {
  const queryClient = useQueryClient();
  const { modal } = App.useApp();
  const { hasGlobalPerm } = useAuth();
  const canManage = hasGlobalPerm('environment.manage');

  const [modalOpen, setModalOpen] = useState(false);
  const [editTarget, setEditTarget] = useState<ExecutionEnvironment | null>(null);
  const [detailEnv, setDetailEnv] = useState<ExecutionEnvironment | null>(null);
  const [testingRowId, setTestingRowId] = useState<string | null>(null);
  const [draftTesting, setDraftTesting] = useState(false);
  const [draftResult, setDraftResult] = useState<TestExecutionEnvResult | null>(null);
  const [form] = Form.useForm();

  const kindWatch: ExecutionEnvKind = Form.useWatch('kind', form) ?? 'local_docker';
  const authModeWatch: ExecutionEnvAuthMode = Form.useWatch('auth_mode', form) ?? 'none';

  const { data: caps } = useQuery({
    queryKey: ['execution-capabilities'],
    queryFn: getExecutionCapabilities,
    retry: false,
  });

  const { data: environments, isLoading } = useQuery({
    queryKey: ['execution-environments'],
    queryFn: getExecutionEnvironments,
  });

  const { data: credsData } = useQuery({
    queryKey: ['credentials-all'],
    queryFn: () => getCredentials(1, 100),
    enabled: canManage,
  });

  const createMut = useMutation({
    mutationFn: createExecutionEnvironment,
    onSuccess: () => {
      message.success('执行环境已登记');
      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
      closeModal();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: Parameters<typeof updateExecutionEnvironment>[1] }) =>
      updateExecutionEnvironment(id, payload),
    onSuccess: () => {
      message.success('执行环境已更新');
      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
      closeModal();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const closeModal = () => {
    setModalOpen(false);
    setEditTarget(null);
    setDraftResult(null);
    form.resetFields();
  };

  const openCreate = () => {
    setEditTarget(null);
    setDraftResult(null);
    form.resetFields();
    form.setFieldsValue({
      kind: 'remote_docker',
      auth_mode: 'ssh',
      runtime_adapter: 'auto',
      enabled: true,
      is_default: false,
    });
    setModalOpen(true);
  };

  const openEdit = (env: ExecutionEnvironment) => {
    setEditTarget(env);
    setDraftResult(null);
    form.resetFields();
    form.setFieldsValue({
      name: env.name,
      description: env.description || '',
      kind: env.kind,
      docker_host: env.docker_host || '',
      auth_mode: env.auth_mode || (env.kind === 'kubernetes' ? 'kubeconfig' : 'none'),
      runtime_adapter: env.runtime_adapter || 'auto',
      credential_id: env.credential_id || undefined,
      k8s_namespace: env.k8s_namespace || '',
      enabled: env.enabled ?? true,
      is_default: env.is_default,
    });
    setModalOpen(true);
  };

  const handleSave = async () => {
    const v = await form.validateFields();
    const payload = {
      name: v.name,
      description: v.description || '',
      kind: v.kind as ExecutionEnvKind,
      docker_host: v.kind === 'remote_docker' ? v.docker_host : null,
      auth_mode:
        v.kind === 'kubernetes'
          ? ('kubeconfig' as const)
          : v.kind === 'local_docker'
            ? ('none' as const)
            : (v.auth_mode as ExecutionEnvAuthMode),
      runtime_adapter:
        v.kind === 'remote_docker'
          ? ((v.runtime_adapter || 'auto') as RuntimeAdapter)
          : ('auto' as const),
      credential_id:
        v.kind === 'local_docker' || (v.kind === 'remote_docker' && v.auth_mode === 'none')
          ? null
          : v.credential_id ?? null,
      k8s_namespace: v.kind === 'kubernetes' ? v.k8s_namespace || null : null,
      enabled: v.enabled ?? true,
      is_default: !!v.is_default,
    };

    if (editTarget) {
      updateMut.mutate({ id: editTarget.id, payload });
    } else {
      createMut.mutate(payload);
    }
  };

  const handleDraftTest = async () => {
    try {
      const v = await form.validateFields([
        'kind',
        'docker_host',
        'auth_mode',
        'runtime_adapter',
        'credential_id',
        'k8s_namespace',
      ]);
      setDraftTesting(true);
      setDraftResult(null);
      const res = await testDraftExecutionEnvironment({
        kind: v.kind,
        docker_host: v.kind === 'remote_docker' ? v.docker_host : null,
        auth_mode: v.kind === 'kubernetes' ? 'kubeconfig' : v.kind === 'local_docker' ? 'none' : v.auth_mode,
        runtime_adapter: v.kind === 'remote_docker' ? v.runtime_adapter || 'auto' : 'auto',
        credential_id: v.credential_id ?? null,
        k8s_namespace: v.kind === 'kubernetes' ? v.k8s_namespace || null : null,
      });
      setDraftResult(res);
    } catch (e: unknown) {
      if (e instanceof Error) message.error(e.message);
    } finally {
      setDraftTesting(false);
    }
  };

  const handleRowTest = async (env: ExecutionEnvironment) => {
    setTestingRowId(env.id);
    try {
      const res = await testExecutionEnvironment(env.id);
      if (res.ok) {
        message.success(res.message);
      } else {
        message.error(res.message);
        if (res.diagnostics) {
          setDetailEnv({
            ...env,
            last_test_ok: res.ok,
            last_test_message: res.message,
            last_test_details: res.diagnostics,
            detected_runtime: res.diagnostics.detected_runtime ?? env.detected_runtime,
          });
        }
      }
      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '探测失败');
    } finally {
      setTestingRowId(null);
    }
  };

  const handleDelete = async (env: ExecutionEnvironment) => {
    try {
      await deleteExecutionEnvironment(env.id, false);
      message.success('执行环境已删除');
      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : '删除失败';
      if (msg.includes('正被以下管道引用')) {
        modal.confirm({
          title: `执行环境「${env.name}」仍被引用`,
          content: `${msg}。确定要强制删除吗？`,
          okText: '强制删除',
          okButtonProps: { danger: true },
          cancelText: '取消',
          onOk: async () => {
            await deleteExecutionEnvironment(env.id, true);
            message.success('执行环境已强制删除');
            queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
          },
        });
      } else {
        message.error(msg);
      }
    }
  };

  const filteredCredentials = (credsData?.items ?? []).filter((c) => {
    if (kindWatch === 'kubernetes') return c.cred_type === 'kubeconfig';
    if (kindWatch === 'remote_docker' && authModeWatch === 'tls') return c.cred_type === 'docker_tls';
    if (kindWatch === 'remote_docker' && authModeWatch === 'ssh') return c.cred_type === 'ssh_key';
    return false;
  });

  const columns = [
    {
      title: '名称',
      key: 'name',
      width: 145,
      render: (_: unknown, r: ExecutionEnvironment) => (
        <Space direction="vertical" size={2} style={{ width: '100%' }}>
          <Space size={6} style={{ maxWidth: '100%' }}>
            <Typography.Text strong ellipsis={{ tooltip: true }} style={{ maxWidth: r.is_default ? 84 : 125 }}>
              {r.name}
            </Typography.Text>
            {r.is_default && (
              <Tag bordered={false} style={tintStyle('orange')}>
                默认
              </Tag>
            )}
          </Space>
          {r.description && (
            <Typography.Text type="secondary" ellipsis={{ tooltip: true }} style={{ fontSize: 12, maxWidth: '100%' }}>
              {r.description}
            </Typography.Text>
          )}
        </Space>
      ),
    },
    {
      title: '种类',
      dataIndex: 'kind',
      key: 'kind',
      width: 100,
      render: (k: ExecutionEnvKind) => {
        const meta = kindLabel[k] || { label: k, tone: 'gray' as ToneName };
        return (
          <Tag bordered={false} style={tintStyle(meta.tone)}>
            {meta.label}
          </Tag>
        );
      },
    },
    {
      title: '目标地址 / 命名空间',
      key: 'target',
      render: (_: unknown, r: ExecutionEnvironment) => {
        const targetText =
          r.kind === 'kubernetes'
            ? r.k8s_namespace
              ? `ns: ${r.k8s_namespace}`
              : '默认命名空间'
            : r.docker_host || '本机 Docker';
        return (
          <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {targetText}
          </Typography.Text>
        );
      },
    },
    {
      title: '认证与执行通道',
      key: 'auth',
      width: 215,
      render: (_: unknown, r: ExecutionEnvironment) => {
        const mode = r.auth_mode || 'none';
        const effectiveAdapter =
          r.last_test_details?.effective_adapter ||
          r.last_test_details?.recommended_adapter ||
          (r.runtime_adapter && r.runtime_adapter !== 'auto' ? r.runtime_adapter : undefined);
        const adapterMeta = effectiveAdapter
          ? runtimeAdapterMeta[effectiveAdapter as RuntimeAdapter]
          : undefined;
        return (
          <Space direction="vertical" size={4}>
            <Space size={4} wrap>
              <Tag>{authModeLabel[mode] || mode}</Tag>
              {r.credential_name && <Typography.Text type="secondary">{r.credential_name}</Typography.Text>}
            </Space>
            {r.kind === 'remote_docker' && (
              <Space size={4} wrap>
                <Tag bordered={false} style={tintStyle(adapterMeta?.tone || 'blue')}>
                  {r.runtime_adapter === 'auto' && adapterMeta
                    ? `auto → ${adapterMeta.short}`
                    : runtimeAdapterMeta[r.runtime_adapter || 'auto']?.short || r.runtime_adapter || 'auto'}
                </Tag>
                {r.detected_runtime && (
                  <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                    {r.detected_runtime}
                  </Typography.Text>
                )}
              </Space>
            )}
          </Space>
        );
      },
    },
    {
      title: '状态',
      key: 'enabled',
      width: 68,
      render: (_: unknown, r: ExecutionEnvironment) => {
        const enabled = r.enabled !== false;
        return (
          <Tag bordered={false} style={tintStyle(enabled ? 'green' : 'gray')}>
            {enabled ? '启用' : '停用'}
          </Tag>
        );
      },
    },
    {
      title: '最近探测',
      key: 'last_test',
      width: 150,
      render: (_: unknown, r: ExecutionEnvironment) => {
        if (r.last_test_ok === undefined || r.last_test_ok === null) {
          return <Typography.Text type="secondary">未探测</Typography.Text>;
        }
        return (
          <Space size={4} wrap>
            <Tooltip title={r.last_test_message || ''}>
              <Space size={4}>
                <Tag bordered={false} style={tintStyle(r.last_test_ok ? 'green' : 'red')}>
                  {r.last_test_ok ? '连通' : '异常'}
                </Tag>
                {r.last_tested_at && (
                  <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                    {dayjs(r.last_tested_at).fromNow()}
                  </Typography.Text>
                )}
              </Space>
            </Tooltip>
            {r.last_test_details && (
              <Button
                type="link"
                size="small"
                style={{ paddingInline: 4 }}
                icon={<InfoCircleOutlined />}
                onClick={() => setDetailEnv(r)}
              >
                诊断详情
              </Button>
            )}
          </Space>
        );
      },
    },
    ...(canManage
      ? [
          {
            title: '操作',
            key: 'actions',
            width: 224,
            render: (_: unknown, r: ExecutionEnvironment) => (
              <Space size={4} wrap>
                <Button
                  size="small"
                  icon={<ApiOutlined />}
                  loading={testingRowId === r.id}
                  onClick={() => handleRowTest(r)}
                >
                  测试
                </Button>
                {!r.is_default && (
                  <Button
                    size="small"
                    icon={<StarOutlined />}
                    onClick={() => updateMut.mutate({ id: r.id, payload: { is_default: true } })}
                  >
                    设默认
                  </Button>
                )}
                <Button size="small" icon={<EditOutlined />} onClick={() => openEdit(r)}>
                  编辑
                </Button>
                <Popconfirm title={`确认删除执行环境「${r.name}」？`} onConfirm={() => handleDelete(r)}>
                  <Button size="small" danger>
                    删除
                  </Button>
                </Popconfirm>
              </Space>
            ),
          },
        ]
      : []),
  ];

  return (
    <div>
      {caps && (
        <Card size="small" className="sm-glass" style={{ marginBottom: tokens.space.md }}>
          <Space wrap size="middle" style={{ width: '100%', justifyContent: 'space-between' }}>
            <Space wrap size="middle">
              <ClusterOutlined style={{ fontSize: 18, color: '#0071e3' }} />
              <span style={{ fontWeight: 600 }}>SunMao 宿主运行能力</span>
              <Tag bordered={false} style={tintStyle(caps.kubernetes ? 'green' : 'gray')}>
                {caps.kubernetes ? <CheckCircleOutlined /> : <CloseCircleOutlined />} 宿主 Kubernetes
              </Tag>
              <Tag bordered={false} style={tintStyle(caps.local_docker ? 'green' : 'gray')}>
                {caps.local_docker ? <CheckCircleOutlined /> : <CloseCircleOutlined />} 本地 Docker
              </Tag>
            </Space>
            <Typography.Text type="secondary" style={{ fontSize: 13 }}>
              {caps.default_tier_description}
            </Typography.Text>
          </Space>
        </Card>
      )}

      <div
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          justifyContent: 'space-between',
          alignItems: 'center',
          gap: 12,
          marginBottom: tokens.space.md,
        }}
      >
        <h2 className="sm-page-title" style={{ margin: 0 }}>
          执行环境
        </h2>
        {canManage && (
          <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
            登记环境
          </Button>
        )}
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          scroll={{ x: 960 }}
          loading={isLoading}
          dataSource={environments}
          columns={columns}
          pagination={false}
        />
      </Card>

      <Modal
        title={editTarget ? `编辑执行环境：${editTarget.name}` : '登记执行环境'}
        open={modalOpen}
        width={620}
        onCancel={closeModal}
        onOk={handleSave}
        confirmLoading={createMut.isPending || updateMut.isPending}
      >
        <Form form={form} layout="vertical">
          <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
            <Form.Item name="name" label="名称" rules={[{ required: true, message: '请输入环境名称' }]}>
              <Input placeholder="edge-docker / prod-k8s" />
            </Form.Item>
            <Form.Item name="kind" label="环境类型" rules={[{ required: true }]}>
              <Select
                onChange={(val: ExecutionEnvKind) => {
                  setDraftResult(null);
                  if (val === 'kubernetes') {
                    form.setFieldsValue({ auth_mode: 'kubeconfig', credential_id: undefined });
                  } else if (val === 'local_docker') {
                    form.setFieldsValue({ auth_mode: 'none', credential_id: undefined, docker_host: '' });
                  } else {
                    form.setFieldsValue({
                      auth_mode: 'ssh',
                      runtime_adapter: 'auto',
                      credential_id: undefined,
                    });
                  }
                }}
                options={[
                  { value: 'local_docker', label: '本地 Docker' },
                  { value: 'remote_docker', label: '远程 Docker（mTLS / SSH）' },
                  { value: 'kubernetes', label: '外部 Kubernetes 集群' },
                ]}
              />
            </Form.Item>
          </div>

          <Form.Item name="description" label="说明">
            <Input placeholder="用途备注（可选）" />
          </Form.Item>

          {kindWatch === 'remote_docker' && (
            <>
              <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
                <Form.Item name="auth_mode" label="Docker 认证方式" rules={[{ required: true }]}>
                  <Select
                    onChange={(val: ExecutionEnvAuthMode) => {
                      form.setFieldValue('credential_id', undefined);
                      if (val !== 'ssh') {
                        form.setFieldValue('runtime_adapter', 'auto');
                      }
                      setDraftResult(null);
                    }}
                    options={[
                      { value: 'ssh', label: 'SSH 隧道（ssh:// + ssh_key 凭证，支持自适应）' },
                      { value: 'tls', label: 'mTLS 证书（tcp:// + docker_tls 凭证）' },
                      { value: 'none', label: '无认证（仅限内网调试）' },
                    ]}
                  />
                </Form.Item>
                <Form.Item
                  name="runtime_adapter"
                  label="执行通道"
                  tooltip="auto 模式将在测试连接或首次运行前自动探测远端 Docker / Podman 最佳通道"
                >
                  <Select
                    onChange={() => setDraftResult(null)}
                    options={(Object.keys(runtimeAdapterMeta) as RuntimeAdapter[]).map((k) => ({
                      value: k,
                      label: runtimeAdapterMeta[k].label,
                      disabled: authModeWatch !== 'ssh' && k.startsWith('ssh_cli_'),
                    }))}
                  />
                </Form.Item>
              </div>
              <Form.Item
                name="docker_host"
                label="DOCKER_HOST"
                rules={[{ required: true, message: '请输入 DOCKER_HOST' }]}
              >
                <Input
                  className="sm-mono"
                  placeholder={authModeWatch === 'ssh' ? 'ssh://root@10.0.0.8' : 'tcp://10.0.0.8:2376'}
                />
              </Form.Item>
              {authModeWatch !== 'none' && (
                <Form.Item
                  name="credential_id"
                  label={authModeWatch === 'tls' ? '关联 Docker TLS 凭证' : '关联 SSH 密钥凭证'}
                  rules={[{ required: true, message: '请选择关联凭证' }]}
                >
                  <Select
                    showSearch
                    optionFilterProp="label"
                    placeholder="请在「凭证管理」提前创建对应凭证"
                    options={filteredCredentials.map((c) => ({
                      value: c.id,
                      label: `${c.name} (${c.cred_type})`,
                    }))}
                  />
                </Form.Item>
              )}
            </>
          )}

          {kindWatch === 'kubernetes' && (
            <>
              <Form.Item
                name="credential_id"
                label="关联 Kubeconfig 凭证"
                rules={[{ required: true, message: '请选择 kubeconfig 凭证' }]}
              >
                <Select
                  showSearch
                  optionFilterProp="label"
                  placeholder="选择 kubeconfig 凭证"
                  options={filteredCredentials.map((c) => ({
                    value: c.id,
                    label: c.name,
                  }))}
                />
              </Form.Item>
              <Form.Item name="k8s_namespace" label="默认构建命名空间（可选）">
                <Input className="sm-mono" placeholder="留空使用平台 executor.build_namespace" />
              </Form.Item>
            </>
          )}

          <Space size="large" style={{ marginBottom: 12 }}>
            <Form.Item name="enabled" label="启用状态" valuePropName="checked" style={{ marginBottom: 0 }}>
              <Switch checkedChildren="启用" unCheckedChildren="停用" />
            </Form.Item>
            <Form.Item
              name="is_default"
              label="设为同档位默认"
              valuePropName="checked"
              style={{ marginBottom: 0 }}
            >
              <Switch checkedChildren="是" unCheckedChildren="否" />
            </Form.Item>
          </Space>

          <div style={{ marginBottom: 8 }}>
            <Button icon={<ApiOutlined />} loading={draftTesting} onClick={handleDraftTest}>
              测试连接
            </Button>
          </div>
          {draftResult && (
            <div style={{ marginBottom: 8 }}>
              <Alert
                type={draftResult.ok ? 'success' : 'error'}
                message={draftResult.message}
                showIcon
              />
              {draftResult.diagnostics && renderDiagnosticsCard(draftResult.diagnostics)}
            </div>
          )}
        </Form>
      </Modal>

      <Modal
        title={`执行环境诊断详情：${detailEnv?.name ?? ''}`}
        open={Boolean(detailEnv)}
        width={680}
        onCancel={() => setDetailEnv(null)}
        footer={[
          <Button key="close" type="primary" onClick={() => setDetailEnv(null)}>
            关闭
          </Button>,
        ]}
      >
        {detailEnv && (
          <div>
            {detailEnv.last_test_message && (
              <Alert
                type={detailEnv.last_test_ok ? 'success' : 'error'}
                message={detailEnv.last_test_message}
                showIcon
              />
            )}
            {detailEnv.last_test_details ? (
              renderDiagnosticsCard(detailEnv.last_test_details)
            ) : (
              <Typography.Text type="secondary">暂无结构化诊断记录，请点击列表中的「测试」重新探测。</Typography.Text>
            )}
          </div>
        )}
      </Modal>
    </div>
  );
};

export default Environments;
