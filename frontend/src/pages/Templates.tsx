import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Space, Modal, Form, Input, message, Popconfirm, Tag, AutoComplete, Card } from 'antd';
import { PlusOutlined, DeleteOutlined, EyeOutlined } from '@ant-design/icons';
import { getTemplates, createTemplate, deleteTemplate } from '../api/templates';
import type { Template } from '../types';
import dayjs from 'dayjs';
import Editor from '@monaco-editor/react';
import * as yaml from 'js-yaml';
import { tintStyle, palette, tokens, type ToneName } from '../theme';

const CATEGORY_OPTIONS = ['general', 'build', 'deploy', 'notification', 'ssh-deploy', 'wait'];

// 分类 → 语义色调（稳定映射，未知分类回退 gray）
const categoryTones: Record<string, ToneName> = {
  general: 'gray',
  build: 'orange',
  deploy: 'green',
  notification: 'purple',
  'ssh-deploy': 'red',
  wait: 'yellow',
};

const Templates: React.FC = () => {
  const queryClient = useQueryClient();
  const [form] = Form.useForm();
  const [modalOpen, setModalOpen] = useState(false);
  const [previewId, setPreviewId] = useState<string | null>(null);
  const [yamlText, setYamlText] = useState('');

  const { data: templates, isLoading } = useQuery({
    queryKey: ['templates'],
    queryFn: getTemplates,
  });

  const createMut = useMutation({
    mutationFn: createTemplate,
    onSuccess: () => {
      message.success('模板已创建');
      setModalOpen(false);
      form.resetFields();
      setYamlText('');
      queryClient.invalidateQueries({ queryKey: ['templates'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteTemplate,
    onSuccess: () => {
      message.success('模板已删除');
      queryClient.invalidateQueries({ queryKey: ['templates'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const handleCreate = async () => {
    const values = await form.validateFields();
    let definition: Record<string, unknown>;
    try {
      definition = yaml.load(yamlText) as Record<string, unknown>;
    } catch (e: any) {
      message.error(`YAML 格式错误: ${e.message}`);
      return;
    }
    createMut.mutate({
      name: values.name,
      description: values.description || '',
      definition,
      category: values.category || 'general',
    });
  };

  const previewTemplate = templates?.find(t => t.id === previewId);

  const columns = [
    { title: '名称', dataIndex: 'name', key: 'name', width: 160 },
    {
      title: '分类',
      dataIndex: 'category',
      key: 'category',
      width: 100,
      render: (v: string) => <Tag bordered={false} style={tintStyle(categoryTones[v] || 'gray')}>{v}</Tag>,
    },
    { title: '描述', dataIndex: 'description', key: 'description', ellipsis: true },
    {
      title: '创建时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 160,
      render: (v: string) => dayjs(v).format('YYYY-MM-DD HH:mm'),
    },
    {
      title: '操作',
      key: 'actions',
      width: 120,
      render: (_: unknown, record: Template) => (
        <Space>
          <Button size="small" icon={<EyeOutlined />} onClick={() => setPreviewId(record.id)}>
            预览
          </Button>
          <Popconfirm title="确认删除此模板？" onConfirm={() => deleteMut.mutate(record.id)}>
            <Button size="small" danger icon={<DeleteOutlined />} />
          </Popconfirm>
        </Space>
      ),
    },
  ];

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: tokens.space.md }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>Pipeline 模板</h2>
        <Button type="primary" icon={<PlusOutlined />} onClick={() => { form.resetFields(); setYamlText(''); setModalOpen(true); }}>
          新建模板
        </Button>
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          scroll={{ x: 'max-content' }}
          columns={columns}
          dataSource={templates}
          loading={isLoading}
          pagination={false}
        />
      </Card>

      {/* 新建模板 Modal */}
      <Modal
        title="新建模板"
        open={modalOpen}
        onOk={handleCreate}
        onCancel={() => setModalOpen(false)}
        confirmLoading={createMut.isPending}
        okText="创建"
        cancelText="取消"
        width={720}
        destroyOnClose
      >
        <Form form={form} layout="vertical">
          <Form.Item name="name" label="模板名称" rules={[{ required: true, message: '请输入名称' }]}>
            <Input placeholder="my-template" />
          </Form.Item>
          <Form.Item name="category" label="分类">
            <AutoComplete
              options={CATEGORY_OPTIONS.map(c => ({ value: c }))}
              placeholder="general"
              allowClear
            />
          </Form.Item>
          <Form.Item name="description" label="描述">
            <Input.TextArea rows={2} placeholder="模板描述" />
          </Form.Item>
          <Form.Item label="Definition (YAML)" required>
            <div style={{ border: `1px solid ${palette.glassBorder}`, borderRadius: tokens.radiusSm, overflow: 'hidden' }}>
              <Editor
                height="300px"
                language="yaml"
                theme="vs-dark"
                value={yamlText}
                onChange={(v) => setYamlText(v || '')}
                options={{ minimap: { enabled: false }, lineNumbers: 'on', wordWrap: 'on' }}
              />
            </div>
          </Form.Item>
        </Form>
      </Modal>

      {/* 预览 Modal */}
      <Modal
        title={previewTemplate?.name || '模板预览'}
        open={!!previewId}
        onCancel={() => setPreviewId(null)}
        footer={null}
        width="80%"
      >
        {previewTemplate && (
          <Editor
            height="500px"
            language="yaml"
            theme="vs-dark"
            value={yaml.dump(previewTemplate.definition as any)}
            options={{ readOnly: true, minimap: { enabled: false }, lineNumbers: 'on', wordWrap: 'on' }}
          />
        )}
      </Modal>
    </div>
  );
};

export default Templates;
