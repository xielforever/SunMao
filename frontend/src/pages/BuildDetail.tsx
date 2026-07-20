import React, { useState } from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Button, Descriptions, Space, message, Card, Steps, Popconfirm, Tabs } from 'antd';
import { ArrowLeftOutlined, StopOutlined, ReloadOutlined } from '@ant-design/icons';
import { getBuild, cancelBuild, retryBuild, getBuildLogsUrl } from '../api/builds';
import { useSSE } from '../hooks/useSSE';
import LogViewer from '../components/LogViewer';
import StatusBadge from '../components/StatusBadge';
import dayjs from 'dayjs';

const BuildDetail: React.FC = () => {
  const { buildId } = useParams<{ buildId: string }>();
  const navigate = useNavigate();
  const queryClient = useQueryClient();

  const { data: build } = useQuery({
    queryKey: ['build', buildId],
    queryFn: () => getBuild(buildId!),
    enabled: !!buildId,
    refetchInterval: (query) => {
      const status = query.state.data?.status;
      return status === 'pending' || status === 'running' ? 3000 : false;
    },
  });

  const isRunning = build?.status === 'running' || build?.status === 'pending';
  // 始终连接 SSE：运行中获取实时日志，已完成获取历史日志
  const { lines } = useSSE(buildId ? getBuildLogsUrl(buildId) : null);
  const [activeStep, setActiveStep] = useState<string>('all');

  const cancelMut = useMutation({
    mutationFn: () => cancelBuild(buildId!),
    onSuccess: () => {
      message.success('构建已取消');
      queryClient.invalidateQueries({ queryKey: ['build', buildId] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const retryMut = useMutation({
    mutationFn: () => retryBuild(buildId!),
    onSuccess: (data) => {
      message.success(`重试构建 #${data.number} 已创建`);
      navigate(`/builds/${data.id}`);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const stepStatusMap: Record<string, 'wait' | 'process' | 'finish' | 'error'> = {
    pending: 'wait',
    running: 'process',
    success: 'finish',
    failed: 'error',
    cancelled: 'wait',
  };

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 16 }}>
        <Space>
          <Button icon={<ArrowLeftOutlined />} onClick={() => navigate(-1)}>
            返回
          </Button>
          <h2 style={{ margin: 0 }}>构建 #{build?.number ?? ''}</h2>
          {build && <StatusBadge status={build.status} />}
        </Space>
        {isRunning && (
          <Popconfirm title="确认取消该构建？" onConfirm={() => cancelMut.mutate()}>
            <Button danger icon={<StopOutlined />} loading={cancelMut.isPending}>
              取消构建
            </Button>
          </Popconfirm>
        )}
        {(build?.status === 'failed' || build?.status === 'cancelled') && (
          <Button
            type="primary"
            icon={<ReloadOutlined />}
            loading={retryMut.isPending}
            onClick={() => retryMut.mutate()}
          >
            重新构建
          </Button>
        )}
      </div>

      {build && (
        <Card size="small" style={{ marginBottom: 16 }}>
          <Descriptions column={3} size="small">
            <Descriptions.Item label="分支">{build.branch}</Descriptions.Item>
            <Descriptions.Item label="Commit">{build.commit_sha?.slice(0, 8) || '-'}</Descriptions.Item>
            <Descriptions.Item label="触发方式">{build.triggered_by}</Descriptions.Item>
            <Descriptions.Item label="开始时间">
              {build.started_at ? dayjs(build.started_at).format('HH:mm:ss') : '-'}
            </Descriptions.Item>
            <Descriptions.Item label="结束时间">
              {build.finished_at ? dayjs(build.finished_at).format('HH:mm:ss') : '-'}
            </Descriptions.Item>
            <Descriptions.Item label="提交信息">{build.commit_msg || '-'}</Descriptions.Item>
          </Descriptions>
        </Card>
      )}

      {build?.steps && build.steps.length > 0 && (
        <Card size="small" style={{ marginBottom: 16 }}>
          <Steps
            size="small"
            items={build.steps.map((s) => ({
              title: s.step_name,
              description: s.step_type,
              status: stepStatusMap[s.status] || 'wait',
            }))}
          />
        </Card>
      )}

      <Card title="构建日志" size="small">
        {build?.steps && build.steps.length > 0 && (
          <Tabs
            activeKey={activeStep}
            onChange={setActiveStep}
            size="small"
            style={{ marginBottom: 8 }}
            items={[
              { key: 'all', label: '全部' },
              ...build.steps.map((s) => ({ key: s.step_name, label: s.step_name })),
            ]}
          />
        )}
        <LogViewer
          lines={activeStep === 'all' ? lines : lines.filter((l) => l.data.step_name === activeStep)}
        />
      </Card>
    </div>
  );
};

export default BuildDetail;
