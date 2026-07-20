import React from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Space, message, Popconfirm, Descriptions, Card } from 'antd';
import { PlayCircleOutlined, PlusOutlined } from '@ant-design/icons';
import { getProject } from '../api/projects';
import { getPipelines, triggerBuild, deletePipeline } from '../api/pipelines';
import type { Pipeline } from '../types';
import dayjs from 'dayjs';

const PipelineDetail: React.FC = () => {
  const { projectId } = useParams<{ projectId: string }>();
  const navigate = useNavigate();
  const queryClient = useQueryClient();

  const { data: project } = useQuery({
    queryKey: ['project', projectId],
    queryFn: () => getProject(projectId!),
    enabled: !!projectId,
  });

  const { data: pipelinesData, isLoading } = useQuery({
    queryKey: ['pipelines', projectId],
    queryFn: () => getPipelines(projectId!),
    enabled: !!projectId,
  });

  const triggerMut = useMutation({
    mutationFn: (pipelineId: string) => triggerBuild(pipelineId),
    onSuccess: (data) => {
      message.success(`构建 #${data.number} 已触发`);
      navigate(`/builds/${data.id}`);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deletePipeline,
    onSuccess: () => {
      message.success('管道已删除');
      queryClient.invalidateQueries({ queryKey: ['pipelines', projectId] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const columns = [
    {
      title: '名称',
      dataIndex: 'name',
      key: 'name',
      render: (name: string, record: Pipeline) => (
        <a onClick={() => navigate(`/pipelines/${record.id}/edit`)}>{name}</a>
      ),
    },
    { title: '版本', dataIndex: 'version', key: 'version', width: 80 },
    {
      title: '步骤数',
      key: 'steps',
      width: 80,
      render: (_: unknown, record: Pipeline) => record.definition?.steps?.length ?? 0,
    },
    {
      title: '更新时间',
      dataIndex: 'updated_at',
      key: 'updated_at',
      render: (v: string) => dayjs(v).format('YYYY-MM-DD HH:mm'),
    },
    {
      title: '操作',
      key: 'actions',
      render: (_: unknown, record: Pipeline) => (
        <Space>
          <Button
            size="small"
            type="primary"
            icon={<PlayCircleOutlined />}
            onClick={() => triggerMut.mutate(record.id)}
            loading={triggerMut.isPending}
          >
            触发构建
          </Button>
          <Button size="small" onClick={() => navigate(`/pipelines/${record.id}/builds`)}>
            历史
          </Button>
          <Button size="small" onClick={() => navigate(`/pipelines/${record.id}/edit`)}>
            编辑
          </Button>
          <Popconfirm title="确认删除该管道？" onConfirm={() => deleteMut.mutate(record.id)}>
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
      {project && (
        <Card size="small" style={{ marginBottom: 16 }}>
          <Descriptions column={3} size="small">
            <Descriptions.Item label="项目">{project.name}</Descriptions.Item>
            <Descriptions.Item label="仓库">{project.repo_url}</Descriptions.Item>
            <Descriptions.Item label="分支">{project.default_branch}</Descriptions.Item>
          </Descriptions>
        </Card>
      )}

      <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 16 }}>
        <h2 style={{ margin: 0 }}>管道列表</h2>
        <Button
          type="primary"
          icon={<PlusOutlined />}
          onClick={() => navigate(`/projects/${projectId}/pipelines/new`)}
        >
          新建管道
        </Button>
      </div>

      <Table
        rowKey="id"
        columns={columns}
        dataSource={pipelinesData?.items}
        loading={isLoading}
        pagination={false}
      />
    </div>
  );
};

export default PipelineDetail;
