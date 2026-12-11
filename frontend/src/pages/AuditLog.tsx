import React, { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Table, Tag, Space, Select, Input, Card, Button, Tooltip, Typography, message } from 'antd';
import { DownloadOutlined } from '@ant-design/icons';
import { getAuditLogs, exportAuditLogs } from '../api/audit';
import type { AuditLogFilters } from '../api/audit';
import { tintStyle, tokens, type ToneName } from '../theme';
import dayjs from 'dayjs';

const ACTION_OPTIONS = [
  'login_success', 'login_failed', 'change_password',
  'create_project', 'update_project', 'delete_project',
  'create_pipeline', 'update_pipeline', 'delete_pipeline',
  'trigger_build', 'cancel_build', 'retry_build',
  'approve_build', 'reject_build',
  'create_credential', 'update_credential_scope', 'use_credential', 'delete_credential',
  'create_template', 'delete_template',
];

const RESOURCE_OPTIONS = ['auth', 'user', 'project', 'pipeline', 'build', 'credential', 'template', 'helm_chart', 'execution_environment'];

const actionTones: Record<string, ToneName> = {
  login: 'teal',
  create: 'green',
  update: 'blue',
  use: 'purple',
  delete: 'red',
  trigger: 'orange',
  cancel: 'gray',
  approve: 'teal',
  reject: 'red',
};

const getActionTone = (action: string): ToneName => {
  if (action === 'login_failed') return 'red';
  const prefix = action.split('_')[0] || action;
  return actionTones[prefix] || 'gray';
};

const AuditLogPage: React.FC = () => {
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);
  const [usernameFilter, setUsernameFilter] = useState<string | undefined>();
  const [actionFilter, setActionFilter] = useState<string | undefined>();
  const [resourceFilter, setResourceFilter] = useState<string | undefined>();
  const [exporting, setExporting] = useState<'csv' | 'json' | null>(null);

  const filters: AuditLogFilters = {
    page,
    page_size: pageSize,
    username: usernameFilter,
    action: actionFilter,
    resource: resourceFilter,
  };

  const { data, isLoading } = useQuery({
    queryKey: ['audit-logs', filters],
    queryFn: () => getAuditLogs(filters),
  });

  const handleExport = async (format: 'csv' | 'json') => {
    setExporting(format);
    try {
      const blob = await exportAuditLogs(format, {
        username: usernameFilter,
        action: actionFilter,
        resource: resourceFilter,
      });
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = `audit-logs.${format}`;
      document.body.appendChild(link);
      link.click();
      link.remove();
      URL.revokeObjectURL(url);
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '导出审计日志失败');
    } finally {
      setExporting(null);
    }
  };

  const columns = [
    {
      title: '操作',
      dataIndex: 'action',
      key: 'action',
      ellipsis: true,
      render: (action: string) => (
        <Tag bordered={false} style={{ ...tintStyle(getActionTone(action)), maxWidth: '100%', overflow: 'hidden', textOverflow: 'ellipsis' }} title={action}>
          {action}
        </Tag>
      ),
    },
    {
      title: '资源',
      key: 'resource',
      ellipsis: true,
      render: (_: unknown, record: { resource?: string; resource_id?: string | null }) => (
        <Space direction="vertical" size={0} style={{ width: '100%' }}>
          <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {record.resource || '-'}
          </Typography.Text>
          {record.resource_id && (
            <Tooltip title={record.resource_id}>
              <Typography.Text type="secondary" className="sm-mono" style={{ fontSize: 12 }}>
                #{record.resource_id.slice(0, 8)}
              </Typography.Text>
            </Tooltip>
          )}
        </Space>
      ),
    },
    {
      title: '操作人',
      dataIndex: 'username',
      key: 'username',
      ellipsis: true,
      render: (v: string) => (
        <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v || '-'}
        </Typography.Text>
      ),
    },
    {
      title: '来源 IP',
      dataIndex: 'client_ip',
      key: 'client_ip',
      width: 120,
      render: (ip: string | undefined) =>
        ip ? (
          <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {ip}
          </Typography.Text>
        ) : (
          '-'
        ),
    },
    {
      title: '详情',
      dataIndex: 'detail',
      key: 'detail',
      render: (detail: Record<string, unknown> | undefined) => {
        if (!detail || Object.keys(detail).length === 0) return '-';
        const text = JSON.stringify(detail);
        return (
          <Typography.Text className="sm-mono" ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {text}
          </Typography.Text>
        );
      },
    },
    {
      title: '时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 128,
      render: (v: string) => (
        <span style={{ whiteSpace: 'nowrap', fontVariantNumeric: 'tabular-nums' }}>
          {dayjs(v).format('MM-DD HH:mm:ss')}
        </span>
      ),
    },
  ];

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap', marginBottom: tokens.space.md }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>操作审计日志</h2>
        <Space>
          <Button icon={<DownloadOutlined />} loading={exporting === 'csv'} onClick={() => handleExport('csv')}>
            导出 CSV
          </Button>
          <Button icon={<DownloadOutlined />} loading={exporting === 'json'} onClick={() => handleExport('json')}>
            导出 JSON
          </Button>
        </Space>
      </div>

      {/* 过滤栏 */}
      <Space style={{ marginBottom: tokens.space.md }} wrap>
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
          showSearch
          style={{ width: 200 }}
          value={actionFilter}
          onChange={(v) => { setActionFilter(v); setPage(1); }}
          options={ACTION_OPTIONS.map((a) => ({ value: a, label: a }))}
        />
        <Select
          placeholder="按资源过滤"
          allowClear
          style={{ width: 170 }}
          value={resourceFilter}
          onChange={(v) => { setResourceFilter(v); setPage(1); }}
          options={RESOURCE_OPTIONS.map((r) => ({ value: r, label: r }))}
        />
      </Space>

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

export default AuditLogPage;
