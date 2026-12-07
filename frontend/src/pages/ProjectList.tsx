import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Input, Space, message, Popconfirm, Card } from 'antd';
import { PlusOutlined, EditOutlined, SearchOutlined } from '@ant-design/icons';
import { Link, useNavigate } from 'react-router-dom';
import { getProjects, deleteProject } from '../api/projects';
import { useAuth } from '../hooks/useAuth';
import ProjectFormModal from '../components/ProjectFormModal';
import { tokens } from '../theme';
import type { Project } from '../types';
import dayjs from 'dayjs';

const ProjectList: React.FC = () => {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canCreateProject = hasGlobalPerm('project.create');
  const [modalOpen, setModalOpen] = useState(false);
  const [editTarget, setEditTarget] = useState<Project | null>(null);
  const [page, setPage] = useState(1);
  const [search, setSearch] = useState('');

  const { data, isLoading } = useQuery({
    queryKey: ['projects', page, search],
    queryFn: () => getProjects(page, 20, search || undefined),
  });

  const deleteMut = useMutation({
    mutationFn: deleteProject,
    onSuccess: () => {
      message.success('项目已删除');
      queryClient.invalidateQueries({ queryKey: ['projects'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const columns = [
    {
      title: '名称',
      dataIndex: 'name',
      key: 'name',
      width: 150,
      ellipsis: true,
      render: (name: string, record: Project) => (
        <Link to={`/projects/${record.id}`}>{name}</Link>
      ),
    },
    { title: '描述', dataIndex: 'description', key: 'description', ellipsis: { showTitle: true } },
    { title: '仓库', dataIndex: 'repo_url', key: 'repo_url', ellipsis: { showTitle: true } },
    { title: '分支', dataIndex: 'default_branch', key: 'default_branch', width: 90, ellipsis: true },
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
      width: 195,
      render: (_: unknown, record: Project) => (
        <Space size="small">
          <Button size="small" onClick={() => navigate(`/projects/${record.id}`)}>
            管道
          </Button>
          <Button size="small" icon={<EditOutlined />} onClick={() => setEditTarget(record)}>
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
        {canCreateProject && (
          <Button type="primary" icon={<PlusOutlined />} onClick={() => { setEditTarget(null); setModalOpen(true); }}>
            新建项目
          </Button>
        )}
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          scroll={{ x: 860 }}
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

      <ProjectFormModal
        open={modalOpen || !!editTarget}
        project={editTarget}
        onClose={() => {
          setModalOpen(false);
          setEditTarget(null);
        }}
      />
    </div>
  );
};

export default ProjectList;
