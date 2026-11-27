import React from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Space, message, Popconfirm, Descriptions, Card, Modal, Form, Input, Select, Switch, Typography } from 'antd';
import { PlayCircleOutlined, PlusOutlined } from '@ant-design/icons';
import { getProject } from '../api/projects';
import { getPipelines, triggerBuild, deletePipeline } from '../api/pipelines';
import { getBranches } from '../api/gitee';
import { tokens } from '../theme';
import type { Pipeline, ParamDef } from '../types';
import dayjs from 'dayjs';

const PipelineDetail: React.FC = () => {
  const { projectId } = useParams<{ projectId: string }>();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [triggerForm] = Form.useForm();
  const [triggerTarget, setTriggerTarget] = React.useState<Pipeline | null>(null);
  const [page, setPage] = React.useState(1);

  const { data: project } = useQuery({
    queryKey: ['project', projectId],
    queryFn: () => getProject(projectId!),
    enabled: !!projectId,
  });

  const { data: pipelinesData, isLoading } = useQuery({
    queryKey: ['pipelines', projectId, page],
    queryFn: () => getPipelines(projectId!, page),
    enabled: !!projectId,
  });

  // 远端分支列表
  const { data: branches } = useQuery({
    queryKey: ['gitee-branches', project?.repo_url, project?.credential_id],
    queryFn: () => getBranches(project!.repo_url, project?.credential_id),
    enabled: !!project?.repo_url && /github\.com|gitee\.com/i.test(project.repo_url),
  });

  const triggerMut = useMutation({
    mutationFn: (args: { pipelineId: string; branch?: string; params?: Record<string, string> }) =>
      triggerBuild(args.pipelineId, { branch: args.branch, params: args.params }),
    onSuccess: (data) => {
      message.success(`构建 #${data.number} 已触发`);
      setTriggerTarget(null);
      navigate(`/builds/${data.id}`);
    },
    onError: (e: Error) => message.error(e.message),
  });

  // 点击触发：有参数声明则弹表单，否则直接弹（都会显示分支选择）
  const onTrigger = (pipeline: Pipeline) => {
    triggerForm.resetFields();
    const initial: Record<string, string> = {};
    for (const p of pipeline.definition?.params ?? []) {
      if (p.default !== undefined) initial[p.name] = p.default;
    }
    triggerForm.setFieldsValue({
      ...initial,
      branch: project?.default_branch || 'master',
    });
    setTriggerTarget(pipeline);
  };

  const submitTrigger = async () => {
    if (!triggerTarget) return;
    const values = await triggerForm.validateFields();
    const params: Record<string, string> = {};
    for (const [k, v] of Object.entries(values)) {
      if (k === 'branch') continue;
      if (v === undefined || v === null) continue;
      params[k] = typeof v === 'boolean' ? String(v) : String(v);
    }
    triggerMut.mutate({
      pipelineId: triggerTarget.id,
      branch: values.branch || project?.default_branch || 'master',
      params,
    });
  };

  const renderParamField = (p: ParamDef) => {
    const type = p.type ?? 'string';
    if (type === 'bool') {
      return (
        <Form.Item
          key={p.name}
          name={p.name}
          label={p.name}
          tooltip={p.description}
          valuePropName="checked"
          getValueFromEvent={(checked: boolean) => String(checked)}
          getValueProps={(v) => ({ checked: v === 'true' || v === true })}
        >
          <Switch />
        </Form.Item>
      );
    }
    if (type === 'choice') {
      return (
        <Form.Item
          key={p.name}
          name={p.name}
          label={p.name}
          tooltip={p.description}
          rules={p.required ? [{ required: true, message: `${p.name} 必填` }] : undefined}
        >
          <Select options={(p.options ?? []).map((o) => ({ label: o, value: o }))} allowClear={!p.required} />
        </Form.Item>
      );
    }
    return (
      <Form.Item
        key={p.name}
        name={p.name}
        label={p.name}
        tooltip={p.description}
        rules={p.required ? [{ required: true, message: `${p.name} 必填` }] : undefined}
      >
        <Input placeholder={p.default} />
      </Form.Item>
    );
  };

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
        <Typography.Link onClick={() => navigate(`/pipelines/${record.id}/edit`)}>{name}</Typography.Link>
      ),
    },
    {
      title: '版本',
      dataIndex: 'version',
      key: 'version',
      width: 60,
      render: (v: number) => <span className="sm-mono">{v}</span>,
    },
    {
      title: '步骤数',
      key: 'steps',
      width: 60,
      render: (_: unknown, record: Pipeline) => record.definition?.steps?.length ?? 0,
    },
    {
      title: '更新时间',
      dataIndex: 'updated_at',
      key: 'updated_at',
      width: 150,
      render: (v: string) => dayjs(v).format('YYYY-MM-DD HH:mm'),
    },
    {
      title: '操作',
      key: 'actions',
      width: 260,
      render: (_: unknown, record: Pipeline) => (
        <Space>
          <Button
            size="small"
            type="primary"
            icon={<PlayCircleOutlined />}
            onClick={() => onTrigger(record)}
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
        <Card size="small" className="sm-glass" style={{ marginBottom: tokens.space.md }}>
          <Descriptions column={3} size="small">
            <Descriptions.Item label="项目">{project.name}</Descriptions.Item>
            <Descriptions.Item label="仓库">{project.repo_url}</Descriptions.Item>
            <Descriptions.Item label="分支">{project.default_branch}</Descriptions.Item>
          </Descriptions>
        </Card>
      )}

      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: tokens.space.md }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>管道列表</h2>
        <Button
          type="primary"
          icon={<PlusOutlined />}
          onClick={() => navigate(`/projects/${projectId}/pipelines/new`)}
        >
          新建管道
        </Button>
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          scroll={{ x: 'max-content' }}
          columns={columns}
          dataSource={pipelinesData?.items}
          loading={isLoading}
          pagination={{
            current: page,
            pageSize: 20,
            total: pipelinesData?.total ?? 0,
            onChange: (p) => setPage(p),
            showTotal: (t) => `共 ${t} 条`,
          }}
        />
      </Card>

      {/* 触发构建 Modal — 含分支选择 */}
      <Modal
        title={`触发构建：${triggerTarget?.name ?? ''}`}
        open={!!triggerTarget}
        onOk={submitTrigger}
        onCancel={() => setTriggerTarget(null)}
        confirmLoading={triggerMut.isPending}
        okText="触发"
        cancelText="取消"
        destroyOnClose
      >
        <Form form={triggerForm} layout="vertical">
          <Form.Item
            name="branch"
            label="分支"
            rules={[{ required: true, message: '请选择分支' }]}
          >
            <Select
              showSearch
              placeholder="选择或输入分支"
              defaultActiveFirstOption={false}
              filterOption={(input, option) =>
                (option?.value as string ?? '').toLowerCase().includes(input.toLowerCase())
              }
              mode="tags"
              maxCount={1}
              options={(branches ?? []).map((b: any) => ({ value: b.name || b, label: b.name || b }))}
            />
          </Form.Item>
          {(triggerTarget?.definition?.params ?? []).map(renderParamField)}
        </Form>
      </Modal>
    </div>
  );
};

export default PipelineDetail;
