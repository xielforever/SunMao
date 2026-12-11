import React, { useMemo, useState } from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Alert, Button, Descriptions, Space, message, Card, Popconfirm, Modal, Input, Tag } from 'antd';
import {
  ArrowLeftOutlined,
  StopOutlined,
  ReloadOutlined,
  CheckOutlined,
  CloseOutlined,
  MinusCircleOutlined,
  CheckCircleFilled,
  CloseCircleFilled,
  SyncOutlined,
  ClockCircleOutlined,
} from '@ant-design/icons';
import { getBuild, cancelBuild, retryBuild, getBuildLogsUrl, approveBuild, rejectBuild } from '../api/builds';
import { useSSE } from '../hooks/useSSE';
import LogViewer from '../components/LogViewer';
import StatusBadge from '../components/StatusBadge';
import ApprovalCountdown from '../components/ApprovalCountdown';
import { palette, semantic, tintStyle, tokens } from '../theme';
import dayjs from 'dayjs';

const LIFECYCLE_EVENTS = new Set([
  'step_started',
  'step_finished',
  'step_skipped',
  'step_waiting',
  'build_finished',
]);

function getStepDurationSecs(step: { started_at: string | null; finished_at: string | null }): number {
  if (!step.started_at) return 0;
  const start = dayjs(step.started_at);
  const end = step.finished_at ? dayjs(step.finished_at) : dayjs();
  return Math.max(0, end.diff(start, 'second'));
}

function formatStepDuration(step: { started_at: string | null; finished_at: string | null }): string {
  if (!step.started_at) return '';
  const secs = getStepDurationSecs(step);
  if (secs >= 60) return `${Math.floor(secs / 60)}m${secs % 60}s`;
  return `${secs}s`;
}

function renderSidebarIcon(status: string) {
  switch (status) {
    case 'success':
      return <CheckCircleFilled style={{ color: semantic.green.dot, fontSize: tokens.fontSize.sm }} />;
    case 'failed':
      return <CloseCircleFilled style={{ color: semantic.red.dot, fontSize: tokens.fontSize.sm }} />;
    case 'running':
    case 'waiting':
      return <SyncOutlined spin style={{ color: semantic.blue.dot, fontSize: tokens.fontSize.sm }} />;
    case 'skipped':
      return <MinusCircleOutlined style={{ color: palette.textTertiary, fontSize: tokens.fontSize.sm }} />;
    default:
      return <ClockCircleOutlined style={{ color: palette.textTertiary, fontSize: tokens.fontSize.sm }} />;
  }
}

