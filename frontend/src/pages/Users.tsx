import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
  Button,
  Card,
  Checkbox,
  Dropdown,
  Form,
  Input,
  Modal,
  Space,
  Switch,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from 'antd';
import { KeyOutlined, MoreOutlined, PlusOutlined, SearchOutlined, UserOutlined } from '@ant-design/icons';
import dayjs from 'dayjs';
import {
  createUser,
  deleteUser,
  getUsers,
  resetUserPassword,
  updateUser,
} from '../api/users';
import { useAuth } from '../hooks/useAuth';
import { palette, tintStyle, tokens } from '../theme';
import type { UserItem } from '../types';

const GLOBAL_PERMISSION_GROUPS: {
  group: string;
  items: { key: string; label: string; locked?: boolean }[];
}[] = [
  {
    group: '系统基础',
    items: [
      { key: 'overall.read', label: '基础访问', locked: true },
      { key: 'user.manage', label: '用户管理' },
      { key: 'audit.read', label: '查看审计日志' },
    ],
  },
  {
    group: '项目全局',
    items: [
      { key: 'project.create', label: '新建项目' },
      { key: 'project.read_all', label: '查看全部项目' },
      { key: 'project.manage_all', label: '管理全部项目' },
    ],
  },
  {
    group: '平台资源',
    items: [
      { key: 'credential.read', label: '查看凭证' },
      { key: 'credential.manage', label: '管理凭证' },
      { key: 'cluster.read', label: '查看容器集群' },
      { key: 'cluster.manage', label: '管理容器集群' },
      { key: 'host.read', label: '查看主机与主机组' },
      { key: 'host.manage', label: '管理主机与主机组' },
      { key: 'registry.read', label: '查看制品与镜像仓库' },
      { key: 'registry.manage', label: '管理制品与镜像仓库' },
      { key: 'git_provider.read', label: '查看代码托管源' },
      { key: 'git_provider.manage', label: '管理代码托管源' },
      { key: 'toolchain.read', label: '查看工具链基线' },
      { key: 'toolchain.manage', label: '管理工具链基线' },
      { key: 'template.read', label: '查看模板' },
      { key: 'template.manage', label: '管理模板' },
    ],
  },
];

const DEV_PRESET = [
  'overall.read',
  'project.create',
  'project.read_all',
  'credential.read',
  'cluster.read',
  'host.read',
  'registry.read',
  'git_provider.read',
  'toolchain.read',
  'template.read',
];

const VIEWER_PRESET = ['overall.read', 'project.read_all', 'template.read'];

const ALL_GLOBAL_KEYS = GLOBAL_PERMISSION_GROUPS.flatMap((g) => g.items.map((i) => i.key));

const PERM_LABEL_MAP: Record<string, string> = Object.fromEntries(
  GLOBAL_PERMISSION_GROUPS.flatMap((g) => g.items.map((i) => [i.key, i.label]))
);

