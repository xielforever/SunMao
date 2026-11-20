import React, { useState } from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Button, Descriptions, Space, message, Card, Steps, Popconfirm, Tabs, Modal, Input } from 'antd';
import { ArrowLeftOutlined, StopOutlined, ReloadOutlined, CheckOutlined, CloseOutlined } from '@ant-design/icons';
import { getBuild, cancelBuild, retryBuild, getBuildLogsUrl, approveBuild, rejectBuild } from '../api/builds';
import { useSSE } from '../hooks/useSSE';
import LogViewer from '../components/LogViewer';
import StatusBadge from '../components/StatusBadge';
import { tokens } from '../theme';
import dayjs from 'dayjs';

const BuildDetail: React.FC = () => {
  const { buildId } = useParams<{ buildId: string }>();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [approvalOpen, setApprovalOpen] = useState<false | 'approve' | 'reject'>(false);
  const [approvalComment, setApprovalComment] = useState('');

  const { data: build, isLoading } = useQuery({
    queryKey: ['build', buildId],
    queryFn: () => getBuild(buildId!),
    enabled: !!buildId,
    refetchInterval: (query) => {
      const status = query.state.data?.status;
      return status === 'pending' || status === 'running' || status === 'waiting' ? 3000 : false;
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

  const approvalMut = useMutation({
    mutationFn: (args: { decision: 'approve' | 'reject'; comment?: string }) =>
      args.decision === 'approve'
        ? approveBuild(buildId!, args.comment)
        : rejectBuild(buildId!, args.comment),
    onSuccess: (_data, args) => {
      message.success(args.decision === 'approve' ? '已批准' : '已拒绝');
      setApprovalOpen(false);
      setApprovalComment('');
      queryClient.invalidateQueries({ queryKey: ['build', buildId] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const stepStatusMap: Record<string, 'wait' | 'process' | 'finish' | 'error'> = {
    pending: 'wait',
    running: 'process',
    success: 'finish',
    failed: 'error',
    cancelled: 'wait',
    waiting: 'process',
    skipped: 'wait',
  };

  const formatStepDuration = (step: { started_at: string | null; finished_at: string | null }): string => {
    if (!step.started_at) return '';
    const start = dayjs(step.started_at);
    const end = step.finished_at ? dayjs(step.finished_at) : dayjs();
    const secs = end.diff(start, 'second');
    if (secs >= 60) return `${Math.floor(secs / 60)}m${secs % 60}s`;
    return `${secs}s`;
  };

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: tokens.space.md }}>
        <Space>
          <Button icon={<ArrowLeftOutlined />} onClick={() => navigate(-1)}>
            返回
          </Button>
          <h2 className="sm-page-title" style={{ margin: 0 }}>
            构建 <span className="sm-mono">#{build?.number ?? ''}</span>
          </h2>
          {build && <StatusBadge status={build.status} />}
        </Space>
        {isRunning && (
          <Popconfirm title="确认取消该构建？" onConfirm={() => cancelMut.mutate()}>
            <Button danger icon={<StopOutlined />} loading={cancelMut.isPending}>
              取消构建
            </Button>
          </Popconfirm>
        )}
        {build?.status === 'waiting' && (
          <Space>
            <Button
              type="primary"
              icon={<CheckOutlined />}
              loading={approvalMut.isPending}
              onClick={() => { setApprovalComment(''); setApprovalOpen('approve'); }}
            >
              批准
            </Button>
            <Button
              danger
              icon={<CloseOutlined />}
              loading={approvalMut.isPending}
              onClick={() => { setApprovalComment(''); setApprovalOpen('reject'); }}
            >
              拒绝
            </Button>
          </Space>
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
        <Card className="sm-glass" size="small" style={{ marginBottom: tokens.space.md }}>
          <Descriptions column={3} size="small">
            <Descriptions.Item label="分支">{build.branch}</Descriptions.Item>
            <Descriptions.Item label="Commit">
              <span className="sm-mono">{build.commit_sha?.slice(0, 8) || '-'}</span>
            </Descriptions.Item>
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
        <Card className="sm-glass" size="small" style={{ marginBottom: tokens.space.md }}>
          <Steps
            size="small"
            items={build.steps.map((s) => ({
              title: s.step_name,
              description: (
                <span>
                  {s.step_type}
                  {s.started_at && (
                    <> · <span className="sm-mono">{dayjs(s.started_at).format('HH:mm:ss')}</span></>
                  )}
                  {formatStepDuration(s) && (
                    <> · 耗时 <span className="sm-mono">{formatStepDuration(s)}</span></>
                  )}
                </span>
              ),
              status: stepStatusMap[s.status] || 'wait',
            }))}
          />
        </Card>
      )}

      <Card className="sm-glass" title={<span className="sm-heading">构建日志</span>} size="small">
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
          buildNumber={build?.number}
          loading={isLoading}
        />
      </Card>

      <Modal
        title={approvalOpen === 'reject' ? '拒绝审批' : '批准审批'}
        open={!!approvalOpen}
        onOk={() => approvalOpen && approvalMut.mutate({ decision: approvalOpen, comment: approvalComment || undefined })}
        onCancel={() => setApprovalOpen(false)}
        confirmLoading={approvalMut.isPending}
        okText={approvalOpen === 'reject' ? '确认拒绝' : '确认批准'}
        okButtonProps={{ danger: approvalOpen === 'reject' }}
        cancelText="取消"
      >
        <Input.TextArea
          rows={3}
          placeholder="审批备注（可选）"
          value={approvalComment}
          onChange={(e) => setApprovalComment(e.target.value)}
        />
      </Modal>
    </div>
  );
};

export default BuildDetail;
