import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Modal, Form, Input, Select, message, Popconfirm, Tag } from 'antd';
import { PlusOutlined } from '@ant-design/icons';
import client from '../api/client';
import type { Credential } from '../types';
import dayjs from 'dayjs';

async function getCredentials(): Promise<Credential[]> {
  const { data } = await client.get('/credentials');
  return data.items ?? data;
}

async function createCredential(payload: {
  name: string;
  cred_type: string;
  data: Record<string, string>;
}): Promise<Credential> {
  const { data } = await client.post('/credentials', payload);
  return data;
}

async function deleteCredential(id: string): Promise<void> {
  await client.delete(`/credentials/${id}`);
}

const credTypeLabels: Record<string, string> = {
  gitee_token: 'Gitee Token',
  swr_auth: 'SWR 认证',
  kubeconfig: 'Kubeconfig',
};

const Settings: React.FC = () => {
  const queryClient = useQueryClient();
  const [modalOpen, setModalOpen] = useState(false);
  const [credType, setCredType] = useState('swr_auth');
  const [form] = Form.useForm();

  const { data: credentials, isLoading } = useQuery({
    queryKey: ['credentials'],
    queryFn: getCredentials,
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
      render: (t: string) => <Tag>{credTypeLabels[t] || t}</Tag>,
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
    createMut.mutate({ name, cred_type, data: rest });
  };

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 16 }}>
        <h2 style={{ margin: 0 }}>凭证管理</h2>
        <Button type="primary" icon={<PlusOutlined />} onClick={() => setModalOpen(true)}>
          新建凭证
        </Button>
      </div>

      <Table
        rowKey="id"
        columns={columns}
        dataSource={credentials}
        loading={isLoading}
        pagination={false}
      />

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
                <Input placeholder="swr.cn-north-4.myhuaweicloud.com" />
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
        </Form>
      </Modal>
    </div>
  );
};

export default Settings;
