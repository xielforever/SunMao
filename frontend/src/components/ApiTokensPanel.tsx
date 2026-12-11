import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
  Alert,
  Button,
  Card,
  Form,
  Input,
  Modal,
  Popconfirm,
  Select,
  Space,
  Table,
  Tag,
  Typography,
  message,
} from 'antd';
import { KeyOutlined, PlusOutlined } from '@ant-design/icons';
import dayjs from 'dayjs';
import { listApiTokens, createApiToken, revokeApiToken } from '../api/tokens';
import { tintStyle, palette, tokens } from '../theme';
import type { ApiToken } from '../types';

const SCOPE_OPTIONS = [
  {
    label: '全继承 / 通配',
    options: [{ value: '*', label: '*（继承当前用户全部权限）' }],
  },
  {
    label: '项目权限（CI 自动化常用）',
    options: [
      { value: 'project.read', label: 'project.read（查看项目与构建）' },
      { value: 'build.trigger', label: 'build.trigger（触发构建）' },
      { value: 'build.cancel', label: 'build.cancel（取消构建）' },
      { value: 'build.approve', label: 'build.approve（审批构建）' },
      { value: 'pipeline.manage', label: 'pipeline.manage（管理流水线）' },
      { value: 'project.configure', label: 'project.configure（配置项目/调度）' },
      { value: 'project.delete', label: 'project.delete（删除项目）' },
    ],
  },
  {
    label: '全局权限',
    options: [
      { value: 'overall.read', label: 'overall.read（只读总览）' },
      { value: 'project.read_all', label: 'project.read_all（查看全部项目）' },
      { value: 'project.create', label: 'project.create（创建项目）' },
      { value: 'project.manage_all', label: 'project.manage_all（管理全部项目）' },
      { value: 'credential.read', label: 'credential.read（查看凭证）' },
      { value: 'credential.manage', label: 'credential.manage（管理凭证）' },
      { value: 'cluster.read', label: 'cluster.read（查看容器集群）' },
      { value: 'cluster.manage', label: 'cluster.manage（管理容器集群）' },
      { value: 'host.read', label: 'host.read（查看主机与主机组）' },
      { value: 'host.manage', label: 'host.manage（管理主机与主机组）' },
      { value: 'registry.read', label: 'registry.read（查看制品与镜像仓库）' },
      { value: 'registry.manage', label: 'registry.manage（管理制品与镜像仓库）' },
      { value: 'git_provider.read', label: 'git_provider.read（查看代码托管源）' },
      { value: 'git_provider.manage', label: 'git_provider.manage（管理代码托管源）' },
      { value: 'toolchain.read', label: 'toolchain.read（查看工具链基线）' },
      { value: 'toolchain.manage', label: 'toolchain.manage（管理工具链基线）' },
      { value: 'template.read', label: 'template.read（查看模板）' },
      { value: 'template.manage', label: 'template.manage（管理模板）' },
      { value: 'audit.read', label: 'audit.read（查看审计日志）' },
      { value: 'user.manage', label: 'user.manage（用户管理）' },
    ],
  },
];

const EXPIRY_OPTIONS = [
  { value: 7, label: '7 天' },
  { value: 30, label: '30 天' },
  { value: 90, label: '90 天' },
  { value: 365, label: '1 年（365 天）' },
  { value: 0, label: '永不过期' },
];

