import React, { useMemo, useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
  Alert,
  Button,
  Card,
  Form,
  Input,
  Modal,
  Popconfirm,
  Radio,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from 'antd';
import { ApiOutlined, CloudServerOutlined, EditOutlined, PlusOutlined } from '@ant-design/icons';
import {
  createCredential,
  deleteCredential,
  getCredentials,
  testCredential,
  updateCredentialScope,
} from '../api/credentials';
import { getProjects } from '../api/projects';
import { useAuth } from '../hooks/useAuth';
import type { Credential } from '../types';
import { palette, tintStyle, tokens } from '../theme';
import dayjs from 'dayjs';

const REGISTRY_CRED_TYPES = new Set(['swr_auth', 'docker_registry']);

const Registries: React.FC = () => {
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManageGlobal = hasGlobalPerm('credential.manage');

  const [modalOpen, setModalOpen] = useState(false);
  const [scopeModalCred, setScopeModalCred] = useState<Credential | null>(null);
  const [createScope, setCreateScope] = useState<'global' | 'project'>(canManageGlobal ? 'global' : 'project');
  const [authMode, setAuthMode] = useState<'credentials' | 'anonymous'>('credentials');
  const [scopeFilter, setScopeFilter] = useState<'global' | 'project' | undefined>();
  const [projectFilter, setProjectFilter] = useState<string | undefined>();
  const [testingIds, setTestingIds] = useState<Record<string, boolean>>({});
  const [form] = Form.useForm();
  const [scopeForm] = Form.useForm();

  const { data: projectsData } = useQuery({
    queryKey: ['projects-options'],
    queryFn: () => getProjects(1, 100),
  });
  const projectOptions = (projectsData?.items ?? []).map((p) => ({ value: p.id, label: p.name }));
  const canCreateAny = canManageGlobal || projectOptions.length > 0;

  const { data, isLoading } = useQuery({
    queryKey: ['credentials', 'registries', scopeFilter, projectFilter],
    queryFn: () => getCredentials(1, 100, { scope: scopeFilter, project_id: projectFilter }),
  });

  const registries = useMemo(
    () => (data?.items ?? []).filter((item) => REGISTRY_CRED_TYPES.has(item.cred_type)),
    [data?.items]
  );

  const createMut = useMutation({
    mutationFn: createCredential,
    onSuccess: () => {
      message.success('镜像仓库认证已添加');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
      setModalOpen(false);
      form.resetFields();
      setAuthMode('credentials');
      setCreateScope(canManageGlobal ? 'global' : 'project');
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateScopeMut = useMutation({
    mutationFn: ({ id, scope, project_id }: { id: string; scope: 'global' | 'project'; project_id?: string | null }) =>
      updateCredentialScope(id, { scope, project_id }),
    onSuccess: () => {
      message.success('作用域已更新');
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
      message.success('镜像仓库认证已删除');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const handleTestRegistry = async (record: Credential) => {
    setTestingIds((prev) => ({ ...prev, [record.id]: true }));
    try {
      const res = await testCredential(record.id);
      if (res.ok) {
        message.success(res.message);
      } else {
        message.error(res.message);
      }
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '仓库连通测试失败');
    } finally {
      setTestingIds((prev) => {
        const next = { ...prev };
        delete next[record.id];
        return next;
      });
    }
  };

  const columns = [
    {
      title: '仓库凭证名称',
      dataIndex: 'name',
      key: 'name',
      width: 190,
      render: (name: string) => (
        <Space size={6} style={{ maxWidth: '100%' }}>
          <CloudServerOutlined style={{ color: palette.primary, flex: 'none' }} />
          <Typography.Text className="sm-mono" strong ellipsis={{ tooltip: true }} style={{ maxWidth: 145 }}>
            {name}
          </Typography.Text>
        </Space>
      ),
    },
    {
      title: '镜像仓库地址 (Registry)',
      dataIndex: 'account_url',
      key: 'account_url',
      render: (url: string | null) =>
        url ? (
          <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {url}
          </Typography.Text>
        ) : (
          <span style={{ color: palette.textTertiary }}>-</span>
        ),
    },
    {
      title: '作用域',
      dataIndex: 'scope',
      key: 'scope',
      width: 165,
      render: (scope: string | undefined, record: Credential) =>
        scope === 'project' ? (
          <Tag bordered={false} style={tintStyle('blue')}>
            项目: {record.project_name || record.project_id?.slice(0, 8)}
          </Tag>
        ) : (
          <Tag bordered={false} style={tintStyle('purple')}>
            全局 (Global)
          </Tag>
        ),
    },
    {
      title: '认证类型',
      dataIndex: 'cred_type',
      key: 'cred_type',
      width: 155,
      render: (t: string) => (
        <Tag bordered={false} style={tintStyle('blue')}>
          {t === 'docker_registry' ? 'Docker Registry' : 'SWR / Registry 认证'}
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
      width: 235,
      render: (_: unknown, record: Credential) => {
        const canModifyThis = canManageGlobal || record.scope === 'project';
        return (
          <Space size={4}>
            <Button
              size="small"
              icon={<ApiOutlined />}
              loading={Boolean(testingIds[record.id])}
              onClick={() => handleTestRegistry(record)}
            >
              测试
            </Button>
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
              <Popconfirm title="确认删除该镜像仓库认证？" onConfirm={() => deleteMut.mutate(record.id)}>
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
            镜像仓库
          </h2>
          <Typography.Text type="secondary" style={{ fontSize: 13 }}>
            集中管理 Docker Hub、GHCR、Harbor、华为云 SWR 等容器镜像仓库认证，可在「执行环境」关联继承或在流水线通过{' '}
            <code className="sm-mono">registry_credential</code> 引用
          </Typography.Text>
        </div>
        {canCreateAny && (
          <Button
            type="primary"
            icon={<PlusOutlined />}
            onClick={() => {
              const defaultScope = canManageGlobal ? 'global' : 'project';
              setCreateScope(defaultScope);
              setAuthMode('credentials');
              form.resetFields();
              form.setFieldsValue({ scope: defaultScope, auth_mode: 'credentials', tls_verify: true });
              setModalOpen(true);
            }}
          >
            新增镜像仓库
          </Button>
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
          dataSource={registries}
          loading={isLoading}
          locale={{ emptyText: '暂未配置镜像仓库，点击右上角「新增镜像仓库」添加' }}
          pagination={{
            pageSize: 20,
            showSizeChanger: true,
            hideOnSinglePage: true,
            showTotal: (t) => `共 ${t} 个镜像仓库`,
          }}
        />
      </Card>

      <Modal
        title="新增镜像仓库认证"
        open={modalOpen}
        width={600}
        onCancel={() => {
          setModalOpen(false);
          form.resetFields();
        }}
        onOk={() => form.submit()}
        confirmLoading={createMut.isPending}
      >
        <Alert
          type="info"
          showIcon
          style={{ marginBottom: 16 }}
          message="密码/密钥将由服务端使用 AES-256-GCM 加密存储；全局镜像仓可直接绑定到执行环境供流水线自动继承。"
        />
        <Form
          form={form}
          layout="vertical"
          onFinish={(values: {
            name: string;
            scope: 'global' | 'project';
            project_id?: string;
            registry: string;
            repo_prefix?: string;
            auth_mode?: 'credentials' | 'anonymous';
            username?: string;
            password?: string;
            tls_verify?: boolean;
            ca_cert?: string;
          }) => {
            const targetScope = values.scope || createScope;
            const mode = values.auth_mode || authMode;
            const data: Record<string, unknown> = {
              registry: values.registry.trim(),
              auth_mode: mode,
              tls_verify: values.tls_verify !== false,
            };
            if (values.repo_prefix?.trim()) {
              data.repo_prefix = values.repo_prefix.trim();
            }
            if (mode === 'credentials') {
              data.username = (values.username || '').trim();
              data.password = values.password || '';
            }
            if (values.ca_cert?.trim()) {
              data.ca_cert = values.ca_cert.trim();
            }
            createMut.mutate({
              name: values.name.trim(),
              cred_type: 'swr_auth',
              scope: targetScope,
              project_id: targetScope === 'project' ? values.project_id : undefined,
              data,
            });
          }}
        >
          <Form.Item
            name="name"
            label="仓库凭证名称"
            rules={[{ required: true, message: '请输入仓库凭证名称' }]}
            extra="在流水线 YAML 中通过 registry_credential 引用，或在执行环境中绑定"
          >
            <Input placeholder="例如 ghcr-prod / harbor-internal / swr-cn-east" />
          </Form.Item>
          <Form.Item name="scope" label="作用域" initialValue={createScope} rules={[{ required: true }]}>
            <Radio.Group
              onChange={(e) => {
                setCreateScope(e.target.value);
                if (e.target.value === 'global') {
                  form.setFieldValue('project_id', undefined);
                }
              }}
            >
              <Radio value="global" disabled={!canManageGlobal}>
                全局共享（可绑定到执行环境）
              </Radio>
              <Radio value="project">项目私有（仅该项目流水线可用）</Radio>
            </Radio.Group>
          </Form.Item>
          {createScope === 'project' && (
            <Form.Item name="project_id" label="归属项目" rules={[{ required: true, message: '请选择归属项目' }]}>
              <Select showSearch optionFilterProp="label" placeholder="选择绑定项目" options={projectOptions} />
            </Form.Item>
          )}
          <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
            <Form.Item
              name="registry"
              label="Registry 地址"
              rules={[{ required: true, message: '请输入镜像仓库域名' }]}
            >
              <Input className="sm-mono" placeholder="ghcr.io / harbor.example.com:8443" />
            </Form.Item>
            <Form.Item name="repo_prefix" label="命名空间前缀（可选）">
              <Input className="sm-mono" placeholder="如 team-a（用于同域名多仓区分）" />
            </Form.Item>
          </div>
          <Form.Item name="auth_mode" label="认证模式" initialValue="credentials">
            <Radio.Group onChange={(e) => setAuthMode(e.target.value)}>
              <Radio value="credentials">账号密码 / AK·SK</Radio>
              <Radio value="anonymous">匿名公开仓库</Radio>
            </Radio.Group>
          </Form.Item>
          {authMode === 'credentials' && (
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
              <Form.Item name="username" label="用户名 (Username / AK)" rules={[{ required: true }]}>
                <Input />
              </Form.Item>
              <Form.Item name="password" label="密码 / Token (Password / SK)" rules={[{ required: true }]}>
                <Input.Password />
              </Form.Item>
            </div>
          )}
          <Form.Item name="tls_verify" label="校验 TLS 证书" valuePropName="checked" initialValue={true}>
            <Switch checkedChildren="开启" unCheckedChildren="跳过" />
          </Form.Item>
          <Form.Item name="ca_cert" label="自定义 CA 证书 PEM（可选，私有自签仓库）">
            <Input.TextArea rows={3} className="sm-mono" placeholder="-----BEGIN CERTIFICATE-----" />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={`调整作用域：${scopeModalCred?.name ?? ''}`}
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
    </div>
  );
};

export default Registries;
