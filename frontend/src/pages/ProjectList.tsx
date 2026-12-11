import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Input, Space, message, Modal, Dropdown, Card, Tooltip, Typography } from 'antd';
import { PlusOutlined, EditOutlined, SearchOutlined, MoreOutlined } from '@ant-design/icons';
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
  const [pageSize, setPageSize] = useState(20);
  const [search, setSearch] = useState('');

  const { data, isLoading } = useQuery({
    queryKey: ['projects', page, pageSize, search],
    queryFn: () => getProjects(page, pageSize, search || undefined),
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
      ellipsis: true,
      render: (name: string, record: Project) => (
        <Tooltip title={name}>
          <Link
            to={`/projects/${record.id}`}
            style={{
              display: 'block',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
              fontWeight: 500,
            }}
          >
            {name}
          </Link>
        </Tooltip>
      ),
    },
    {
      title: '描述',
      dataIndex: 'description',
      key: 'description',
      render: (v: string | null) =>
        v ? (
          <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {v}
          </Typography.Text>
        ) : (
          '-'
        ),
    },
    {
      title: '仓库',
      dataIndex: 'repo_url',
      key: 'repo_url',
      render: (v: string) => (
        <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '分支',
      dataIndex: 'default_branch',
      key: 'default_branch',
      width: 96,
      render: (v: string) => (
        <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '创建时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 150,
      render: (v: string) => (
        <span style={{ whiteSpace: 'nowrap' }} title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
          {dayjs(v).format('MM-DD HH:mm')}
        </span>
      ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 108,
      render: (_: unknown, record: Project) => (
        <Space size={4}>
          <Button size="small" onClick={() => navigate(`/projects/${record.id}`)}>
            管道
          </Button>
          <Dropdown
            trigger={['click']}
            menu={{
              items: [
                {
                  key: 'edit',
                  icon: <EditOutlined />,
                  label: '编辑',
                  onClick: () => setEditTarget(record),
                },
                {
                  key: 'delete',
                  danger: true,
                  label: '删除',
                  onClick: () =>
                    Modal.confirm({
                      title: '确认删除该项目？',
                      okText: '删除',
                      okButtonProps: { danger: true },
                      cancelText: '取消',
                      onOk: () => deleteMut.mutateAsync(record.id),
                    }),
                },
              ],
            }}
          >
            <Button size="small" icon={<MoreOutlined />} aria-label="更多操作" />
          </Dropdown>
        </Space>
      ),
    },
  ];

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap', marginBottom: tokens.space.md }}>
        <Space wrap>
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
          size="small"
          columns={columns}
          dataSource={data?.items}
          loading={isLoading}
          pagination={{
            current: page,
            pageSize,
            total: data?.total ?? 0,
            showSizeChanger: true,
            hideOnSinglePage: true,
            onChange: (p, ps) => {
              setPage(ps !== pageSize ? 1 : p);
              setPageSize(ps);
            },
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
