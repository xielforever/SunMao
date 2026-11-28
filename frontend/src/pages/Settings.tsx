import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Modal, Form, Input, Select, message, Popconfirm, Tag, Card, Space, Typography } from 'antd';
import { ApiOutlined, PlusOutlined } from '@ant-design/icons';
import { getCredentials, createCredential, deleteCredential } from '../api/credentials';
import { testGiteeConnection } from '../api/gitee';
import { useAuth } from '../hooks/useAuth';
import type { Credential } from '../types';
import { palette, tintStyle, tokens, type ToneName } from '../theme';
import dayjs from 'dayjs';

const credTypeLabels: Record<string, string> = {
  github_token: 'GitHub Token',
  gitee_token: 'Gitee Token',
  swr_auth: 'SWR 认证',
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
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManage = hasGlobalPerm('credential.manage');

  const [modalOpen, setModalOpen] = useState(false);
  const [credType, setCredType] = useState('swr_auth');
  const [page, setPage] = useState(1);
  const [form] = Form.useForm();
  const [testingIds, setTestingIds] = useState<Record<string, boolean>>({});
  const [testingDraft, setTestingDraft] = useState(false);

  const { data, isLoading } = useQuery({
    queryKey: ['credentials', page],
    queryFn: () => getCredentials(page),
  });

  const createMut = useMutation({
    mutationFn: createCredential,
    onSuccess: () => {
      message.success('凭证创建成功');
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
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
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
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
      width: 150,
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
    ...(canManage
      ? [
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
        ]
      : []),
  ];

  const handleFinish = (values: Record<string, string>) => {
    const { name, cred_type, ...rest } = values;
    createMut.mutate({ name, cred_type, data: rest as Record<string, unknown> });
  };

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: tokens.space.md }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>凭证管理</h2>
        {canManage && (
          <Button type="primary" icon={<PlusOutlined />} onClick={() => setModalOpen(true)}>
            新建凭证
          </Button>
        )}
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
        width={620}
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
                    : credType === 'docker_tls'
                      ? 'edge-docker-tls'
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
              <Input.TextArea rows={6} className="sm-mono" />
            </Form.Item>
          )}

          {credType === 'ssh_key' && (
            <>
              <Form.Item name="private_key" label="SSH 私钥" rules={[{ required: true }]}>
                <Input.TextArea rows={6} className="sm-mono" placeholder="-----BEGIN OPENSSH PRIVATE KEY-----" />
              </Form.Item>
              <Form.Item name="passphrase" label="私钥口令（可选）">
                <Input.Password />
              </Form.Item>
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
    </div>
  );
};

export default Settings;
