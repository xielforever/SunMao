import React from 'react';
import { useQuery } from '@tanstack/react-query';
import { Table, Tag } from 'antd';
import client from '../api/client';
import dayjs from 'dayjs';

interface AuditLog {
  id: string;
  action: string;
  resource: string;
  resource_id: string | null;
  username: string;
  created_at: string;
}

async function getAuditLogs(): Promise<AuditLog[]> {
  const { data } = await client.get('/audit-logs');
  return data.items ?? data;
}

const actionColors: Record<string, string> = {
  create: 'green',
  update: 'blue',
  delete: 'red',
  trigger: 'orange',
  cancel: 'volcano',
};

const AuditLogPage: React.FC = () => {
  const { data: logs, isLoading } = useQuery({
    queryKey: ['audit-logs'],
    queryFn: getAuditLogs,
  });

  const columns = [
    {
      title: '操作',
      dataIndex: 'action',
      key: 'action',
      width: 100,
      render: (action: string) => (
        <Tag color={actionColors[action] || 'default'}>{action}</Tag>
      ),
    },
    { title: '资源', dataIndex: 'resource', key: 'resource', width: 120 },
    {
      title: '资源 ID',
      dataIndex: 'resource_id',
      key: 'resource_id',
      width: 280,
      ellipsis: true,
      render: (v: string | null) => v || '-',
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
      <h2 style={{ marginBottom: 16 }}>操作审计日志</h2>
      <Table
        rowKey="id"
        columns={columns}
        dataSource={logs}
        loading={isLoading}
        pagination={{ pageSize: 20, showTotal: (t) => `共 ${t} 条` }}
      />
    </div>
  );
};

export default AuditLogPage;
