import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Modal, Form, Input, Select, message, Popconfirm, Tag, Card } from 'antd';
import { PlusOutlined } from '@ant-design/icons';
import { getCredentials, createCredential, deleteCredential } from '../api/credentials';
import type { Credential } from '../types';
import { tintStyle, tokens, type ToneName } from '../theme';
import dayjs from 'dayjs';

const credTypeLabels: Record<string, string> = {
  gitee_token: 'Gitee Token',
  swr_auth: 'SWR 认证',
  kubeconfig: 'Kubeconfig',
  ssh_key: 'SSH 密钥',
};

const credTypeTones: Record<string, ToneName> = {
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

  const columns = [
    { title: '名称', dataIndex: 'name', key: 'name' },
    {
      title: '类型',
      dataIndex: 'cred_type',
      key: 'cred_type',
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
      render: (v: string) => dayjs(v).format('YYYY-MM-DD HH:mm'),
    },
    {
      title: '操作',
      key: 'actions',
      render: (_: unknown, record: Credential) => (
        <Popconfirm title="确认删除该凭证？" onConfirm={() => deleteMut.mutate(record.id)}>
          <Button size="small" danger>
            删除
          </Button>
        </Popconfirm>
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
          scroll={{ x: 'max-content' }}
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
        onCancel={() => setModalOpen(false)}
        onOk={() => form.submit()}
        confirmLoading={createMut.isPending}
      >
        <Form form={form} layout="vertical" onFinish={handleFinish}>
          <Form.Item name="name" label="凭证名称" rules={[{ required: true }]}>
            <Input placeholder="swr-auth" />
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

          {credType === 'gitee_token' && (
            <Form.Item name="token" label="Access Token" rules={[{ required: true }]}>
              <Input.Password />
            </Form.Item>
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
    </div>
  );
};

export default Settings;
