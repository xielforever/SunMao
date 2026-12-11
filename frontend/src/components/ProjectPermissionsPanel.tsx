import React, { useEffect, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Button,
  Card,
  Checkbox,
  Popconfirm,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from 'antd';
import { PlusOutlined, SaveOutlined } from '@ant-design/icons';
import {
  getProjectPermissions,
  getUserOptions,
  updateProjectPermissions,
} from '../api/users';
import { tintStyle } from '../theme';
import type { ProjectPermissionEntry } from '../types';

interface Props {
  projectId: string;
}

const PROJECT_PERM_DEFS = [
  { key: 'project.read', label: '查看', group: '项目' },
  { key: 'project.configure', label: '配置', group: '项目' },
  { key: 'project.delete', label: '删除', group: '项目' },
  { key: 'pipeline.manage', label: '编排管理', group: '管道' },
  { key: 'build.trigger', label: '触发/重试', group: '构建' },
  { key: 'build.cancel', label: '取消', group: '构建' },
  { key: 'build.approve', label: '审批', group: '构建' },
] as const;

const ROLE_PRESETS: Record<string, { label: string; perms: string[] }> = {
  maintainer: {
    label: '项目管理员',
    perms: PROJECT_PERM_DEFS.map((p) => p.key),
  },
  developer: {
    label: '研发成员',
    perms: ['project.read', 'pipeline.manage', 'build.trigger', 'build.cancel'],
  },
  approver: {
    label: '发布审批人',
    perms: ['project.read', 'build.approve'],
  },
  viewer: {
    label: '只读观察者',
    perms: ['project.read'],
  },
};

const ProjectPermissionsPanel: React.FC<Props> = ({ projectId }) => {
  const queryClient = useQueryClient();
  const [inheritGlobal, setInheritGlobal] = useState(true);
  const [entries, setEntries] = useState<ProjectPermissionEntry[]>([]);
  const [selectedUserId, setSelectedUserId] = useState<string | undefined>();

  const { data, isLoading } = useQuery({
    queryKey: ['project-permissions', projectId],
    queryFn: () => getProjectPermissions(projectId),
    enabled: !!projectId,
  });

  const { data: userOptions } = useQuery({
    queryKey: ['user-options'],
    queryFn: getUserOptions,
  });

  useEffect(() => {
    if (!data) return;
    setInheritGlobal(data.inherit_global_permissions);
    setEntries(data.entries);
  }, [data]);

  const saveMut = useMutation({
    mutationFn: () =>
      updateProjectPermissions(projectId, {
        inherit_global_permissions: inheritGlobal,
        entries: entries.map((e) => ({
          user_id: e.user_id,
          permissions: e.permissions,
        })),
      }),
    onSuccess: () => {
      message.success('项目权限矩阵已保存');
      queryClient.invalidateQueries({ queryKey: ['project-permissions', projectId] });
      queryClient.invalidateQueries({ queryKey: ['project', projectId] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const existingIds = new Set(entries.map((e) => e.user_id));
  const addableUsers = (userOptions ?? []).filter((u) => !existingIds.has(u.id));

  const addMember = () => {
    if (!selectedUserId) return;
    const found = (userOptions ?? []).find((u) => u.id === selectedUserId);
    if (!found) return;
    setEntries((prev) => [
      ...prev,
      {
        user_id: found.id,
        username: found.username,
        display_name: found.display_name,
        is_admin: false,
        permissions: ROLE_PRESETS.developer.perms,
      },
    ]);
    setSelectedUserId(undefined);
  };

  const togglePerm = (userId: string, permKey: string, checked: boolean) => {
    setEntries((prev) =>
      prev.map((row) => {
        if (row.user_id !== userId) return row;
        const set = new Set(row.permissions);
        if (checked) {
          set.add(permKey);
          if (permKey !== 'project.read') {
            set.add('project.read');
          }
        } else {
          set.delete(permKey);
          if (permKey === 'project.read') {
            set.clear();
          }
        }
        return { ...row, permissions: Array.from(set) };
      })
    );
  };

  const applyPreset = (userId: string, presetKey: string) => {
    const preset = ROLE_PRESETS[presetKey];
    if (!preset) return;
    setEntries((prev) =>
      prev.map((row) =>
        row.user_id === userId ? { ...row, permissions: [...preset.perms] } : row
      )
    );
  };

  const columns = [
    {
      title: '用户',
      key: 'user',
      width: 168,
      render: (_: unknown, r: ProjectPermissionEntry) => {
        const display = r.display_name ? `${r.username} (${r.display_name})` : r.username;
        return (
          <Space size={6} style={{ maxWidth: '100%' }}>
            <Typography.Text strong ellipsis={{ tooltip: true }} style={{ maxWidth: r.is_admin ? 115 : 165 }}>
              {display}
            </Typography.Text>
            {r.is_admin && (
              <Tag bordered={false} style={tintStyle('blue')}>
                超管
              </Tag>
            )}
          </Space>
        );
      },
    },
    {
      title: '快捷预设',
      key: 'preset',
      width: 124,
      render: (_: unknown, r: ProjectPermissionEntry) => (
        <Select<string>
          size="small"
          placeholder="套用预设"
          style={{ width: 108 }}
          value={undefined}
          onChange={(v) => {
            if (v) applyPreset(r.user_id, v);
          }}
          options={Object.entries(ROLE_PRESETS).map(([k, v]) => ({
            value: k,
            label: v.label,
          }))}
        />
      ),
    },
    ...(['项目', '管道', '构建'] as const).map((grpName) => ({
      title: grpName,
      children: PROJECT_PERM_DEFS.filter((d) => d.group === grpName).map((def) => ({
        title: <Tooltip title={def.label}>{def.label.length > 2 ? def.label.slice(0, 2) : def.label}</Tooltip>,
        key: def.key,
        align: 'center' as const,
        width: 64,
        render: (_: unknown, r: ProjectPermissionEntry) => (
          <Checkbox
            checked={r.permissions.includes(def.key)}
            onChange={(e) => togglePerm(r.user_id, def.key, e.target.checked)}
          />
        ),
      })),
    })),
    {
      title: '操作',
      key: 'remove',
      width: 68,
      align: 'center' as const,
      render: (_: unknown, r: ProjectPermissionEntry) => (
        <Popconfirm
          title={`移出成员「${r.username}」？`}
          onConfirm={() => setEntries((prev) => prev.filter((item) => item.user_id !== r.user_id))}
        >
          <Button size="small" danger type="link">
            移除
          </Button>
        </Popconfirm>
      ),
    },
  ];

  return (
    <Card className="sm-glass" size="small">
      <div
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          justifyContent: 'space-between',
          alignItems: 'center',
          gap: 12,
          marginBottom: 16,
        }}
      >
        <Space wrap>
          <Switch checked={inheritGlobal} onChange={setInheritGlobal} />
          <span style={{ fontWeight: 500 }}>继承全局项目权限</span>
          <Typography.Text type="secondary" style={{ fontSize: 13 }}>
            {inheritGlobal
              ? '拥有全局「查看/管理全部项目」的用户可继承访问本项目'
              : '仅超级管理员与下方显式授权的成员可访问本项目'}
          </Typography.Text>
        </Space>
        <Space wrap>
          <Select
            showSearch
            allowClear
            placeholder="选择成员添加到矩阵"
            style={{ width: 210 }}
            value={selectedUserId}
            onChange={setSelectedUserId}
            optionFilterProp="label"
            options={addableUsers.map((u) => ({
              value: u.id,
              label: u.display_name ? `${u.username} (${u.display_name})` : u.username,
            }))}
          />
          <Button icon={<PlusOutlined />} onClick={addMember} disabled={!selectedUserId}>
            添加成员
          </Button>
          <Button
            type="primary"
            icon={<SaveOutlined />}
            loading={saveMut.isPending}
            onClick={() => saveMut.mutate()}
          >
            保存权限矩阵
          </Button>
        </Space>
      </div>

      <Table
        rowKey="user_id"
        bordered
        size="small"
        tableLayout="fixed"
        loading={isLoading}
        dataSource={entries}
        columns={columns}
        pagination={{
          pageSize: 20,
          showSizeChanger: true,
          hideOnSinglePage: true,
          showTotal: (t) => `共 ${t} 位成员`,
        }}
        locale={{ emptyText: '尚未添加项目成员显式权限；点击右上角选择用户添加。' }}
      />
    </Card>
  );
};

export default ProjectPermissionsPanel;