const BuildDetail: React.FC = () => {
  const { buildId } = useParams<{ buildId: string }>();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [approvalOpen, setApprovalOpen] = useState<false | 'approve' | 'reject'>(false);
  const [approvalComment, setApprovalComment] = useState('');
  const [focusedStep, setFocusedStep] = useState<string | null>(null);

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

  // 始终连接 SSE：运行中获取实时日志，已完成获取历史日志；生命周期事件即时刷新步骤列表
  const { lines } = useSSE(buildId ? getBuildLogsUrl(buildId) : null, {
    onEvent: (ev) => {
      if (LIFECYCLE_EVENTS.has(ev.event)) {
        queryClient.invalidateQueries({ queryKey: ['build', buildId] });
      }
    },
  });

  // 从实时/回放日志统计 while 迭代次数供左栏展示 ×N 徽标
  const iterationsByStep = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const ev of lines) {
      if (ev.event === 'log' && ev.data.step_name && ev.data.content) {
        const matches = ev.data.content.match(/── 迭代 #/g);
        if (matches && matches.length > 0) {
          counts[ev.data.step_name] = (counts[ev.data.step_name] || 0) + matches.length;
        }
      }
    }
    return counts;
  }, [lines]);

  const maxDurationSecs = useMemo(() => {
    if (!build?.steps || build.steps.length === 0) return 1;
    return Math.max(1, ...build.steps.map((s) => getStepDurationSecs(s)));
  }, [build?.steps]);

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
      setFocusedStep(null);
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

  const waitingStep = useMemo(
    () =>
      build?.status === 'waiting'
        ? build.steps?.find((s) => s.step_type === 'manual_approval' && s.status === 'waiting')
        : undefined,
    [build]
  );

  return (
    <div style={{ display: 'flex', flexDirection: 'column', flex: '1 1 0px', minHeight: 0, overflow: 'hidden' }}>
      <div style={{ display: 'flex', flexWrap: 'wrap', justifyContent: 'space-between', alignItems: 'center', gap: 12, marginBottom: tokens.space.md, flexShrink: 0 }}>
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
        <Card className="sm-glass" size="small" style={{ marginBottom: tokens.space.md, flexShrink: 0 }}>
          <Descriptions column={{ xs: 1, sm: 2, md: 3 }} size="small">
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
            <Descriptions.Item label="提交信息">
              <span title={build.commit_msg || undefined} style={{ display: 'inline-block', maxWidth: '100%', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', verticalAlign: 'bottom' }}>
                {build.commit_msg || '-'}
              </span>
            </Descriptions.Item>
          </Descriptions>
        </Card>
      )}

      {waitingStep && (
        <Alert
          type="warning"
          showIcon
          style={{ marginBottom: tokens.space.md, flexShrink: 0 }}
          message={
            <Space wrap>
              <span>当前构建在步骤「{waitingStep.step_name}」等待人工审批</span>
              <ApprovalCountdown
                deadline={
                  typeof waitingStep.metadata?.approval_deadline === 'string'
                    ? waitingStep.metadata.approval_deadline
                    : null
                }
              />
            </Space>
          }
          description={
            typeof waitingStep.metadata?.prompt === 'string' && waitingStep.metadata.prompt
              ? waitingStep.metadata.prompt
              : undefined
          }
        />
      )}

      <div className="sm-build-grid" style={{ flex: 1, minHeight: 0 }}>
        {/* 左栏：紧凑纵向步骤树与耗时占比条 */}
        <Card
          className="sm-glass"
          size="small"
          style={{ height: '100%', display: 'flex', flexDirection: 'column', minHeight: 0 }}
          styles={{ body: { flex: 1, minHeight: 0, overflow: 'auto' } }}
          title={<span className="sm-heading">步骤导航与耗时占比</span>}
          extra={
            focusedStep && (
              <Button size="small" type="link" onClick={() => setFocusedStep(null)} style={{ padding: 0 }}>
                全部
              </Button>
            )
          }
        >
          {(!build?.steps || build.steps.length === 0) ? (
            <div style={{ fontSize: tokens.fontSize.xs, color: palette.textSecondary, padding: '8px 0' }}>
              暂无步骤记录
            </div>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: tokens.space.xs }}>
              {build.steps.map((s) => {
                const isSkipped = s.status === 'skipped';
                const isFailed = s.status === 'failed';
                const isSelected = focusedStep === s.step_name;
                const durSecs = getStepDurationSecs(s);
                const durText = formatStepDuration(s);
                const iterCount = iterationsByStep[s.step_name] || 0;
                const widthPct = durSecs > 0 ? Math.max(8, Math.round((durSecs / maxDurationSecs) * 100)) : 0;

                return (
                  <button
                    key={s.id}
                    type="button"
                    onClick={() => setFocusedStep((cur) => (cur === s.step_name ? null : s.step_name))}
                    style={{
                      width: '100%',
                      textAlign: 'left',
                      padding: '8px 10px',
                      borderRadius: tokens.radiusSm,
                      border: isSelected
                        ? `1px solid ${palette.primary}`
                        : '1px solid transparent',
                      background: isSelected ? semantic.blue.bg : palette.glassBg,
                      cursor: 'pointer',
                      display: 'flex',
                      flexDirection: 'column',
                      gap: tokens.space.xs,
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: tokens.space.sm }}>
                      <span
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          gap: 6,
                          minWidth: 0,
                          fontWeight: 600,
                          fontSize: tokens.fontSize.sm,
                          color: isSkipped ? palette.textTertiary : palette.textBase,
                        }}
                      >
                        <span style={{ flexShrink: 0, display: 'inline-flex' }}>
                          {renderSidebarIcon(s.status)}
                        </span>
                        <span
                          className="sm-mono"
                          style={{
                            minWidth: 0,
                            overflow: 'hidden',
                            textOverflow: 'ellipsis',
                            whiteSpace: 'nowrap',
                          }}
                          title={s.step_name}
                        >
                          {s.step_name}
                        </span>
                      </span>

                      <span className="sm-mono" style={{ flexShrink: 0, fontSize: tokens.fontSize.xs, color: palette.textSecondary }}>
                        {isSkipped ? (
                          <Tag bordered={false} style={{ ...tintStyle('gray'), fontSize: tokens.fontSize.xs, padding: '0 6px' }}>
                            已跳过
                          </Tag>
                        ) : (
                          durText || (s.status === 'pending' ? '等待' : '')
                        )}
                      </span>
                    </div>

                    <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: tokens.space.sm, fontSize: tokens.fontSize.xs, color: palette.textSecondary }}>
                      <Space size={tokens.space.xs}>
                        <span>{s.step_type}</span>
                        {iterCount > 1 && (
                          <span
                            className="sm-mono"
                            style={{
                              padding: '0 6px',
                              borderRadius: tokens.radiusXs,
                              background: semantic.blue.bg,
                              color: semantic.blue.color,
                              fontSize: tokens.fontSize.xs,
                            }}
                          >
                            ×{iterCount}
                          </span>
                        )}
                        {typeof s.metadata?.attempts === 'number' && s.metadata.attempts > 1 && (
                          <Tag bordered={false} style={{ ...tintStyle('orange'), fontSize: tokens.fontSize.xs, padding: '0 5px', marginInlineEnd: 0 }}>
                            尝试 {s.metadata.attempts} 次
                          </Tag>
                        )}
                      </Space>
                      {widthPct > 0 && (
                        <span
                          style={{
                            width: 64,
                            height: 5,
                            borderRadius: 999,
                            background: palette.border,
                            overflow: 'hidden',
                            flexShrink: 0,
                          }}
                        >
                          <span
                            style={{
                              display: 'block',
                              height: '100%',
                              width: `${widthPct}%`,
                              borderRadius: 999,
                              background: isFailed ? palette.error : palette.primary,
                            }}
                          />
                        </span>
                      )}
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </Card>

        {/* 右栏：结构化分步折叠终端 */}
        <Card
          className="sm-glass"
          title={<span className="sm-heading">构建日志</span>}
          size="small"
          style={{ height: '100%', display: 'flex', flexDirection: 'column', minHeight: 0, overflow: 'hidden' }}
          styles={{ body: { flex: 1, minHeight: 0, overflow: 'hidden', display: 'flex', flexDirection: 'column' } }}
        >
          <LogViewer
            fill
            lines={lines}
            steps={build?.steps}
            focusedStep={focusedStep}
            onClearFocusStep={() => setFocusedStep(null)}
            buildStartedAt={build?.started_at}
            isRunning={isRunning}
            buildNumber={build?.number}
            loading={isLoading}
          />
        </Card>
      </div>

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
