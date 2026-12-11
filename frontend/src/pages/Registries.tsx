import React, { useState } from 'react';
import {
  Alert,
  Button,
  Card,
  Drawer,
  Empty,
  Form,
  Input,
  Modal,
  Popconfirm,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from 'antd';
import {
  ApiOutlined,
  CloudServerOutlined,
  DeleteOutlined,
  EditOutlined,
  FolderOpenOutlined,
  LinkOutlined,
  PlusOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  createRegistry,
  deleteRegistry,
  getRegistries,
  getRegistryCharts,
  getRegistryReferences,
  testDraftRegistry,
  testRegistry,
  updateRegistry,
} from '../api/registries';
import { getCredentials } from '../api/credentials';
import { useAuth } from '../hooks/useAuth';
import type {
  ArtifactRegistry,
  ArtifactRegistryKind,
  AssetReferencesResponse,
  HelmRepoChartSummary,
  TestArtifactRegistryResult,
} from '../types';

const Registries: React.FC = () => {
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManage = hasGlobalPerm('registry.manage');

  const [kindFilter, setKindFilter] = useState<ArtifactRegistryKind | undefined>();
  const [searchQ, setSearchQ] = useState('');
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<ArtifactRegistry | null>(null);
  const [authMode, setAuthMode] = useState<'existing' | 'inline' | 'anonymous'>('existing');
  const [draftResult, setDraftResult] = useState<TestArtifactRegistryResult | null>(null);
  const [testingDraft, setTestingDraft] = useState(false);
  const [refTarget, setRefTarget] = useState<AssetReferencesResponse | null>(null);
  const [chartsReg, setChartsReg] = useState<ArtifactRegistry | null>(null);
  const [charts, setCharts] = useState<HelmRepoChartSummary[]>([]);
  const [loadingCharts, setLoadingCharts] = useState(false);
  const [form] = Form.useForm();

  const { data: registries, isLoading } = useQuery({
    queryKey: ['registries', kindFilter, searchQ],
    queryFn: () =>
      getRegistries({
        kind: kindFilter,
        q: searchQ.trim() || undefined,
      }),
  });

  const { data: regCreds } = useQuery({
    queryKey: ['credentials-registry'],
    queryFn: () => getCredentials(1, 200, { capability: 'registry_auth' }),
    enabled: modalOpen,
  });

  const createMut = useMutation({
    mutationFn: createRegistry,
    onSuccess: () => {
      message.success('制品仓库已创建');
      queryClient.invalidateQueries({ queryKey: ['registries'] });
      queryClient.invalidateQueries({ queryKey: ['credentials-registry'] });
      setModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: Parameters<typeof updateRegistry>[1] }) =>
      updateRegistry(id, payload),
    onSuccess: () => {
      message.success('制品仓库已更新');
      queryClient.invalidateQueries({ queryKey: ['registries'] });
      setModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteRegistry,
    onSuccess: () => {
      message.success('已删除制品仓库');
      queryClient.invalidateQueries({ queryKey: ['registries'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const testMut = useMutation({
    mutationFn: testRegistry,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ['registries'] });
      if (res.ok) message.success(res.message);
      else message.error(res.message);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const openCreate = () => {
    setEditing(null);
    setDraftResult(null);
    setAuthMode('existing');
    form.resetFields();
    form.setFieldsValue({
      kind: 'oci',
      tls_verify: true,
      is_mirror_proxy: false,
    });
    setModalOpen(true);
  };

  const openEdit = (r: ArtifactRegistry) => {
    setEditing(r);
    setDraftResult(null);
    setAuthMode(r.credential_id ? 'existing' : 'anonymous');
    form.setFieldsValue({
      name: r.name,
      kind: r.kind,
      endpoint: r.endpoint,
      default_namespace: r.default_namespace,
      credential_id: r.credential_id || undefined,
      tls_verify: r.tls_verify,
      ca_cert: r.ca_cert || '',
      is_mirror_proxy: r.is_mirror_proxy,
      mirror_for: r.mirror_for.join(', '),
      description: r.description,
    });
    setModalOpen(true);
  };

  const buildPayloadFromForm = async () => {
    const v = await form.validateFields();
    const mirror_for = String(v.mirror_for || '')
      .split(',')
      .map((s: string) => s.trim())
      .filter(Boolean);
    const inline_credential =
      authMode === 'inline'
        ? {
            name: v.inline_cred_name?.trim() || undefined,
            username: v.inline_username,
            password: v.inline_password,
          }
        : undefined;
    const credential_id = authMode === 'existing' ? v.credential_id || null : null;
    return {
      name: v.name,
      kind: v.kind as ArtifactRegistryKind,
      endpoint: v.endpoint,
      default_namespace: v.default_namespace || '',
      credential_id,
      inline_credential,
      clear_credential: !!editing && authMode === 'anonymous' && !!editing.credential_id,
      tls_verify: Boolean(v.tls_verify),
      ca_cert: v.ca_cert || null,
      clear_ca_cert: !!editing && !v.ca_cert?.trim() && editing.has_ca_cert,
      is_mirror_proxy: Boolean(v.is_mirror_proxy),
      mirror_for,
      scope: 'global' as const,
      description: v.description || '',
    };
  };

  const handleSubmit = async () => {
    const payload = await buildPayloadFromForm();
    if (editing) {
      updateMut.mutate({ id: editing.id, payload });
    } else {
      createMut.mutate(payload);
    }
  };

  const handleTestDraft = async () => {
    const v = await form.validateFields(['kind', 'endpoint']);
    setTestingDraft(true);
    try {
      const res = await testDraftRegistry({
        kind: v.kind,
        endpoint: v.endpoint,
        default_namespace: form.getFieldValue('default_namespace'),
        credential_id: authMode === 'existing' ? form.getFieldValue('credential_id') || null : null,
        inline_credential:
          authMode === 'inline'
            ? {
                username: form.getFieldValue('inline_username') || '',
                password: form.getFieldValue('inline_password') || '',
              }
            : undefined,
        tls_verify: form.getFieldValue('tls_verify') ?? true,
        ca_cert: form.getFieldValue('ca_cert') || null,
      });
      setDraftResult(res);
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '测试失败');
    } finally {
      setTestingDraft(false);
    }
  };

  const openChartsDrawer = async (r: ArtifactRegistry) => {
    setChartsReg(r);
    setCharts([]);
    setLoadingCharts(true);
    try {
      setCharts(await getRegistryCharts(r.id));
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '加载 Chart 索引失败');
    } finally {
      setLoadingCharts(false);
    }
  };

  return (
    <Space direction="vertical" size={16} style={{ width: '100%' }}>
      <Card
        title={
          <Space>
            <CloudServerOutlined />
            <span>制品与镜像仓库资产</span>
          </Space>
        }
        extra={
          <Space>
            <Select
              allowClear
              placeholder="仓库类型"
              style={{ width: 140 }}
              value={kindFilter}
              onChange={setKindFilter}
              options={[
                { value: 'oci', label: 'OCI / Docker 镜像' },
                { value: 'helm_http', label: 'HTTP Helm Repo' },
              ]}
            />
            <Input.Search
              allowClear
              placeholder="搜索仓库名/端点"
              style={{ width: 220 }}
              onSearch={setSearchQ}
              onChange={(e) => {
                if (!e.target.value) setSearchQ('');
              }}
            />
            {canManage && (
              <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
                登记仓库
              </Button>
            )}
          </Space>
        }
      >
        <Table
          rowKey="id"
          loading={isLoading}
          dataSource={registries || []}
          pagination={{ pageSize: 15 }}
          columns={[
            {
              title: '名称',
              dataIndex: 'name',
              key: 'name',
              render: (name: string, r: ArtifactRegistry) => (
                <Space>
                  <strong>{name}</strong>
                  <Tag color={r.kind === 'oci' ? 'blue' : 'purple'}>
                    {r.kind === 'oci' ? 'OCI' : 'Helm HTTP'}
                  </Tag>
                  {r.is_mirror_proxy && <Tag color="cyan">Mirror代理</Tag>}
                </Space>
              ),
            },
            {
              title: '端点与默认命名空间',
              key: 'endpoint',
              render: (_: unknown, r: ArtifactRegistry) => (
                <Space direction="vertical" size={0}>
                  <Typography.Text code>{r.endpoint}</Typography.Text>
                  {r.default_namespace && (
                    <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                      ns: {r.default_namespace}
                    </Typography.Text>
                  )}
                </Space>
              ),
            },
            {
              title: '认证与 TLS',
              key: 'auth',
              render: (_: unknown, r: ArtifactRegistry) => (
                <Space wrap>
                  {r.credential_name ? <Tag color="geekblue">{r.credential_name}</Tag> : <Tag>匿名</Tag>}
                  {!r.tls_verify && <Tag color="warning">跳过TLS</Tag>}
                  {r.has_ca_cert && <Tag color="cyan">自定义CA</Tag>}
                </Space>
              ),
            },
            {
              title: '最近探测',
              key: 'test',
              render: (_: unknown, r: ArtifactRegistry) =>
                r.last_test_ok == null ? (
                  <Tag>未探测</Tag>
                ) : (
                  <Tag color={r.last_test_ok ? 'success' : 'error'}>
                    {r.last_test_ok ? '正常' : '失败'}
                  </Tag>
                ),
            },
            {
              title: '操作',
              key: 'actions',
              width: 300,
              render: (_: unknown, r: ArtifactRegistry) => (
                <Space>
                  {r.kind === 'helm_http' && (
                    <Button
                      size="small"
                      icon={<FolderOpenOutlined />}
                      onClick={() => openChartsDrawer(r)}
                    >
                      Chart索引
                    </Button>
                  )}
                  <Button
                    size="small"
                    icon={<LinkOutlined />}
                    onClick={async () =>
                      setRefTarget(
                        await getRegistryReferences(r.id).catch((e) => {
                          message.error(e.message);
                          return null;
                        })
                      )
                    }
                  >
                    引用
                  </Button>
                  {canManage && (
                    <Button
                      size="small"
                      icon={<ApiOutlined />}
                      loading={testMut.isPending}
                      onClick={() => testMut.mutate(r.id)}
                    >
                      探测
                    </Button>
                  )}
                  {canManage && (
                    <Button size="small" icon={<EditOutlined />} onClick={() => openEdit(r)} />
                  )}
                  {canManage && (
                    <Popconfirm
                      title={`确定删除制品仓库「${r.name}」？`}
                      onConfirm={() => deleteMut.mutate(r.id)}
                    >
                      <Button size="small" danger icon={<DeleteOutlined />} />
                    </Popconfirm>
                  )}
                </Space>
              ),
            },
          ]}
        />
      </Card>

      <Modal
        title={editing ? `编辑制品仓库：${editing.name}` : '登记制品与镜像仓库'}
        open={modalOpen}
        width={680}
        onCancel={() => setModalOpen(false)}
        footer={[
          <Button key="test" icon={<ApiOutlined />} loading={testingDraft} onClick={handleTestDraft}>
            连通与鉴权测试
          </Button>,
          <Button key="cancel" onClick={() => setModalOpen(false)}>
            取消
          </Button>,
          <Button
            key="ok"
            type="primary"
            loading={createMut.isPending || updateMut.isPending}
            onClick={handleSubmit}
          >
            保存
          </Button>,
        ]}
      >
        {draftResult && (
          <Alert
            style={{ marginBottom: 12 }}
            type={draftResult.ok ? 'success' : 'error'}
            showIcon
            message={draftResult.message}
          />
        )}
        <Form form={form} layout="vertical">
          <Form.Item name="name" label="仓库资产名" rules={[{ required: true }]}>
            <Input placeholder="harbor-prod" />
          </Form.Item>
          <Form.Item name="kind" label="仓库类型" rules={[{ required: true }]}>
            <Select
              options={[
                { value: 'oci', label: 'OCI / Docker Registry（镜像 & OCI Chart）' },
                { value: 'helm_http', label: 'HTTP Helm Repo（ChartMuseum / Nexus Helm）' },
              ]}
            />
          </Form.Item>
          <Form.Item name="endpoint" label="端点地址" rules={[{ required: true }]}>
            <Input placeholder="harbor.corp.local 或 https://charts.corp.local/repo" />
          </Form.Item>
          <Form.Item name="default_namespace" label="默认命名空间 / Project（可选）">
            <Input placeholder="library" />
          </Form.Item>

          <Form.Item label="认证模式">
            <Select
              value={authMode}
              onChange={(v) => setAuthMode(v)}
              options={[
                { value: 'existing', label: '引用已有凭据' },
                { value: 'inline', label: '内联新建并绑定凭据' },
                { value: 'anonymous', label: '匿名公开访问' },
              ]}
            />
          </Form.Item>

          {authMode === 'existing' && (
            <Form.Item name="credential_id" label="关联凭据">
              <Select
                allowClear
                placeholder="选择具备 registry_auth 能力的凭据"
                options={(regCreds?.items || []).map((c) => ({
                  value: c.id,
                  label: `${c.name} (${c.type_label || c.cred_type})`,
                }))}
              />
            </Form.Item>
          )}

          {authMode === 'inline' && (
            <Space style={{ width: '100%' }} size={12}>
              <Form.Item name="inline_cred_name" label="凭据名（可选）" style={{ flex: 1 }}>
                <Input placeholder="默认 reg-<仓库名>" />
              </Form.Item>
              <Form.Item
                name="inline_username"
                label="用户名"
                rules={[{ required: true }]}
                style={{ flex: 1 }}
              >
                <Input />
              </Form.Item>
              <Form.Item
                name="inline_password"
                label="密码 / Token"
                rules={[{ required: true }]}
                style={{ flex: 1 }}
              >
                <Input.Password />
              </Form.Item>
            </Space>
          )}

          <Form.Item name="tls_verify" valuePropName="checked" label="TLS 证书校验">
            <Switch />
          </Form.Item>
          <Form.Item name="ca_cert" label="自签名 CA 证书 PEM（可选）">
            <Input.TextArea rows={3} placeholder="-----BEGIN CERTIFICATE-----" />
          </Form.Item>
          <Form.Item name="is_mirror_proxy" valuePropName="checked" label="作为 Pull-Through Cache Mirror 代理">
            <Switch />
          </Form.Item>
          <Form.Item name="mirror_for" label="代理源域名（逗号分隔，例如 docker.io, ghcr.io）">
            <Input placeholder="docker.io, ghcr.io" />
          </Form.Item>
          <Form.Item name="description" label="备注">
            <Input.TextArea rows={2} />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={refTarget ? `引用关系：${refTarget.resource_name}` : '引用关系'}
        open={!!refTarget}
        onCancel={() => setRefTarget(null)}
        footer={null}
      >
        {refTarget &&
          (refTarget.references.length === 0 ? (
            <Empty description="暂无容器集群或流水线引用，可安全删除" />
          ) : (
            <Space direction="vertical">
              {refTarget.references.map((item) => (
                <Tag key={`${item.kind}-${item.id}`} color="blue">
                  {item.kind}: {item.name} {item.detail ? `(${item.detail})` : ''}
                </Tag>
              ))}
            </Space>
          ))}
      </Modal>

      <Drawer
        title={chartsReg ? `Helm 仓库 Chart 索引：${chartsReg.name}` : 'Chart 索引'}
        open={!!chartsReg}
        width={680}
        onClose={() => setChartsReg(null)}
      >
        <Table
          size="small"
          loading={loadingCharts}
          rowKey="name"
          dataSource={charts}
          pagination={{ pageSize: 15 }}
          columns={[
            { title: 'Chart', dataIndex: 'name', key: 'name' },
            { title: '最新版本', dataIndex: 'latest_version', key: 'latest_version', width: 110 },
            { title: 'AppVersion', dataIndex: 'app_version', key: 'app_version', width: 110 },
            {
              title: '可用版本数',
              key: 'ver_count',
              width: 100,
              render: (_: unknown, r: HelmRepoChartSummary) => r.versions.length,
            },
            { title: '描述', dataIndex: 'description', key: 'description' },
          ]}
        />
      </Drawer>
    </Space>
  );
};

export default Registries;
