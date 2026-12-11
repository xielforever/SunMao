import React, { useState } from 'react';
import { Link, useParams, useNavigate } from 'react-router-dom';
import { useQuery } from '@tanstack/react-query';
import { Table, Button, Space, Select, Input, Card, Typography } from 'antd';
import { ArrowLeftOutlined, SearchOutlined } from '@ant-design/icons';
import { getBuilds } from '../api/builds';
import type { BuildFilters } from '../api/builds';
import StatusBadge from '../components/StatusBadge';
import type { Build } from '../types';
import dayjs from 'dayjs';
import { tokens } from '../theme';

const STATUS_OPTIONS = [
  { value: 'pending', label: 'Pending' },
  { value: 'running', label: 'Running' },
  { value: 'success', label: 'Success' },
  { value: 'failed', label: 'Failed' },
  { value: 'cancelled', label: 'Cancelled' },
  { value: 'waiting', label: 'Waiting' },
];

const BuildHistory: React.FC = () => {
  const { pipelineId } = useParams<{ pipelineId: string }>();
  const navigate = useNavigate();
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [statusFilter, setStatusFilter] = useState<string | undefined>();
  const [branchFilter, setBranchFilter] = useState<string | undefined>();

  const filters: BuildFilters = {
    page,
    page_size: pageSize,
    status: statusFilter,
    branch: branchFilter || undefined,
  };

  const { data, isLoading } = useQuery({
    queryKey: ['builds', pipelineId, filters],
    queryFn: () => getBuilds(pipelineId!, filters),
    enabled: !!pipelineId,
    refetchInterval: 5000,
  });

  const columns = [
    {
      title: '#',
      dataIndex: 'number',
      key: 'number',
      width: 64,
      render: (n: number, record: Build) => (
        <Link to={`/builds/${record.id}`} className="sm-mono">
          #{n}
        </Link>
      ),
    },
    {
      title: '状态',
      dataIndex: 'status',
      key: 'status',
      width: 100,
      render: (s: string) => <StatusBadge status={s} />,
    },
    {
      title: '分支',
      dataIndex: 'branch',
      key: 'branch',
      width: 120,
      render: (v: string) => (
        <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: 'Commit',
      dataIndex: 'commit_sha',
      key: 'commit_sha',
      width: 112,
      render: (v: string | null) =>
        v ? <span className="sm-mono" style={{ whiteSpace: 'nowrap' }}>{v.slice(0, 8)}</span> : '-',
    },
    {
      title: '提交信息',
      dataIndex: 'commit_msg',
      key: 'commit_msg',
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
      title: '触发',
      dataIndex: 'triggered_by',
      key: 'triggered_by',
      width: 96,
      render: (v: string) => (v === 'manual' ? '手动' : v === 'webhook' ? 'Webhook' : v === 'retry' ? '重试' : v),
    },
    {
      title: '开始时间',
      dataIndex: 'started_at',
      key: 'started_at',
      width: 145,
      render: (v: string | null) => (
        v ? (
          <span style={{ whiteSpace: 'nowrap' }} title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
            {dayjs(v).format('MM-DD HH:mm')}
          </span>
        ) : '-'
      ),
    },
    {
      title: '耗时',
      key: 'duration',
      width: 80,
      render: (_: unknown, record: Build) => {
        if (!record.started_at || !record.finished_at) return '-';
        const secs = dayjs(record.finished_at).diff(dayjs(record.started_at), 'second');
        return <span className="sm-mono">{secs >= 60 ? `${Math.floor(secs / 60)}m${secs % 60}s` : `${secs}s`}</span>;
      },
    },
  ];

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap', marginBottom: tokens.space.md }}>
        <Space>
          <Button icon={<ArrowLeftOutlined />} onClick={() => navigate(-1)}>
            返回
          </Button>
          <h2 className="sm-page-title" style={{ margin: 0 }}>构建历史</h2>
        </Space>
        <Space wrap>
          <Select
            placeholder="按状态过滤"
            allowClear
            style={{ width: 130 }}
            value={statusFilter}
            onChange={(v) => { setStatusFilter(v); setPage(1); }}
            options={STATUS_OPTIONS}
          />
          <Input
            placeholder="按分支过滤"
            allowClear
            style={{ width: 140 }}
            prefix={<SearchOutlined />}
            value={branchFilter}
            onChange={(e) => { setBranchFilter(e.target.value); setPage(1); }}
          />
        </Space>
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
    </div>
  );
};

export default BuildHistory;
