import React, { useMemo, useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
  Alert,
  Button,
  Card,
  Dropdown,
  Form,
  Input,
  Modal,
  Radio,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from 'antd';
import { ApiOutlined, CloudServerOutlined, EditOutlined, MoreOutlined, PlusOutlined } from '@ant-design/icons';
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

const Registries: React.FC = () => {
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManageGlobal = hasGlobalPerm('credential.manage');

  const [modalOpen, setModalOpen] = useState(false);
  const [scopeModalCred, setScopeModalCred] = useState<Credential | null>(null);
  const [createScope, setCreateScope] = useState<'global' | 'project'>(canManageGlobal ? 'global' : 'project');
  const [authMode, setAuthMode] = useState<'basic' | 'anonymous'>('basic');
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
    queryFn: () =>
      getCredentials(1, 100, {
        scope: scopeFilter,
        project_id: projectFilter,
        capability: 'registry_auth',
      }),
  });

  const registries = useMemo(
    () =>
      (data?.items ?? []).filter(
        (item) => item.capabilities?.includes('registry_auth') || item.cred_type === 'registry'
      ),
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
      setAuthMode('basic');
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
      ellipsis: true,
      render: (name: string) => (
        <span style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
          <CloudServerOutlined style={{ color: palette.primary, flex: 'none' }} />
          <Typography.Text
            className="sm-mono"
            strong
            ellipsis={{ tooltip: name }}
            style={{ flex: '1 1 auto', minWidth: 0 }}
          >
            {name}
          </Typography.Text>
        </span>
      ),
    },
    {
      title: '仓库地址',
      dataIndex: 'account_url',
      key: 'account_url',
      ellipsis: true,
      render: (url: string | null) =>
        url ? (
          <Typography.Text className="sm-mono sm-cell-ellipsis" ellipsis={{ tooltip: url }}>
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
      width: 132,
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
      title: '认证方式',
      dataIndex: 'plain_fields',
      key: 'auth_mode',
      width: 112,
      render: (pf: Record<string, unknown> | undefined, record: Credential) => {
        const mode = String(pf?.auth_mode || 'basic');
        return (
          <Tooltip title={record.type_label || record.cred_type}>
            <Tag bordered={false} style={tintStyle(mode === 'anonymous' ? 'gray' : 'blue')}>
              {mode === 'anonymous' ? '匿名访问' : '账号密码'}
            </Tag>
          </Tooltip>
        );
      },
    },
    {
      title: '创建时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 108,
      render: (v: string) => (
        <span style={{ whiteSpace: 'nowrap' }} title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
          {dayjs(v).format('MM-DD HH:mm')}
        </span>
      ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 112,
      render: (_: unknown, record: Credential) => {
        const canModifyThis = canManageGlobal || record.scope === 'project';
        const menuItems = [
          canManageGlobal
            ? {
                key: 'scope',
                icon: <EditOutlined />,
                label: '调整作用域',
                onClick: () => {
                  setScopeModalCred(record);
                  scopeForm.setFieldsValue({
                    scope: record.scope || 'global',
                    project_id: record.project_id || undefined,
                  });
                },
              }
            : null,
          canModifyThis
            ? {
                key: 'delete',
                danger: true,
                label: '删除',
                onClick: () =>
                  Modal.confirm({
                    title: '确认删除该镜像仓库认证？',
                    okText: '删除',
                    okButtonProps: { danger: true },
                    cancelText: '取消',
                    onOk: () => deleteMut.mutateAsync(record.id),
                  }),
              }
            : null,
        ].filter((item): item is NonNullable<typeof item> => item !== null);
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
            {menuItems.length > 0 && (
              <Dropdown menu={{ items: menuItems }} trigger={['click']}>
                <Button size="small" icon={<MoreOutlined />} aria-label="更多操作" />
              </Dropdown>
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
              setAuthMode('basic');
              form.resetFields();
              form.setFieldsValue({ scope: defaultScope, auth_mode: 'basic', tls_verify: true });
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
          size="small"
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
            auth_mode?: 'basic' | 'anonymous';
            username?: string;
            password?: string;
            tls_verify?: boolean;
          }) => {
            const targetScope = values.scope || createScope;
            const mode = values.auth_mode || authMode;
            const data: Record<string, unknown> = {
              registry: values.registry.trim(),
              auth_mode: mode,
              tls_verify: values.tls_verify !== false,
            };
            if (mode === 'basic') {
              data.username = (values.username || '').trim();
              data.password = values.password || '';
            }
            createMut.mutate({
              name: values.name.trim(),
              cred_type: 'registry',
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
          <Form.Item
            name="registry"
            label="Registry 地址"
            rules={[{ required: true, message: '请输入镜像仓库域名' }]}
          >
            <Input className="sm-mono" placeholder="ghcr.io / harbor.example.com:8443" />
          </Form.Item>
          <Form.Item name="auth_mode" label="认证模式" initialValue="basic">
            <Radio.Group onChange={(e) => setAuthMode(e.target.value)}>
              <Radio value="basic">账号密码 / Token</Radio>
              <Radio value="anonymous">匿名公开仓库</Radio>
            </Radio.Group>
          </Form.Item>
          {authMode === 'basic' && (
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
