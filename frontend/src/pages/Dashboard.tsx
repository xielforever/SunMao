import React from 'react';
import { Row, Col, Card, Statistic, Table, Progress, Space, Button, Spin, Empty, Typography } from 'antd';
import {
  PlayCircleOutlined,
  CheckCircleOutlined,
  ClockCircleOutlined,
  ArrowRightOutlined,
} from '@ant-design/icons';
import { useQuery } from '@tanstack/react-query';
import { useNavigate } from 'react-router-dom';
import { getStats } from '../api/stats';
import { approveBuild, rejectBuild } from '../api/builds';
import { getApprovals } from '../api/approvals';
import StatusBadge from '../components/StatusBadge';
import { useAuth } from '../hooks/useAuth';
import dayjs from 'dayjs';
import { palette, tokens } from '../theme';

const Dashboard: React.FC = () => {
  const navigate = useNavigate();
  const { isAuthenticated } = useAuth();

  const { data: stats, isLoading } = useQuery({
    queryKey: ['dashboard-stats'],
    queryFn: getStats,
    enabled: isAuthenticated,
    refetchInterval: 15_000,
  });

  const { data: approvals, refetch: refetchApprovals } = useQuery({
    queryKey: ['approvals'],
    queryFn: getApprovals,
    enabled: isAuthenticated,
    refetchInterval: 10_000,
  });

  const handleApprove = async (id: string) => {
    try {
      await approveBuild(id);
      refetchApprovals();
    } catch {
      // message handled by interceptor
    }
  };

  const handleReject = async (id: string) => {
    try {
      await rejectBuild(id);
      refetchApprovals();
    } catch {
      // message handled by interceptor
    }
  };

  const recentBuildColumns = [
    {
      title: '#',
      dataIndex: 'number',
      key: 'number',
      width: 58,
      render: (n: number, record: any) => (
        <Typography.Link className="sm-mono" onClick={() => navigate(`/builds/${record.id}`)}>
          #{n}
        </Typography.Link>
      ),
    },
    {
      title: '状态',
      dataIndex: 'status',
      key: 'status',
      width: 92,
      render: (s: string) => <StatusBadge status={s} />,
    },
    {
      title: '管道',
      dataIndex: 'pipeline_name',
      key: 'pipeline_name',
      render: (v: string) => (
        <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '项目',
      dataIndex: 'project_name',
      key: 'project_name',
      width: 115,
      render: (v: string) => (
        <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '分支',
      dataIndex: 'branch',
      key: 'branch',
      width: 95,
      render: (v: string) => (
        <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '触发',
      dataIndex: 'triggered_by',
      key: 'triggered_by',
      width: 72,
      render: (v: string) => (v === 'manual' ? '手动' : v === 'webhook' ? 'Webhook' : v === 'retry' ? '重试' : v),
    },
    {
      title: '时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 115,
      render: (v: string) => <span style={{ whiteSpace: 'nowrap' }}>{dayjs(v).format('MM-DD HH:mm')}</span>,
    },
  ];

  // 右侧 1/3 窄卡片采用 3 列紧凑视图，避免溢出；完整信息通过「查看全部」进入审批中心
  const approvalColumns = [
    {
      title: '构建 / 管道',
      key: 'pipeline',
      render: (_: any, record: any) => (
        <div style={{ minWidth: 0 }}>
          <Space size={4} style={{ maxWidth: '100%' }}>
            <Typography.Link className="sm-mono" onClick={() => navigate(`/builds/${record.id}`)}>
              #{record.number}
            </Typography.Link>
            <Typography.Text strong ellipsis={{ tooltip: true }} style={{ maxWidth: 140 }}>
              {record.pipeline_name}
            </Typography.Text>
          </Space>
          <div>
            <Typography.Text type="secondary" ellipsis={{ tooltip: true }} style={{ fontSize: 12, maxWidth: '100%' }}>
              {[record.project_name, record.step_name].filter(Boolean).join(' · ')}
            </Typography.Text>
          </div>
        </div>
      ),
    },
    {
      title: '等待',
      key: 'waiting',
      width: 58,
      render: (_: any, record: any) => {
        if (!record.waiting_since) return '-';
        const mins = dayjs().diff(dayjs(record.waiting_since), 'minute');
        const text = mins >= 60 ? `${Math.floor(mins / 60)}h` : `${mins}m`;
        return <span className="sm-mono">{text}</span>;
      },
    },
    {
      title: '操作',
      key: 'actions',
      width: 112,
      render: (_: any, record: any) => (
        <Space size={4}>
          <Button size="small" type="primary" onClick={() => handleApprove(record.id)}>
            批准
          </Button>
          <Button size="small" danger onClick={() => handleReject(record.id)}>
            拒绝
          </Button>
        </Space>
      ),
    },
  ];

  if (isLoading) {
    return (
      <div style={{ padding: 40, textAlign: 'center' }}>
        <Spin />
      </div>
    );
  }

  return (
    <div>
      <h2 className="sm-page-title" style={{ marginTop: 0, marginBottom: tokens.space.md }}>仪表盘</h2>

      {/* 统计卡片 */}
      <Row gutter={[16, 16]} style={{ marginBottom: 24 }}>
        <Col xs={24} sm={12} md={6}>
          <Card className="sm-glass sm-stat-card" size="small" style={{ height: '100%' }}>
            <Statistic
              title="运行中"
              value={stats?.running ?? 0}
              prefix={<PlayCircleOutlined style={{ color: palette.primary }} />}
              valueStyle={{ color: palette.primary }}
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} md={6}>
          <Card className="sm-glass sm-stat-card" size="small" style={{ height: '100%' }}>
            <Statistic
              title="待审批"
              value={stats?.waiting ?? 0}
              prefix={<ClockCircleOutlined style={{ color: palette.warning }} />}
              valueStyle={{ color: palette.warning }}
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} md={6}>
          <Card className="sm-glass sm-stat-card" size="small" style={{ height: '100%' }}>
            <Statistic
              title="今日构建"
              value={stats?.builds_today ?? 0}
              prefix={<CheckCircleOutlined style={{ color: palette.success }} />}
              valueStyle={{ color: palette.success }}
            />
          </Card>
        </Col>
        <Col xs={24} sm={12} md={6}>
          <Card className="sm-glass sm-stat-card" size="small" style={{ height: '100%' }}>
            <Statistic
              title="30 天成功率"
              value={stats ? Math.round(stats.success_rate_30d * 100) : 0}
              suffix="%"
              prefix={<Progress
                type="circle"
                percent={stats ? Math.round(stats.success_rate_30d * 100) : 0}
                size={24}
                strokeColor={palette.success}
                format={() => ''}
              />}
              valueStyle={{ color: palette.success }}
            />
          </Card>
        </Col>
      </Row>

      {/* 最近构建 + 待审批 */}
      <Row gutter={[16, 16]}>
        <Col xs={24} lg={16}>
          <Card
            className="sm-glass"
            size="small"
            title={<span className="sm-heading">最近构建</span>}
            extra={
              <Button type="link" size="small" onClick={() => navigate('/projects')}>
                查看全部 <ArrowRightOutlined />
              </Button>
            }
          >
            <Table
              rowKey="id"
              tableLayout="fixed"
              scroll={{ x: 640 }}
              columns={recentBuildColumns}
              dataSource={stats?.recent_builds ?? []}
              pagination={false}
              size="small"
              loading={isLoading}
            />
          </Card>
        </Col>
        <Col xs={24} lg={8}>
          <Card
            className="sm-glass"
            size="small"
            title={<span className="sm-heading">待审批</span>}
            extra={
              <Button type="link" size="small" onClick={() => navigate('/approvals')}>
                查看全部 <ArrowRightOutlined />
              </Button>
            }
          >
            {approvals && approvals.length > 0 ? (
              <Table
                rowKey="id"
                tableLayout="fixed"
                columns={approvalColumns}
                dataSource={approvals.slice(0, 5)}
                pagination={false}
                size="small"
              />
            ) : (
              <Empty description="暂无待审批构建" style={{ padding: 20 }} />
            )}
          </Card>
        </Col>
      </Row>
    </div>
  );
};

export default Dashboard;
