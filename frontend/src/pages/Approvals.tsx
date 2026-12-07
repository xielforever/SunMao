import React, { useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Table, Button, Space, Modal, Input, message, Typography, Card } from 'antd';
import { CheckCircleOutlined, CloseCircleOutlined } from '@ant-design/icons';
import { getApprovals } from '../api/approvals';
import { tokens } from '../theme';
import { approveBuild, rejectBuild } from '../api/builds';
import ApprovalCountdown from '../components/ApprovalCountdown';
import dayjs from 'dayjs';

const Approvals: React.FC = () => {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const [comment, setComment] = useState('');
  const [actionTarget, setActionTarget] = useState<{ id: string; action: 'approve' | 'reject' } | null>(null);

  const { data: approvals, isLoading } = useQuery({
    queryKey: ['approvals'],
    queryFn: getApprovals,
    refetchInterval: 10_000,
  });

  const handleAction = async () => {
    if (!actionTarget) return;
    try {
      if (actionTarget.action === 'approve') {
        await approveBuild(actionTarget.id, comment || undefined);
        message.success('已批准');
      } else {
        await rejectBuild(actionTarget.id, comment || undefined);
        message.success('已拒绝');
      }
      setActionTarget(null);
      setComment('');
      queryClient.invalidateQueries({ queryKey: ['approvals'] });
      queryClient.invalidateQueries({ queryKey: ['approvals-count'] });
    } catch (e: any) {
      message.error(e.message || '操作失败');
    }
  };

  const columns = [
    {
      title: '#',
      dataIndex: 'number',
      key: 'number',
      width: 62,
      render: (n: number, record: any) => (
        <Typography.Link className="sm-mono" onClick={() => navigate(`/builds/${record.id}`)}>
          #{n}
        </Typography.Link>
      ),
    },
    {
      title: '项目',
      dataIndex: 'project_name',
      key: 'project_name',
      width: 120,
      render: (v: string) => (
        <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '管道',
      dataIndex: 'pipeline_name',
      key: 'pipeline_name',
      render: (v: string) => (
        <Typography.Text strong ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '分支',
      dataIndex: 'branch',
      key: 'branch',
      width: 96,
      render: (v: string) => (
        <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '触发者',
      dataIndex: 'triggered_by',
      key: 'triggered_by',
      width: 76,
      render: (v: string) => (v === 'manual' ? '手动' : v === 'webhook' ? 'Webhook' : v === 'retry' ? '重试' : v),
    },
    {
      title: '等待步骤',
      dataIndex: 'step_name',
      key: 'step_name',
      width: 118,
      render: (v: string) => (
        <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '提示',
      dataIndex: 'prompt',
      key: 'prompt',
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
      title: '超时 / 已等待',
      key: 'countdown',
      width: 168,
      render: (_: any, record: any) => {
        const mins = record.waiting_since ? dayjs().diff(dayjs(record.waiting_since), 'minute') : null;
        const waitedText =
          mins === null ? null : mins >= 60 ? `${Math.floor(mins / 60)}h${mins % 60}m` : `${mins}m`;
        return (
          <Space direction="vertical" size={0}>
            <ApprovalCountdown deadline={record.approval_deadline} />
            {waitedText && (
              <Typography.Text type="secondary" className="sm-mono" style={{ fontSize: 12 }}>
                已等待 {waitedText}
              </Typography.Text>
            )}
          </Space>
        );
      },
    },
    {
      title: '操作',
      key: 'actions',
      width: 148,
      render: (_: any, record: any) => (
        <Space size={4}>
          <Button
            size="small"
            type="primary"
            icon={<CheckCircleOutlined />}
            onClick={() => setActionTarget({ id: record.id, action: 'approve' })}
          >
            批准
          </Button>
          <Button
            size="small"
            danger
            icon={<CloseCircleOutlined />}
            onClick={() => setActionTarget({ id: record.id, action: 'reject' })}
          >
            拒绝
          </Button>
        </Space>
      ),
    },
  ];

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: tokens.space.md }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>审批中心</h2>
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          scroll={{ x: 960 }}
          columns={columns}
          dataSource={approvals}
          loading={isLoading}
          pagination={{
            pageSize: 20,
            showSizeChanger: true,
            hideOnSinglePage: true,
            showTotal: (t) => `共 ${t} 条`,
          }}
        />
      </Card>

      <Modal
        title={actionTarget?.action === 'approve' ? '确认批准' : '确认拒绝'}
        open={!!actionTarget}
        onOk={handleAction}
        onCancel={() => { setActionTarget(null); setComment(''); }}
        okText={actionTarget?.action === 'approve' ? '批准' : '拒绝'}
        cancelText="取消"
        okButtonProps={{ danger: actionTarget?.action === 'reject' }}
      >
        <div style={{ marginBottom: 12 }}>
          <Typography.Text type="secondary">备注（可选）</Typography.Text>
        </div>
        <Input.TextArea
          value={comment}
          onChange={(e) => setComment(e.target.value)}
          placeholder="输入审批意见..."
          rows={3}
        />
      </Modal>
    </div>
  );
};

export default Approvals;
