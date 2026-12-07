import React, { useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
  Button,
  Card,
  Form,
  Input,
  Modal,
  Popconfirm,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from 'antd';
import { ClockCircleOutlined, EditOutlined, PlayCircleOutlined, PlusOutlined } from '@ant-design/icons';
import {
  getProjectSchedules,
  createSchedule,
  updateSchedule,
  deleteSchedule,
  triggerSchedule,
} from '../api/schedules';
import type { Pipeline, PipelineSchedule } from '../types';
import { palette, tintStyle } from '../theme';
import dayjs from 'dayjs';

interface ProjectSchedulesPanelProps {
  projectId: string;
  pipelines: Pipeline[];
  canManagePipeline: boolean;
  canTriggerBuild: boolean;
}

const CRON_PRESETS = [
  { value: '0 2 * * *', label: '每天凌晨 02:00 (0 2 * * *)' },
  { value: '0 */6 * * *', label: '每 6 小时一次 (0 */6 * * *)' },
  { value: '*/30 * * * *', label: '每 30 分钟一次 (*/30 * * * *)' },
  { value: '0 9 * * 1-5', label: '工作日早 09:00 (0 9 * * 1-5)' },
];

const TIMEZONE_OPTIONS = [
  { value: 'Asia/Shanghai', label: 'Asia/Shanghai (UTC+8)' },
  { value: 'UTC', label: 'UTC' },
  { value: 'America/New_York', label: 'America/New_York' },
  { value: 'Europe/London', label: 'Europe/London' },
];

const ProjectSchedulesPanel: React.FC<ProjectSchedulesPanelProps> = ({
  projectId,
  pipelines,
  canManagePipeline,
  canTriggerBuild,
}) => {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<PipelineSchedule | null>(null);
  const [form] = Form.useForm();

  const { data: schedules, isLoading } = useQuery({
    queryKey: ['project-schedules', projectId],
    queryFn: () => getProjectSchedules(projectId),
    enabled: !!projectId,
  });

  const saveMut = useMutation({
    mutationFn: async (vals: {
      pipeline_id: string;
      name: string;
      cron_expr: string;
      timezone: string;
      branch?: string;
      enabled: boolean;
    }) => {
      if (editing) {
        return updateSchedule(editing.id, {
          name: vals.name,
          cron_expr: vals.cron_expr,
          timezone: vals.timezone,
          branch: vals.branch ?? '',
          enabled: vals.enabled,
        });
      }
      return createSchedule(vals.pipeline_id, {
        name: vals.name,
        cron_expr: vals.cron_expr,
        timezone: vals.timezone,
        branch: vals.branch ?? '',
        enabled: vals.enabled,
      });
    },
    onSuccess: () => {
      message.success(editing ? '定时调度已更新' : '定时调度已创建');
      queryClient.invalidateQueries({ queryKey: ['project-schedules', projectId] });
      setModalOpen(false);
      setEditing(null);
      form.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const toggleMut = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) =>
      updateSchedule(id, { enabled }),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['project-schedules', projectId] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteSchedule,
    onSuccess: () => {
      message.success('定时调度已删除');
      queryClient.invalidateQueries({ queryKey: ['project-schedules', projectId] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const triggerMut = useMutation({
    mutationFn: triggerSchedule,
    onSuccess: (res) => {
      message.success(`已触发构建 #${res.number}`);
      queryClient.invalidateQueries({ queryKey: ['project-schedules', projectId] });
      navigate(`/builds/${res.build_id}`);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const openCreate = () => {
    setEditing(null);
    form.resetFields();
    form.setFieldsValue({
      pipeline_id: pipelines[0]?.id,
      cron_expr: '0 2 * * *',
      timezone: 'Asia/Shanghai',
      branch: '',
      enabled: true,
    });
    setModalOpen(true);
  };

  const openEdit = (record: PipelineSchedule) => {
    setEditing(record);
    form.setFieldsValue({
      pipeline_id: record.pipeline_id,
      name: record.name,
      cron_expr: record.cron_expr,
      timezone: record.timezone,
      branch: record.branch,
      enabled: record.enabled,
    });
    setModalOpen(true);
  };

  const columns = [
    {
      title: '任务名称',
      dataIndex: 'name',
      key: 'name',
      render: (v: string) => (
        <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
          <ClockCircleOutlined style={{ color: palette.primary, flex: 'none' }} />
          <Typography.Text ellipsis={{ tooltip: true }} style={{ minWidth: 0 }}>
            {v}
          </Typography.Text>
        </div>
      ),
    },
    {
      title: '关联管道',
      dataIndex: 'pipeline_name',
      key: 'pipeline_name',
      width: 125,
      render: (name: string | null | undefined, r: PipelineSchedule) => (
        <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {name || r.pipeline_id.slice(0, 8)}
        </Typography.Text>
      ),
    },
    {
      title: 'Cron / 时区',
      key: 'cron',
      width: 155,
      render: (_: unknown, r: PipelineSchedule) => (
        <div>
          <Typography.Text code>{r.cron_expr}</Typography.Text>
          <div style={{ fontSize: 12, color: palette.textSecondary }}>{r.timezone}</div>
        </div>
      ),
    },
    {
      title: '目标分支',
      dataIndex: 'branch',
      key: 'branch',
      width: 96,
      render: (b: string) => (
        <Tag bordered={false} style={{ ...tintStyle('gray'), maxWidth: '100%', overflow: 'hidden', textOverflow: 'ellipsis' }}>
          {b || '默认分支'}
        </Tag>
      ),
    },
    {
      title: '下次执行',
      dataIndex: 'next_run_at',
      key: 'next_run_at',
      width: 125,
      render: (v: string | null) =>
        v ? <span style={{ whiteSpace: 'nowrap' }}>{dayjs(v).format('MM-DD HH:mm:ss')}</span> : '-',
    },
    {
      title: '最近执行',
      key: 'last_run',
      width: 135,
      render: (_: unknown, r: PipelineSchedule) =>
        r.last_run_at ? (
          <Space size={6}>
            <span style={{ whiteSpace: 'nowrap' }}>{dayjs(r.last_run_at).format('MM-DD HH:mm')}</span>
            {r.last_build_id && <Link to={`/builds/${r.last_build_id}`}>构建</Link>}
          </Space>
        ) : (
          '-'
        ),
    },
    {
      title: '启用',
      dataIndex: 'enabled',
      key: 'enabled',
      width: 64,
      render: (enabled: boolean, r: PipelineSchedule) => (
        <Switch
          size="small"
          checked={enabled}
          disabled={!canManagePipeline}
          onChange={(checked) => toggleMut.mutate({ id: r.id, enabled: checked })}
        />
      ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 196,
      render: (_: unknown, r: PipelineSchedule) => (
        <Space size={4}>
          {canTriggerBuild && (
            <Button
              size="small"
              icon={<PlayCircleOutlined />}
              loading={triggerMut.isPending}
              onClick={() => triggerMut.mutate(r.id)}
            >
              执行
            </Button>
          )}
          {canManagePipeline && (
            <>
              <Button size="small" icon={<EditOutlined />} onClick={() => openEdit(r)}>
                编辑
              </Button>
              <Popconfirm title="确认删除该定时调度？" onConfirm={() => deleteMut.mutate(r.id)}>
                <Button size="small" danger>
                  删除
                </Button>
              </Popconfirm>
            </>
          )}
        </Space>
      ),
    },
  ];

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap', marginBottom: 12 }}>
        <Typography.Text type="secondary">
          支持标准 5 段/6 段 Cron 与 IANA 时区，按期自动触发构建。
        </Typography.Text>
        {canManagePipeline && (
          <Button
            type="primary"
            icon={<PlusOutlined />}
            disabled={pipelines.length === 0}
            onClick={openCreate}
          >
            新建定时任务
          </Button>
        )}
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          scroll={{ x: 960 }}
          columns={columns}
          dataSource={schedules ?? []}
          loading={isLoading}
          pagination={{
            pageSize: 10,
            showSizeChanger: true,
            hideOnSinglePage: true,
            showTotal: (t) => `共 ${t} 条`,
          }}
        />
      </Card>

      <Modal
        title={editing ? '编辑定时任务' : '新建定时任务'}
        open={modalOpen}
        onCancel={() => {
          setModalOpen(false);
          setEditing(null);
        }}
        onOk={() => form.submit()}
        confirmLoading={saveMut.isPending}
      >
        <Form form={form} layout="vertical" onFinish={(vals) => saveMut.mutate(vals)}>
          <Form.Item name="pipeline_id" label="所属管道" rules={[{ required: true }]}>
            <Select
              disabled={!!editing}
              options={pipelines.map((p) => ({ value: p.id, label: p.name }))}
            />
          </Form.Item>
          <Form.Item name="name" label="任务名称" rules={[{ required: true }]}>
            <Input placeholder="nightly-build" />
          </Form.Item>
          <Form.Item
            name="cron_expr"
            label="Cron 表达式"
            rules={[{ required: true }]}
            extra={
              <Space wrap size={4} style={{ marginTop: 4 }}>
                {CRON_PRESETS.map((p) => (
                  <Tag
                    key={p.value}
                    bordered={false}
                    style={{ ...tintStyle('blue'), cursor: 'pointer' }}
                    onClick={() => form.setFieldValue('cron_expr', p.value)}
                  >
                    {p.label}
                  </Tag>
                ))}
              </Space>
            }
          >
            <Input className="sm-mono" placeholder="0 2 * * *" />
          </Form.Item>
          <Form.Item name="timezone" label="时区" rules={[{ required: true }]}>
            <Select showSearch options={TIMEZONE_OPTIONS} />
          </Form.Item>
          <Form.Item name="branch" label="目标分支（留空使用项目默认分支）">
            <Input placeholder="main" />
          </Form.Item>
          <Form.Item name="enabled" label="启用状态" valuePropName="checked">
            <Switch />
          </Form.Item>
        </Form>
      </Modal>
    </div>
  );
};

export default ProjectSchedulesPanel;