const ApiTokensPanel: React.FC = () => {
  const queryClient = useQueryClient();
  const [createOpen, setCreateOpen] = useState(false);
  const [createdSecret, setCreatedSecret] = useState<string | null>(null);
  const [form] = Form.useForm();

  const { data: items, isLoading } = useQuery({
    queryKey: ['api-tokens'],
    queryFn: listApiTokens,
  });

  const createMut = useMutation({
    mutationFn: createApiToken,
    onSuccess: (res) => {
      message.success('PAT 令牌已生成，请立即复制保存');
      queryClient.invalidateQueries({ queryKey: ['api-tokens'] });
      setCreateOpen(false);
      form.resetFields();
      setCreatedSecret(res.token);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const revokeMut = useMutation({
    mutationFn: revokeApiToken,
    onSuccess: () => {
      message.success('令牌已吊销');
      queryClient.invalidateQueries({ queryKey: ['api-tokens'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const columns = [
    {
      title: '名称',
      dataIndex: 'name',
      key: 'name',
      width: 170,
      render: (v: string) => (
        <Typography.Text strong ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '前缀',
      dataIndex: 'token_prefix',
      key: 'token_prefix',
      width: 150,
      render: (v: string) => <span className="sm-mono" style={{ whiteSpace: 'nowrap' }}>{v}…</span>,
    },
    {
      title: '权限范围 (Scopes)',
      dataIndex: 'scopes',
      key: 'scopes',
      render: (scopes: string[]) =>
        !scopes || scopes.length === 0 ? (
          <Tag bordered={false} style={tintStyle('purple')}>
            全继承当前用户
          </Tag>
        ) : (
          <Space size={[4, 4]} wrap>
            {scopes.map((s) => (
              <Tag key={s} bordered={false} style={tintStyle('blue')}>
                {s}
              </Tag>
            ))}
          </Space>
        ),
    },
    {
      title: '状态',
      key: 'status',
      width: 90,
      render: (_: unknown, record: ApiToken) => {
        if (record.revoked_at) {
          return (
            <Tag bordered={false} style={tintStyle('red')}>
              已吊销
            </Tag>
          );
        }
        if (record.expires_at && dayjs(record.expires_at).isBefore(dayjs())) {
          return (
            <Tag bordered={false} style={tintStyle('orange')}>
              已过期
            </Tag>
          );
        }
        return (
          <Tag bordered={false} style={tintStyle('green')}>
            生效中
          </Tag>
        );
      },
    },
    {
      title: '最近使用',
      dataIndex: 'last_used_at',
      key: 'last_used_at',
      width: 145,
      render: (v: string | null) =>
        v ? (
          <span style={{ whiteSpace: 'nowrap' }} title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
            {dayjs(v).format('MM-DD HH:mm')}
          </span>
        ) : (
          <span style={{ color: palette.textTertiary }}>尚未使用</span>
        ),
    },
    {
      title: '过期时间',
      dataIndex: 'expires_at',
      key: 'expires_at',
      width: 145,
      render: (v: string | null) =>
        v ? (
          <span style={{ whiteSpace: 'nowrap' }} title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
            {dayjs(v).format('MM-DD HH:mm')}
          </span>
        ) : (
          <span style={{ color: palette.textTertiary }}>永不过期</span>
        ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 88,
      render: (_: unknown, record: ApiToken) =>
        record.revoked_at ? (
          <span style={{ color: palette.textTertiary }}>-</span>
        ) : (
          <Popconfirm title="吊销后使用该令牌的脚本将立即返回 401，确认吊销？" onConfirm={() => revokeMut.mutate(record.id)}>
            <Button size="small" danger loading={revokeMut.isPending}>
              吊销
            </Button>
          </Popconfirm>
        ),
    },
  ];

  return (
    <div>
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          alignItems: 'center',
          gap: 12,
          flexWrap: 'wrap',
          marginBottom: tokens.space.md,
        }}
      >
        <Typography.Text type="secondary">
          通过 <span className="sm-mono">Authorization: Bearer sm_pat_...</span> 供 CLI/外部系统调用 SunMao API；实际权限为「用户自身权限 ∩ 令牌 Scopes」。
        </Typography.Text>
        <Button
          type="primary"
          icon={<PlusOutlined />}
          onClick={() => {
            form.setFieldsValue({ expires_in_days: 90, scopes: [] });
            setCreateOpen(true);
          }}
        >
          生成 PAT
        </Button>
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          size="small"
          columns={columns}
          dataSource={items}
          loading={isLoading}
          pagination={{
            pageSize: 20,
            showSizeChanger: true,
            hideOnSinglePage: true,
            showTotal: (t) => `共 ${t} 条`,
          }}
        />
      </Card>

      <Modal
        title="生成个人访问令牌 (PAT)"
        open={createOpen}
        onCancel={() => {
          setCreateOpen(false);
          form.resetFields();
        }}
        onOk={() => form.submit()}
        confirmLoading={createMut.isPending}
      >
        <Form
          form={form}
          layout="vertical"
          onFinish={(vals: { name: string; scopes?: string[]; expires_in_days?: number }) => {
            createMut.mutate({
              name: vals.name,
              scopes: vals.scopes ?? [],
              expires_in_days: vals.expires_in_days && vals.expires_in_days > 0 ? vals.expires_in_days : null,
            });
          }}
        >
          <Form.Item name="name" label="令牌名称" rules={[{ required: true, message: '请输入令牌用途名称' }]}>
            <Input placeholder="例如：ci-trigger-bot" maxLength={128} />
          </Form.Item>
          <Form.Item
            name="scopes"
            label="权限范围 (Scopes)"
            tooltip="留空或选 * 表示继承当前用户全部权限；选择具体权限可遵循最小权限原则"
          >
            <Select
              mode="multiple"
              allowClear
              placeholder="留空继承当前用户全部权限"
              options={SCOPE_OPTIONS}
            />
          </Form.Item>
          <Form.Item name="expires_in_days" label="有效期">
            <Select options={EXPIRY_OPTIONS} />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={
          <Space>
            <KeyOutlined style={{ color: palette.primary }} />
            <span>请立即保存新生成的 PAT 令牌</span>
          </Space>
        }
        open={!!createdSecret}
        onOk={() => setCreatedSecret(null)}
        onCancel={() => setCreatedSecret(null)}
        cancelButtonProps={{ style: { display: 'none' } }}
        okText="我已复制保存"
      >
        <Alert
          type="warning"
          showIcon
          message="明文令牌仅在此弹窗展示一次，关闭后无法再次查看。"
          style={{ marginBottom: 12 }}
        />
        <Typography.Paragraph copyable={{ text: createdSecret ?? '' }} code style={{ wordBreak: 'break-all', padding: 12, background: palette.glassBg }}>
          {createdSecret}
        </Typography.Paragraph>
      </Modal>
    </div>
  );
};

export default ApiTokensPanel;
