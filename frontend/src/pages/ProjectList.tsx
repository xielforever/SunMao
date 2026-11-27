import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Modal, Form, Input, Space, message, Popconfirm, Select, Card, Typography } from 'antd';
import { ApiOutlined, PlusOutlined, EditOutlined, SearchOutlined } from '@ant-design/icons';
import { useNavigate } from 'react-router-dom';
import { getProjects, createProject, updateProject, deleteProject } from '../api/projects';
import { getCredentials } from '../api/credentials';
import { testGiteeConnection } from '../api/gitee';
import { tokens } from '../theme';
import type { Project } from '../types';
import dayjs from 'dayjs';

const ProjectList: React.FC = () => {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [modalOpen, setModalOpen] = useState(false);
  const [editTarget, setEditTarget] = useState<Project | null>(null);
  const [page, setPage] = useState(1);
  const [search, setSearch] = useState('');
  const [form] = Form.useForm();
  const [testingConnection, setTestingConnection] = useState(false);

  const { data, isLoading } = useQuery({
    queryKey: ['projects', page, search],
    queryFn: () => getProjects(page, 20, search || undefined),
  });

  // 获取凭证列表用于下拉（全部，不分页）
  const { data: creds } = useQuery({
    queryKey: ['credentials-all'],
    queryFn: () => getCredentials(1, 100),
  });

  const createMut = useMutation({
    mutationFn: createProject,
    onSuccess: () => {
      message.success('项目创建成功');
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      setModalOpen(false);
      form.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: any }) => updateProject(id, payload),
    onSuccess: () => {
      message.success('项目已更新');
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      setEditTarget(null);
      form.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteProject,
    onSuccess: () => {
      message.success('项目已删除');
      queryClient.invalidateQueries({ queryKey: ['projects'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const openEdit = (project: Project) => {
    setEditTarget(project);
    form.setFieldsValue({
      name: project.name,
      description: project.description,
      repo_url: project.repo_url,
      default_branch: project.default_branch,
      credential_id: project.credential_id || undefined,
    });
  };

  const handleSubmit = async () => {
    const values = await form.validateFields();
    if (editTarget) {
      updateMut.mutate({ id: editTarget.id, payload: values });
    } else {
      createMut.mutate(values);
    }
  };

  const columns = [
    {
      title: '名称',
      dataIndex: 'name',
      key: 'name',
      render: (name: string, record: Project) => (
        <Typography.Link onClick={() => navigate(`/projects/${record.id}`)}>{name}</Typography.Link>
      ),
    },
    { title: '描述', dataIndex: 'description', key: 'description', ellipsis: true },
    { title: '仓库', dataIndex: 'repo_url', key: 'repo_url', ellipsis: true },
    { title: '分支', dataIndex: 'default_branch', key: 'default_branch', width: 90 },
    {
      title: '创建时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 150,
      render: (v: string) => dayjs(v).format('YYYY-MM-DD HH:mm'),
    },
    {
      title: '操作',
      key: 'actions',
      width: 180,
      render: (_: unknown, record: Project) => (
        <Space>
          <Button size="small" onClick={() => navigate(`/projects/${record.id}`)}>
            管道
          </Button>
          <Button size="small" icon={<EditOutlined />} onClick={() => openEdit(record)}>
            编辑
          </Button>
          <Popconfirm title="确认删除该项目？" onConfirm={() => deleteMut.mutate(record.id)}>
            <Button size="small" danger>
              删除
            </Button>
          </Popconfirm>
        </Space>
      ),
    },
  ];

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: tokens.space.md }}>
        <Space>
          <h2 className="sm-page-title" style={{ margin: 0 }}>项目列表</h2>
          <Input
            placeholder="搜索项目..."
            prefix={<SearchOutlined />}
            allowClear
            style={{ width: 240 }}
            value={search}
            onChange={(e) => { setSearch(e.target.value); setPage(1); }}
          />
        </Space>
        <Button type="primary" icon={<PlusOutlined />} onClick={() => { setEditTarget(null); form.resetFields(); setModalOpen(true); }}>
          新建项目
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
        title={editTarget ? '编辑项目' : '新建项目'}
        open={modalOpen || !!editTarget}
        onCancel={() => { setModalOpen(false); setEditTarget(null); form.resetFields(); }}
        onOk={handleSubmit}
        confirmLoading={createMut.isPending || updateMut.isPending}
      >
        <Form form={form} layout="vertical">
          <Form.Item name="name" label="项目名称" rules={[{ required: true }]}>
            <Input placeholder="my-project" />
          </Form.Item>
          <Form.Item name="repo_url" label="仓库地址" rules={[{ required: true }]}>
            <Input placeholder="https://github.com/owner/repo.git 或 https://gitee.com/owner/repo.git" />
          </Form.Item>
          <Form.Item name="default_branch" label="默认分支" initialValue="master">
            <Input />
          </Form.Item>
          <Form.Item name="credential_id" label="关联凭证">
            <Select
              allowClear
              placeholder="选择关联的凭证（可选）"
              options={(creds?.items ?? []).map((c) => ({
                value: c.id,
                label: c.account_url ? `${c.name} (${c.cred_type}) - ${c.account_url}` : `${c.name} (${c.cred_type})`,
              }))}
            />
          </Form.Item>
          <Button
            icon={<ApiOutlined />}
            loading={testingConnection}
            onClick={async () => {
              const repoUrl = form.getFieldValue('repo_url');
              const credentialId = form.getFieldValue('credential_id');
              if (!repoUrl || !/github\.com|gitee\.com/i.test(String(repoUrl))) {
                message.error('请填写 GitHub 或 Gitee 仓库地址');
                return;
              }
              if (!credentialId) {
                message.error('请选择 GitHub 或 Gitee 凭证');
                return;
              }
              setTestingConnection(true);
              try {
                const result = await testGiteeConnection({
                  credential_id: credentialId,
                  repo_url: repoUrl,
                });
                if (result.ok) message.success(result.message);
                else message.error(result.message);
              } catch (e: unknown) {
                message.error(e instanceof Error ? e.message : '连接测试失败');
              } finally {
                setTestingConnection(false);
              }
            }}
          >
            测试连接
          </Button>
          <Form.Item name="description" label="描述">
            <Input.TextArea rows={2} />
          </Form.Item>
        </Form>
      </Modal>
    </div>
  );
};

export default ProjectList;
