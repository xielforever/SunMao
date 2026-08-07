import React, { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Table, Tag, Space, Select, Input, Card } from 'antd';
import { getAuditLogs } from '../api/audit';
import type { AuditLogFilters } from '../api/audit';
import { tintStyle, type ToneName } from '../theme';
import dayjs from 'dayjs';

const ACTION_OPTIONS = ['create_project', 'update_project', 'delete_project',
  'create_pipeline', 'update_pipeline', 'delete_pipeline',
  'trigger_build', 'cancel_build', 'retry_build',
  'approve_build', 'reject_build',
  'create_credential', 'delete_credential',
  'create_template', 'delete_template'];

const RESOURCE_OPTIONS = ['project', 'pipeline', 'build', 'credential', 'template'];

const actionTones: Record<string, ToneName> = {
  create: 'green',
  update: 'blue',
  delete: 'red',
  trigger: 'orange',
  cancel: 'gray',
  approve: 'teal',
  reject: 'red',
};

const getActionTone = (action: string): ToneName => {
  const prefix = action.split('_')[0] || action;
  return actionTones[prefix] || 'gray';
};

const AuditLogPage: React.FC = () => {
  const [page, setPage] = useState(1);
  const [usernameFilter, setUsernameFilter] = useState<string | undefined>();
  const [actionFilter, setActionFilter] = useState<string | undefined>();
  const [resourceFilter, setResourceFilter] = useState<string | undefined>();

  const filters: AuditLogFilters = {
    page,
    page_size: 20,
    username: usernameFilter,
    action: actionFilter,
    resource: resourceFilter,
  };

  const { data, isLoading } = useQuery({
    queryKey: ['audit-logs', filters],
    queryFn: () => getAuditLogs(filters),
  });

  const columns = [
    {
      title: '操作',
      dataIndex: 'action',
      key: 'action',
      width: 140,
      render: (action: string) => (
        <Tag bordered={false} style={tintStyle(getActionTone(action))}>
          {action}
        </Tag>
      ),
    },
    { title: '资源', dataIndex: 'resource', key: 'resource', width: 100 },
    {
      title: '资源 ID',
      dataIndex: 'resource_id',
      key: 'resource_id',
      width: 260,
      ellipsis: true,
      render: (v: string | null) => v ? <span className="sm-mono">{v.slice(0, 8)}...</span> : '-',
    },
    { title: '操作人', dataIndex: 'username', key: 'username', width: 100 },
    {
      title: '时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 180,
      render: (v: string) => dayjs(v).format('YYYY-MM-DD HH:mm:ss'),
    },
  ];

  return (
    <div>
      <h2 className="sm-page-title" style={{ marginBottom: 16 }}>操作审计日志</h2>

      {/* 过滤栏 */}
      <Space style={{ marginBottom: 16 }} wrap>
        <Input
          placeholder="按用户名过滤"
          allowClear
          style={{ width: 150 }}
          value={usernameFilter}
          onChange={(e) => { setUsernameFilter(e.target.value || undefined); setPage(1); }}
        />
        <Select
          placeholder="按操作过滤"
          allowClear
          style={{ width: 180 }}
          value={actionFilter}
          onChange={(v) => { setActionFilter(v); setPage(1); }}
          options={ACTION_OPTIONS.map((a) => ({ value: a, label: a }))}
        />
        <Select
          placeholder="按资源过滤"
          allowClear
          style={{ width: 140 }}
          value={resourceFilter}
          onChange={(v) => { setResourceFilter(v); setPage(1); }}
          options={RESOURCE_OPTIONS.map((r) => ({ value: r, label: r }))}
        />
      </Space>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          columns={columns}
          dataSource={data?.items}
          loading={isLoading}
          pagination={{
            current: page,
            pageSize: 20,
            total: data?.total ?? 0,
            onChange: (p) => setPage(p),
            showTotal: (t) => `共 ${t} 条`,
          }}
        />
      </Card>
    </div>
  );
};

export default AuditLogPage;
