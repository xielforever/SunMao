import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Modal, Form, Input, Select, message, Popconfirm, Tag, Card, Space, Typography } from 'antd';
import { ApiOutlined, PlusOutlined } from '@ant-design/icons';
import { getCredentials, createCredential, deleteCredential } from '../api/credentials';
import { testGiteeConnection } from '../api/gitee';
import { getExecutionEnvironments, createExecutionEnvironment, deleteExecutionEnvironment } from '../api/environments';
import type { Credential, ExecutionEnvironment } from '../types';
import { palette, tintStyle, tokens, type ToneName } from '../theme';
import dayjs from 'dayjs';

const credTypeLabels: Record<string, string> = {
  github_token: 'GitHub Token',
  gitee_token: 'Gitee Token',
  swr_auth: 'SWR 认证',
  kubeconfig: 'Kubeconfig',
  ssh_key: 'SSH 密钥',
};

const credTypeTones: Record<string, ToneName> = {
  github_token: 'gray',
  gitee_token: 'orange',
  swr_auth: 'blue',
  kubeconfig: 'purple',
  ssh_key: 'teal',
};

const Settings: React.FC = () => {
  const queryClient = useQueryClient();
  const [modalOpen, setModalOpen] = useState(false);
  const [credType, setCredType] = useState('swr_auth');
  const [page, setPage] = useState(1);
  const [form] = Form.useForm();
  const [testingIds, setTestingIds] = useState<Record<string, boolean>>({});
  const [testingDraft, setTestingDraft] = useState(false);

  const [envOpen, setEnvOpen] = useState(false);
  const [envForm] = Form.useForm();
  const [envKind, setEnvKind] = useState<'local_docker' | 'remote_docker'>('local_docker');

  const { data, isLoading } = useQuery({
    queryKey: ['credentials', page],
    queryFn: () => getCredentials(page),
  });

  const createMut = useMutation({
    mutationFn: createCredential,
    onSuccess: () => {
      message.success('凭证创建成功');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      setModalOpen(false);
      form.resetFields();
      setCredType('swr_auth');
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteCredential,
    onSuccess: () => {
      message.success('凭证已删除');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const { data: environments, isLoading: envLoading } = useQuery({
    queryKey: ['execution-environments'],
    queryFn: getExecutionEnvironments,
  });

  const createEnvMut = useMutation({
    mutationFn: createExecutionEnvironment,
    onSuccess: () => {
      message.success('执行环境已登记');
      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
      setEnvOpen(false);
      envForm.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteEnvMut = useMutation({
    mutationFn: deleteExecutionEnvironment,
    onSuccess: () => {
      message.success('执行环境已删除');
      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const columns = [
    { title: '名称', dataIndex: 'name', key: 'name', width: 180, ellipsis: true },
    {
      title: '仓库地址',
      dataIndex: 'account_url',
      key: 'account_url',
      ellipsis: true,
      render: (url: string | null) => {
        if (!url) {
          return <span style={{ color: palette.textTertiary }}>-</span>;
        }
        if (/^https?:\/\//i.test(url)) {
          return (
            <Typography.Link href={url} target="_blank" rel="noopener noreferrer" title={url}>
              {url}
            </Typography.Link>
          );
        }
        return <span title={url}>{url}</span>;
      },
    },
    {
      title: '类型',
      dataIndex: 'cred_type',
      key: 'cred_type',
      width: 140,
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
      width: 180,
      render: (v: string) => <span style={{ whiteSpace: 'nowrap' }}>{dayjs(v).format('YYYY-MM-DD HH:mm')}</span>,
    },
    {
      title: '操作',
      key: 'actions',
      width: 200,
      render: (_: unknown, record: Credential) => (
        <Space>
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
          <Popconfirm title="确认删除该凭证？" onConfirm={() => deleteMut.mutate(record.id)}>
            <Button size="small" danger>
              删除
            </Button>
          </Popconfirm>
        </Space>
      ),
    },
  ];

  const handleFinish = (values: Record<string, string>) => {
    const { name, cred_type, ...rest } = values;
    createMut.mutate({ name, cred_type, data: rest as Record<string, unknown> });
  };

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: tokens.space.md }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>凭证管理</h2>
        <Button type="primary" icon={<PlusOutlined />} onClick={() => setModalOpen(true)}>
          新建凭证
        </Button>
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          scroll={{ x: 920 }}
          columns={columns}
          dataSource={data?.items}
          loading={isLoading}
          pagination={{
            current: page,
            pageSize: 20,
            total: data?.total ?? 0,
            onChange: (p) => setPage(p),
            showTotal: (t) => `共 ${t} 条`,
          }}
        />
      </Card>

      <Modal
        title="新建凭证"
        open={modalOpen}
        onCancel={() => {
          setModalOpen(false);
          form.resetFields();
          setCredType('swr_auth');
        }}
        onOk={() => form.submit()}
        confirmLoading={createMut.isPending}
      >
        <Form form={form} layout="vertical" onFinish={handleFinish}>
          <Form.Item name="name" label="凭证名称" rules={[{ required: true }]}>
            <Input
              placeholder={
                credType === 'github_token'
                  ? 'github-token'
                  : credType === 'gitee_token'
                    ? 'gitee-token'
                    : 'swr-auth'
              }
            />
          </Form.Item>
          <Form.Item name="cred_type" label="类型" initialValue="swr_auth" rules={[{ required: true }]}>
            <Select
              onChange={(v) => setCredType(v)}
              options={Object.entries(credTypeLabels).map(([k, v]) => ({ value: k, label: v }))}
            />
          </Form.Item>

          {credType === 'swr_auth' && (
            <>
              <Form.Item name="registry" label="Registry" rules={[{ required: true }]}>
                <Input placeholder="swr.cn-east-2.myhuaweicloud.com" />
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
              <Input.TextArea rows={6} />
            </Form.Item>
          )}

          {credType === 'ssh_key' && (
            <>
              <Form.Item name="private_key" label="SSH 私钥" rules={[{ required: true }]}>
                <Input.TextArea rows={6} placeholder="-----BEGIN OPENSSH PRIVATE KEY-----" />
              </Form.Item>
              <Form.Item name="passphrase" label="私钥口令（可选）">
                <Input.Password />
              </Form.Item>
            </>
          )}
        </Form>
      </Modal>

      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', margin: `${tokens.space.lg}px 0 ${tokens.space.md}px` }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>执行环境</h2>
        <Button type="primary" icon={<PlusOutlined />} onClick={() => setEnvOpen(true)}>
          登记环境
        </Button>
      </div>
      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          scroll={{ x: 'max-content' }}
          loading={envLoading}
          dataSource={environments}
          pagination={false}
          columns={[
            { title: '名称', dataIndex: 'name', key: 'name' },
            {
              title: '种类',
              dataIndex: 'kind',
              key: 'kind',
              render: (kind: string) => kind === 'remote_docker' ? '远程 Docker' : '本地 Docker',
            },
            { title: 'DOCKER_HOST', dataIndex: 'docker_host', key: 'docker_host', render: (v: string | null) => v || '本机' },
            {
              title: '默认',
              dataIndex: 'is_default',
              key: 'is_default',
              render: (v: boolean) => v ? '是' : '',
            },
            {
              title: '操作',
              key: 'actions',
              render: (_: unknown, record: ExecutionEnvironment) => (
                <Popconfirm title="确认删除该执行环境？" onConfirm={() => deleteEnvMut.mutate(record.id)}>
                  <Button size="small" danger>删除</Button>
                </Popconfirm>
              ),
            },
          ]}
        />
      </Card>
      <Modal
        title="登记 Docker 执行环境"
        open={envOpen}
        onCancel={() => setEnvOpen(false)}
        onOk={() => envForm.submit()}
        confirmLoading={createEnvMut.isPending}
      >
        <Form
          form={envForm}
          layout="vertical"
          onFinish={(values: { name: string; kind: 'local_docker' | 'remote_docker'; docker_host?: string; is_default?: boolean }) => {
            createEnvMut.mutate({
              name: values.name,
              kind: values.kind,
              docker_host: values.docker_host,
              is_default: values.is_default,
            });
          }}
        >
          <Form.Item name="name" label="名称" rules={[{ required: true }]}>
            <Input placeholder="edge" />
          </Form.Item>
          <Form.Item name="kind" label="种类" initialValue="local_docker" rules={[{ required: true }]}>
            <Select
              onChange={(value) => setEnvKind(value)}
              options={[
                { value: 'local_docker', label: '本地 Docker' },
                { value: 'remote_docker', label: '远程 Docker' },
              ]}
            />
          </Form.Item>
          {envKind === 'remote_docker' && (
            <Form.Item name="docker_host" label="DOCKER_HOST" rules={[{ required: true }]}>
              <Input placeholder="tcp://10.0.0.8:2376" />
            </Form.Item>
          )}
          <Form.Item name="is_default" label="作为 Docker 档的默认项" initialValue={false}>
            <Select options={[{ value: true, label: '是' }, { value: false, label: '否' }]} />
          </Form.Item>
        </Form>
      </Modal>
    </div>
  );
};

export default Settings;
