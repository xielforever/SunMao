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
  BranchesOutlined,
  CopyOutlined,
  DeleteOutlined,
  EditOutlined,
  LinkOutlined,
  PlusOutlined,
  SearchOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  createGitProvider,
  deleteGitProvider,
  getGitProviderReferences,
  getGitProviderRepos,
  getGitProviders,
  testDraftGitProvider,
  testGitProvider,
  updateGitProvider,
} from '../api/gitProviders';
import { getCredentials } from '../api/credentials';
import { useAuth } from '../hooks/useAuth';
import type {
  AssetReferencesResponse,
  GitProvider,
  GitProviderType,
  TestGitProviderResult,
} from '../types';

const PROVIDER_COLORS: Record<string, string> = {
  gitlab: 'orange',
  github: 'geekblue',
  gitee: 'red',
  generic: 'default',
};

const GitProviders: React.FC = () => {
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManage = hasGlobalPerm('git_provider.manage');

  const [filterProvider, setFilterProvider] = useState<GitProviderType | undefined>();
  const [searchText, setSearchText] = useState('');
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<GitProvider | null>(null);
  const [draftResult, setDraftResult] = useState<TestGitProviderResult | null>(null);
  const [testingDraft, setTestingDraft] = useState(false);
  const [refTarget, setRefTarget] = useState<AssetReferencesResponse | null>(null);
  const [reposDrawerProvider, setReposDrawerProvider] = useState<GitProvider | null>(null);
  const [repoSearch, setRepoSearch] = useState('');
  const [form] = Form.useForm();

  const { data: providers, isLoading } = useQuery({
    queryKey: ['git-providers', filterProvider, searchText],
    queryFn: () =>
      getGitProviders({
        provider: filterProvider,
        q: searchText.trim() || undefined,
      }),
  });

  const { data: gitCreds } = useQuery({
    queryKey: ['credentials-git-global'],
    queryFn: () => getCredentials(1, 200, { capability: 'git_clone', scope: 'global' }),
    enabled: modalOpen,
  });

  const { data: repoList, isFetching: loadingRepos } = useQuery({
    queryKey: ['git-provider-repos', reposDrawerProvider?.id, repoSearch],
    queryFn: () => getGitProviderRepos(reposDrawerProvider!.id, repoSearch.trim() || undefined),
    enabled: !!reposDrawerProvider,
  });

  const createMut = useMutation({
    mutationFn: createGitProvider,
    onSuccess: () => {
      message.success('代码托管源已创建');
      queryClient.invalidateQueries({ queryKey: ['git-providers'] });
      setModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: Parameters<typeof updateGitProvider>[1] }) =>
      updateGitProvider(id, payload),
    onSuccess: () => {
      message.success('代码托管源已更新');
      queryClient.invalidateQueries({ queryKey: ['git-providers'] });
      setModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteGitProvider,
    onSuccess: () => {
      message.success('已删除');
      queryClient.invalidateQueries({ queryKey: ['git-providers'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const testMut = useMutation({
    mutationFn: testGitProvider,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ['git-providers'] });
      if (res.ok) message.success(res.message);
      else message.error(res.message);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const openCreate = () => {
    setEditing(null);
    setDraftResult(null);
    form.resetFields();
    form.setFieldsValue({
      provider: 'gitlab',
      tls_verify: true,
    });
    setModalOpen(true);
  };

  const openEdit = (item: GitProvider) => {
    setEditing(item);
    setDraftResult(null);
    form.resetFields();
    form.setFieldsValue({
      name: item.name,
      provider: item.provider,
      base_url: item.base_url,
      api_base_url: item.api_base_url,
      credential_id: item.credential_id || undefined,
      tls_verify: item.tls_verify,
      ca_cert: item.ca_cert || '',
      description: item.description,
    });
    setModalOpen(true);
  };

  const handleSubmit = async () => {
    const v = await form.validateFields();
    if (editing) {
      updateMut.mutate({
        id: editing.id,
        payload: {
          name: v.name,
          provider: v.provider,
          base_url: v.base_url,
          api_base_url: v.api_base_url,
          credential_id: v.credential_id || null,
          clear_credential: !v.credential_id && !!editing.credential_id,
          webhook_secret: v.webhook_secret || undefined,
          clear_webhook_secret: Boolean(v.clear_webhook_secret),
          tls_verify: v.tls_verify,
          ca_cert: v.ca_cert || null,
          clear_ca_cert: !v.ca_cert?.trim() && editing.has_ca_cert,
          description: v.description,
        },
      });
    } else {
      createMut.mutate({
        name: v.name,
        provider: v.provider,
        base_url: v.base_url,
        api_base_url: v.api_base_url,
        credential_id: v.credential_id || null,
        webhook_secret: v.webhook_secret || undefined,
        tls_verify: v.tls_verify,
        ca_cert: v.ca_cert || null,
        description: v.description,
      });
    }
  };

  const handleTestDraft = async () => {
    const v = await form.validateFields(['provider', 'base_url']);
    setTestingDraft(true);
    try {
      const res = await testDraftGitProvider({
        provider: v.provider,
        base_url: v.base_url,
        api_base_url: form.getFieldValue('api_base_url'),
        credential_id: form.getFieldValue('credential_id') || null,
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

  const copyWebhook = (url: string) => {
    navigator.clipboard.writeText(url);
    message.success('已复制专属 Webhook 回调地址');
  };

  const openRefs = async (id: string) => {
    try {
      setRefTarget(await getGitProviderReferences(id));
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '查询引用失败');
    }
  };

  return (
    <Space direction="vertical" size={16} style={{ width: '100%' }}>
      <Card
        title={
          <Space>
            <BranchesOutlined />
            <span>代码托管源</span>
          </Space>
        }
        extra={
          <Space>
            <Select
              allowClear
              placeholder="平台类型"
              style={{ width: 130 }}
              value={filterProvider}
              onChange={(val) => setFilterProvider(val)}
              options={[
                { value: 'gitlab', label: 'GitLab' },
                { value: 'github', label: 'GitHub' },
                { value: 'gitee', label: 'Gitee' },
                { value: 'generic', label: '通用 Git' },
              ]}
            />
            <Input.Search
              allowClear
              placeholder="搜索名称/地址"
              style={{ width: 220 }}
              onSearch={setSearchText}
              onChange={(e) => {
                if (!e.target.value) setSearchText('');
              }}
            />
            {canManage && (
              <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
                登记代码源
              </Button>
            )}
          </Space>
        }
      >
        <Table
          rowKey="id"
          loading={isLoading}
          dataSource={providers || []}
          pagination={{ pageSize: 15 }}
          columns={[
            {
              title: '名称',
              dataIndex: 'name',
              key: 'name',
              render: (name: string, r: GitProvider) => (
                <Space>
                  <strong>{name}</strong>
                  <Tag color={PROVIDER_COLORS[r.provider] || 'default'}>{r.provider}</Tag>
                </Space>
              ),
            },
            {
              title: 'Web / API 地址',
              key: 'urls',
              render: (_: unknown, r: GitProvider) => (
                <Space direction="vertical" size={0}>
                  <Typography.Text>{r.base_url}</Typography.Text>
                  <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                    API: {r.api_base_url}
                  </Typography.Text>
                </Space>
              ),
            },
            {
              title: '鉴权凭证与密钥',
              key: 'auth',
              render: (_: unknown, r: GitProvider) => (
                <Space wrap>
                  {r.credential_name ? <Tag color="blue">{r.credential_name}</Tag> : <Tag>匿名</Tag>}
                  {r.has_webhook_secret && <Tag color="purple">Webhook密钥</Tag>}
                  {!r.tls_verify && <Tag color="warning">跳过TLS</Tag>}
                  {r.has_ca_cert && <Tag color="cyan">自定义CA</Tag>}
                </Space>
              ),
            },
            {
              title: 'Webhook 端点',
              dataIndex: 'webhook_url',
              key: 'webhook_url',
              render: (url: string) => (
                <Space>
                  <Typography.Text code style={{ fontSize: 12 }}>
                    {url}
                  </Typography.Text>
                  <Button
                    size="small"
                    type="text"
                    icon={<CopyOutlined />}
                    onClick={() => copyWebhook(url)}
                  />
                </Space>
              ),
            },
            {
              title: '最近探测',
              key: 'test',
              render: (_: unknown, r: GitProvider) =>
                r.last_test_ok == null ? (
                  <Tag>未探测</Tag>
                ) : (
                  <Tag color={r.last_test_ok ? 'success' : 'error'}>
                    {r.last_test_ok ? '可达' : '失败'}
                  </Tag>
                ),
            },
            {
              title: '操作',
              key: 'actions',
              width: 280,
              render: (_: unknown, r: GitProvider) => (
                <Space>
                  {r.provider !== 'generic' && (
                    <Button
                      size="small"
                      icon={<SearchOutlined />}
                      onClick={() => {
                        setRepoSearch('');
                        setReposDrawerProvider(r);
                      }}
                    >
                      仓库
                    </Button>
                  )}
                  <Button size="small" icon={<LinkOutlined />} onClick={() => openRefs(r.id)}>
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
                      title={`确定删除代码托管源「${r.name}」？`}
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
        title={editing ? `编辑代码托管源：${editing.name}` : '登记代码托管源'}
        open={modalOpen}
        width={640}
        onCancel={() => setModalOpen(false)}
        footer={[
          <Button key="test" icon={<ApiOutlined />} loading={testingDraft} onClick={handleTestDraft}>
            连通测试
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
          <Form.Item name="name" label="实例名称" rules={[{ required: true }]}>
            <Input placeholder="corp-gitlab" />
          </Form.Item>
          <Form.Item name="provider" label="平台类型" rules={[{ required: true }]}>
            <Select
              options={[
                { value: 'gitlab', label: 'GitLab（含私有部署）' },
                { value: 'github', label: 'GitHub / GitHub Enterprise' },
                { value: 'gitee', label: 'Gitee' },
                { value: 'generic', label: '通用 Git' },
              ]}
            />
          </Form.Item>
          <Form.Item name="base_url" label="Web 基础地址" rules={[{ required: true }]}>
            <Input placeholder="https://gitlab.corp.local" />
          </Form.Item>
          <Form.Item name="api_base_url" label="API 基础地址（可选，留空自动推导）">
            <Input placeholder="https://gitlab.corp.local/api/v4" />
          </Form.Item>
          <Form.Item name="credential_id" label="访问凭证（全局 git_clone 能力凭证，可选）">
            <Select
              allowClear
              placeholder="选择全局 Git 凭证"
              options={(gitCreds?.items || []).map((c) => ({
                value: c.id,
                label: `${c.name} (${c.type_label || c.cred_type})`,
              }))}
            />
          </Form.Item>
          <Form.Item
            name="webhook_secret"
            label="Webhook 验签密钥（写入后加密保存）"
            extra={editing?.has_webhook_secret ? '已配置密钥；留空保持不变' : undefined}
          >
            <Input.Password placeholder="可选；优先级低于项目级密钥，高于 Nacos 默认" />
          </Form.Item>
          {editing?.has_webhook_secret && (
            <Form.Item name="clear_webhook_secret" valuePropName="checked">
              <Switch checkedChildren="清除现有 Webhook 密钥" unCheckedChildren="保留现有密钥" />
            </Form.Item>
          )}
          <Form.Item name="tls_verify" valuePropName="checked" label="TLS 证书校验">
            <Switch />
          </Form.Item>
          <Form.Item name="ca_cert" label="自签名 CA 证书 PEM（可选）">
            <Input.TextArea rows={3} placeholder="-----BEGIN CERTIFICATE-----" />
          </Form.Item>
          <Form.Item name="description" label="备注">
            <Input.TextArea rows={2} />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={refTarget ? `代码托管源引用关系：${refTarget.resource_name}` : '引用关系'}
        open={!!refTarget}
        onCancel={() => setRefTarget(null)}
        footer={null}
      >
        {refTarget &&
          (refTarget.references.length === 0 ? (
            <Empty description="暂无项目引用，可安全删除" />
          ) : (
            <Space direction="vertical" style={{ width: '100%' }}>
              {refTarget.references.map((item) => (
                <Tag key={`${item.kind}-${item.id}`} color="blue">
                  {item.kind}: {item.name} {item.detail ? `(${item.detail})` : ''}
                </Tag>
              ))}
            </Space>
          ))}
      </Modal>

      <Drawer
        title={reposDrawerProvider ? `仓库索引预览：${reposDrawerProvider.name}` : '仓库列表'}
        open={!!reposDrawerProvider}
        width={680}
        onClose={() => setReposDrawerProvider(null)}
      >
        <Input.Search
          allowClear
          placeholder="筛选仓库（owner/repo）"
          style={{ marginBottom: 12 }}
          onSearch={setRepoSearch}
        />
        <Table
          size="small"
          loading={loadingRepos}
          rowKey="full_name"
          dataSource={repoList || []}
          pagination={{ pageSize: 15 }}
          columns={[
            { title: '仓库', dataIndex: 'full_name', key: 'full_name' },
            { title: '默认分支', dataIndex: 'default_branch', key: 'default_branch', width: 100 },
            { title: 'Clone URL', dataIndex: 'clone_url', key: 'clone_url' },
          ]}
        />
      </Drawer>
    </Space>
  );
};

export default GitProviders;