const Users: React.FC = () => {
  const queryClient = useQueryClient();
  const { currentUser } = useAuth();
  const [search, setSearch] = useState('');
  const [modalOpen, setModalOpen] = useState(false);
  const [editTarget, setEditTarget] = useState<UserItem | null>(null);
  const [resetTarget, setResetTarget] = useState<UserItem | null>(null);
  const [form] = Form.useForm();
  const [resetForm] = Form.useForm();
  const isAdminWatch = Form.useWatch('is_admin', form);

  const { data: users, isLoading } = useQuery({
    queryKey: ['users', search],
    queryFn: () => getUsers(search.trim() || undefined),
  });

  const createMut = useMutation({
    mutationFn: createUser,
    onSuccess: () => {
      message.success('用户已创建');
      queryClient.invalidateQueries({ queryKey: ['users'] });
      queryClient.invalidateQueries({ queryKey: ['user-options'] });
      setModalOpen(false);
      form.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: Parameters<typeof updateUser>[1] }) =>
      updateUser(id, payload),
    onSuccess: () => {
      message.success('用户信息已更新');
      queryClient.invalidateQueries({ queryKey: ['users'] });
      queryClient.invalidateQueries({ queryKey: ['user-options'] });
      setModalOpen(false);
      setEditTarget(null);
      form.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const resetMut = useMutation({
    mutationFn: ({ id, password }: { id: string; password: string }) =>
      resetUserPassword(id, password),
    onSuccess: () => {
      message.success('密码已重置（该用户旧登录会话将立即失效）');
      setResetTarget(null);
      resetForm.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteUser,
    onSuccess: () => {
      message.success('用户已删除');
      queryClient.invalidateQueries({ queryKey: ['users'] });
      queryClient.invalidateQueries({ queryKey: ['user-options'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const openCreate = () => {
    setEditTarget(null);
    form.resetFields();
    form.setFieldsValue({
      is_admin: false,
      is_active: true,
      global_permissions: DEV_PRESET,
    });
    setModalOpen(true);
  };

  const openEdit = (user: UserItem) => {
    setEditTarget(user);
    form.resetFields();
    form.setFieldsValue({
      username: user.username,
      display_name: user.display_name,
      email: user.email,
      is_admin: user.is_admin,
      is_active: user.is_active,
      global_permissions: user.global_permissions,
    });
    setModalOpen(true);
  };

  const handleSubmit = async () => {
    const values = await form.validateFields();
    const perms: string[] = Array.from(
      new Set(['overall.read', ...(values.global_permissions || [])])
    );
    if (editTarget) {
      updateMut.mutate({
        id: editTarget.id,
        payload: {
          display_name: values.display_name || '',
          email: values.email || '',
          is_admin: !!values.is_admin,
          is_active: !!values.is_active,
          global_permissions: values.is_admin ? ALL_GLOBAL_KEYS : perms,
        },
      });
    } else {
      createMut.mutate({
        username: values.username,
        display_name: values.display_name || '',
        email: values.email || '',
        password: values.password,
        is_admin: !!values.is_admin,
        is_active: values.is_active ?? true,
        global_permissions: values.is_admin ? ALL_GLOBAL_KEYS : perms,
      });
    }
  };

  const columns = [
    {
      title: '用户',
      key: 'username',
      render: (_: unknown, r: UserItem) => {
        const display = r.display_name ? `${r.username} (${r.display_name})` : r.username;
        return (
          <Space direction="vertical" size={0} style={{ width: '100%' }}>
            <Space size={6} style={{ maxWidth: '100%' }}>
              <UserOutlined style={{ color: palette.primary, flex: 'none' }} />
              <Typography.Text strong ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
                {display}
              </Typography.Text>
            </Space>
            {r.email && (
              <Typography.Text type="secondary" ellipsis={{ tooltip: true }} style={{ fontSize: 12, maxWidth: '100%' }}>
                {r.email}
              </Typography.Text>
            )}
          </Space>
        );
      },
    },
    {
      title: '全局权限',
      key: 'permissions',
      width: 156,
      render: (_: unknown, r: UserItem) => {
        if (r.is_admin) {
          return (
            <Tag bordered={false} style={tintStyle('blue')}>
              超级管理员（全权）
            </Tag>
          );
        }
        const labels = r.global_permissions.map((k) => PERM_LABEL_MAP[k] || k).join('、');
        return (
          <Tooltip title={labels || '无'}>
            <Tag bordered={false} style={tintStyle('gray')}>
              {r.global_permissions.length} 项全局权限
            </Tag>
          </Tooltip>
        );
      },
    },
    {
      title: '状态',
      dataIndex: 'is_active',
      key: 'is_active',
      width: 82,
      render: (active: boolean) => (
        <Tag bordered={false} style={tintStyle(active ? 'green' : 'red')}>
          {active ? '启用' : '禁用'}
        </Tag>
      ),
    },
    {
      title: '最近登录',
      dataIndex: 'last_login_at',
      key: 'last_login_at',
      width: 108,
      render: (v: string | null) =>
        v ? (
          <span style={{ whiteSpace: 'nowrap' }} title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
            {dayjs(v).format('MM-DD HH:mm')}
          </span>
        ) : (
          <Typography.Text type="secondary">从未登录</Typography.Text>
        ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 112,
      render: (_: unknown, r: UserItem) => {
        const isSelf = currentUser?.id === r.id;
        return (
          <Space size={4}>
            <Button size="small" onClick={() => openEdit(r)}>
              编辑
            </Button>
            <Dropdown
              trigger={['click']}
              menu={{
                items: [
                  {
                    key: 'reset',
                    icon: <KeyOutlined />,
                    label: '重置密码',
                    onClick: () => {
                      setResetTarget(r);
                      resetForm.resetFields();
                    },
                  },
                  {
                    key: 'delete',
                    danger: true,
                    disabled: isSelf,
                    label: '删除',
                    onClick: () => {
                      if (isSelf) return;
                      Modal.confirm({
                        title: `确认删除用户「${r.username}」？`,
                        okText: '删除',
                        okButtonProps: { danger: true },
                        cancelText: '取消',
                        onOk: () => deleteMut.mutateAsync(r.id),
                      });
                    },
                  },
                ],
              }}
            >
              <Button size="small" icon={<MoreOutlined />} aria-label="更多操作" />
            </Dropdown>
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
          flexWrap: 'wrap',
          justifyContent: 'space-between',
          alignItems: 'center',
          gap: 12,
          marginBottom: tokens.space.md,
        }}
      >
        <Space wrap size="middle">
          <h2 className="sm-page-title" style={{ margin: 0 }}>
            用户管理
          </h2>
          <Input.Search
            allowClear
            placeholder="搜索用户名 / 姓名 / 邮箱"
            prefix={<SearchOutlined />}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            style={{ width: 240 }}
          />
        </Space>
        <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
          新建用户
        </Button>
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          size="small"
          loading={isLoading}
          dataSource={users}
          columns={columns}
          pagination={{
            pageSize: 20,
            showSizeChanger: true,
            hideOnSinglePage: true,
            showTotal: (t) => `共 ${t} 位用户`,
          }}
        />
      </Card>

      {/* 新建 / 编辑用户 & 全局权限矩阵 Modal */}
      <Modal
        title={editTarget ? `编辑用户：${editTarget.username}` : '新建用户'}
        open={modalOpen}
        width={780}
        onCancel={() => {
          setModalOpen(false);
          setEditTarget(null);
          form.resetFields();
        }}
        onOk={handleSubmit}
        confirmLoading={createMut.isPending || updateMut.isPending}
      >
        <Form form={form} layout="vertical">
          <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
            <Form.Item
              name="username"
              label="用户名"
              rules={[{ required: true, message: '请输入用户名' }]}
            >
              <Input disabled={!!editTarget} placeholder="alice" />
            </Form.Item>
            <Form.Item name="display_name" label="显示名称">
              <Input placeholder="张三" />
            </Form.Item>
            <Form.Item name="email" label="邮箱">
              <Input placeholder="alice@example.com" />
            </Form.Item>
            {!editTarget && (
              <Form.Item
                name="password"
                label="初始密码"
                rules={[
                  { required: true, message: '请输入初始密码' },
                  { min: 6, message: '密码至少 6 位' },
                ]}
              >
                <Input.Password placeholder="至少 6 位字符" />
              </Form.Item>
            )}
          </div>

          <Space size="large" style={{ marginBottom: 16 }}>
            <Form.Item name="is_admin" label="超级管理员" valuePropName="checked" style={{ marginBottom: 0 }}>
              <Switch checkedChildren="是" unCheckedChildren="否" />
            </Form.Item>
            <Form.Item name="is_active" label="账号启用" valuePropName="checked" style={{ marginBottom: 0 }}>
              <Switch checkedChildren="启用" unCheckedChildren="禁用" />
            </Form.Item>
          </Space>

          {!isAdminWatch && (
            <Card
              size="small"
              title="全局权限矩阵（Jenkins 风格）"
              extra={
                <Space size="small">
                  <Button
                    size="small"
                    onClick={() => form.setFieldValue('global_permissions', DEV_PRESET)}
                  >
                    常规研发预设
                  </Button>
                  <Button
                    size="small"
                    onClick={() => form.setFieldValue('global_permissions', VIEWER_PRESET)}
                  >
                    只读访客预设
                  </Button>
                  <Button
                    size="small"
                    onClick={() => form.setFieldValue('global_permissions', ALL_GLOBAL_KEYS)}
                  >
                    全选
                  </Button>
                </Space>
              }
            >
              <Form.Item name="global_permissions" style={{ marginBottom: 0 }}>
                <Checkbox.Group style={{ width: '100%' }}>
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                    {GLOBAL_PERMISSION_GROUPS.map((grp) => (
                      <div key={grp.group}>
                        <Typography.Text strong style={{ display: 'block', marginBottom: 6, fontSize: 13 }}>
                          {grp.group}
                        </Typography.Text>
                        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 12 }}>
                          {grp.items.map((item) => (
                            <Checkbox key={item.key} value={item.key} disabled={item.locked}>
                              {item.label}
                            </Checkbox>
                          ))}
                        </div>
                      </div>
                    ))}
                  </div>
                </Checkbox.Group>
              </Form.Item>
            </Card>
          )}
        </Form>
      </Modal>

      {/* 重置密码 Modal */}
      <Modal
        title={`重置密码：${resetTarget?.username ?? ''}`}
        open={!!resetTarget}
        onCancel={() => {
          setResetTarget(null);
          resetForm.resetFields();
        }}
        onOk={async () => {
          const vals = await resetForm.validateFields();
          if (resetTarget) {
            resetMut.mutate({ id: resetTarget.id, password: vals.new_password });
          }
        }}
        confirmLoading={resetMut.isPending}
      >
        <Form form={resetForm} layout="vertical">
          <Form.Item
            name="new_password"
            label="新密码"
            rules={[
              { required: true, message: '请输入新密码' },
              { min: 6, message: '密码至少 6 位' },
            ]}
          >
            <Input.Password placeholder="至少 6 位字符" />
          </Form.Item>
          <Form.Item
            name="confirm_password"
            label="确认新密码"
            dependencies={['new_password']}
            rules={[
              { required: true, message: '请再次输入新密码' },
              ({ getFieldValue }) => ({
                validator(_, value) {
                  if (!value || getFieldValue('new_password') === value) {
                    return Promise.resolve();
                  }
                  return Promise.reject(new Error('两次输入的密码不一致'));
                },
              }),
            ]}
          >
            <Input.Password />
          </Form.Item>
        </Form>
      </Modal>
    </div>
  );
};

export default Users;
