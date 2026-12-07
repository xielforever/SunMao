import React from 'react';
import { Link, useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
  Alert,
  App,
  AutoComplete,
  Button,
  Card,
  Dropdown,
  Empty,
  Form,
  Grid,
  Input,
  Modal,
  Select,
  Space,
  Spin,
  Switch,
  Table,
  Tabs,
  Tag,
  Tooltip,
  Typography,
  message,
} from 'antd';
import type { MenuProps } from 'antd';
import { EditOutlined, MoreOutlined, PlayCircleOutlined, PlusOutlined } from '@ant-design/icons';
import { getProject } from '../api/projects';
import {
  getPipelines,
  triggerBuild,
  deletePipeline,
  validatePipelineDefinition,
} from '../api/pipelines';
import { getBranches } from '../api/gitee';
import { getProjectPermissions } from '../api/users';
import { useAuth } from '../hooks/useAuth';
import ProjectFormModal from '../components/ProjectFormModal';
import ProjectPermissionsPanel from '../components/ProjectPermissionsPanel';
import ProjectSchedulesPanel from '../components/ProjectSchedulesPanel';
import LastBuildCell from '../components/LastBuildCell';
import { tintStyle, tokens } from '../theme';
import type { Pipeline, ParamDef, PipelineValidateResult } from '../types';
import dayjs from 'dayjs';

const RUNNING_STATUSES = new Set(['running', 'pending', 'waiting']);
const ALL_PROJECT_PERMS = [
  'project.read',
  'project.configure',
  'project.delete',
  'pipeline.manage',
  'build.trigger',
  'build.cancel',
  'build.approve',
];

const PipelineDetail: React.FC = () => {
  const { projectId } = useParams<{ projectId: string }>();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { modal } = App.useApp();
  const { isAdmin } = useAuth();
  const screens = Grid.useBreakpoint();
  const [triggerForm] = Form.useForm();
  const [triggerTarget, setTriggerTarget] = React.useState<Pipeline | null>(null);
  const [triggerPreflight, setTriggerPreflight] = React.useState<PipelineValidateResult | null>(null);
  const [triggerPreflightLoading, setTriggerPreflightLoading] = React.useState(false);
  const [editProjectOpen, setEditProjectOpen] = React.useState(false);

  React.useEffect(() => {
    if (!triggerTarget?.definition) {
      setTriggerPreflight(null);
      return;
    }
    let cancelled = false;
    setTriggerPreflightLoading(true);
    validatePipelineDefinition(triggerTarget.definition, projectId)
      .then((res) => {
        if (!cancelled) setTriggerPreflight(res);
      })
      .catch(() => {
        if (!cancelled) setTriggerPreflight(null);
      })
      .finally(() => {
        if (!cancelled) setTriggerPreflightLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [triggerTarget, projectId]);
  const [keyword, setKeyword] = React.useState('');
  const [page, setPage] = React.useState(1);

  const { data: project } = useQuery({
    queryKey: ['project', projectId],
    queryFn: () => getProject(projectId!),
    enabled: !!projectId,
  });

  const { data: permsData, isError: permsError } = useQuery({
    queryKey: ['project-permissions', projectId],
    queryFn: () => getProjectPermissions(projectId!),
    enabled: !!projectId,
    retry: false,
  });

  const myPerms = permsData?.my_permissions ?? (permsError || isAdmin ? ALL_PROJECT_PERMS : ['project.read']);
  const canConfigure = myPerms.includes('project.configure');
  const canManagePipeline = myPerms.includes('pipeline.manage');
  const canTriggerBuild = myPerms.includes('build.trigger');

  const { data: pipelinesData, isLoading } = useQuery({
    queryKey: ['pipelines', projectId, page],
    queryFn: () => getPipelines(projectId!, page),
    enabled: !!projectId,
    refetchInterval: (q) =>
      q.state.data?.items?.some((p) => RUNNING_STATUSES.has(p.last_build?.status ?? '')) ? 10_000 : false,
  });

  // 远端分支列表（GitHub / Gitee）
  const {
    data: branches,
    isLoading: branchesLoading,
    isError: branchesError,
  } = useQuery({
    queryKey: ['gitee-branches', project?.repo_url, project?.credential_id],
    queryFn: () => getBranches(project!.repo_url, project?.credential_id),
    enabled: !!project?.repo_url && /github\.com|gitee\.com/i.test(project.repo_url),
  });

  const triggerMut = useMutation({
    mutationFn: (args: { pipelineId: string; branch?: string; params?: Record<string, string> }) =>
      triggerBuild(args.pipelineId, { branch: args.branch, params: args.params }),
    onSuccess: (data) => {
      message.success(`构建 #${data.number} 已触发`);
      setTriggerTarget(null);
      navigate(`/builds/${data.id}`);
    },
    onError: (e: Error) => message.error(e.message),
  });

  // 点击触发：初始化默认参数与默认分支
  const onTrigger = (pipeline: Pipeline) => {
    triggerForm.resetFields();
    const initial: Record<string, string> = {};
    for (const p of pipeline.definition?.params ?? []) {
      if (p.default !== undefined) initial[p.name] = p.default;
    }
    triggerForm.setFieldsValue({
      ...initial,
      branch: project?.default_branch || 'master',
    });
    setTriggerTarget(pipeline);
  };

  const submitTrigger = async (values?: Record<string, unknown>) => {
    if (!triggerTarget) return;
    const formValues = values ?? (await triggerForm.validateFields());
    const params: Record<string, string> = {};
    for (const [k, v] of Object.entries(formValues)) {
      if (k === 'branch') continue;
      if (v === undefined || v === null) continue;
      params[k] = typeof v === 'boolean' ? String(v) : String(v);
    }
    const branch = String(formValues.branch ?? '').trim() || project?.default_branch || 'master';
    triggerMut.mutate({
      pipelineId: triggerTarget.id,
      branch,
      params,
    });
  };

  const renderParamField = (p: ParamDef) => {
    const type = p.type ?? 'string';
    if (type === 'bool') {
      return (
        <Form.Item
          key={p.name}
          name={p.name}
          label={p.name}
          extra={p.description}
          valuePropName="checked"
          getValueFromEvent={(checked: boolean) => String(checked)}
          getValueProps={(v) => ({ checked: v === 'true' || v === true })}
        >
          <Switch />
        </Form.Item>
      );
    }
    if (type === 'choice') {
      return (
        <Form.Item
          key={p.name}
          name={p.name}
          label={p.name}
          extra={p.description}
          rules={p.required ? [{ required: true, message: `${p.name} 必填` }] : undefined}
        >
          <Select options={(p.options ?? []).map((o) => ({ label: o, value: o }))} allowClear={!p.required} />
        </Form.Item>
      );
    }
    return (
      <Form.Item
        key={p.name}
        name={p.name}
        label={p.name}
        extra={p.description}
        rules={p.required ? [{ required: true, message: `${p.name} 必填` }] : undefined}
      >
        <Input placeholder={p.default ?? '留空使用流水线默认'} />
      </Form.Item>
    );
  };

  const deleteMut = useMutation({
    mutationFn: deletePipeline,
    onSuccess: () => {
      message.success('管道已删除');
      queryClient.invalidateQueries({ queryKey: ['pipelines', projectId] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const confirmDelete = (pipeline: Pipeline) => {
    modal.confirm({
      title: `删除管道「${pipeline.name}」？`,
      content: '删除后该管道的构建历史将无法再从此处访问，此操作不可撤销。',
      okText: '删除',
      okButtonProps: { danger: true },
      cancelText: '取消',
      onOk: () => deleteMut.mutateAsync(pipeline.id),
    });
  };

  const noWrapCell = () => ({ style: { whiteSpace: 'nowrap' as const } });

  const showEditInline = screens.md !== false;

  const columns = [
    {
      title: '名称',
      dataIndex: 'name',
      key: 'name',
      render: (name: string, record: Pipeline) => (
        <Tooltip title={name}>
          <Link
            to={`/pipelines/${record.id}/builds`}
            style={{
              display: 'block',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
              fontWeight: 500,
            }}
          >
            {name}
          </Link>
        </Tooltip>
      ),
    },
    {
      title: '最近构建',
      key: 'last_build',
      width: 175,
      render: (_: unknown, record: Pipeline) => <LastBuildCell build={record.last_build} />,
    },
    {
      title: '版本',
      dataIndex: 'version',
      key: 'version',
      width: 68,
      onHeaderCell: noWrapCell,
      onCell: noWrapCell,
      render: (v: number) => <span className="sm-mono">{v}</span>,
    },
    {
      title: '步骤',
      key: 'steps',
      width: 68,
      onHeaderCell: noWrapCell,
      onCell: noWrapCell,
      render: (_: unknown, record: Pipeline) => record.definition?.steps?.length ?? 0,
    },
    {
      title: '更新时间',
      dataIndex: 'updated_at',
      key: 'updated_at',
      width: 150,
      onHeaderCell: noWrapCell,
      onCell: noWrapCell,
      render: (v: string) => dayjs(v).format('YYYY-MM-DD HH:mm'),
    },
    {
      title: '操作',
      key: 'actions',
      width: showEditInline ? 236 : 186,
      render: (_: unknown, record: Pipeline) => {
        const moreItems: MenuProps['items'] = [
          ...(!showEditInline && canManagePipeline
            ? [
                {
                  key: 'edit',
                  label: '编辑',
                  onClick: () => navigate(`/pipelines/${record.id}/edit`),
                },
              ]
            : []),
          ...(canManagePipeline
            ? [
                {
                  key: 'delete',
                  label: '删除',
                  danger: true,
                  onClick: () => confirmDelete(record),
                },
              ]
            : []),
        ];

        return (
          <Space size={4}>
            {canTriggerBuild && (
              <Button
                size="small"
                type="primary"
                icon={<PlayCircleOutlined />}
                onClick={() => onTrigger(record)}
              >
                触发构建
              </Button>
            )}
            <Button size="small" onClick={() => navigate(`/pipelines/${record.id}/builds`)}>
              历史
            </Button>
            {showEditInline && canManagePipeline && (
              <Button size="small" onClick={() => navigate(`/pipelines/${record.id}/edit`)}>
                编辑
              </Button>
            )}
            {moreItems.length > 0 && (
              <Dropdown menu={{ items: moreItems }} trigger={['click']} placement="bottomRight">
                <Button size="small" icon={<MoreOutlined />} aria-label="更多操作" />
              </Dropdown>
            )}
          </Space>
        );
      },
    },
  ];

  const trimmedKeyword = keyword.trim().toLowerCase();
  const filteredPipelines = (pipelinesData?.items ?? []).filter((p) =>
    trimmedKeyword ? p.name.toLowerCase().includes(trimmedKeyword) : true
  );

  const branchOptions = (branches ?? []).map((b: { name?: string } | string) => {
    const name = typeof b === 'string' ? b : b.name || '';
    return { value: name, label: name };
  });

  return (
    <div>
      {project && (
        <Card size="small" className="sm-glass" style={{ marginBottom: tokens.space.md }}>
          <div
            style={{
              display: 'flex',
              flexWrap: 'wrap',
              justifyContent: 'space-between',
              alignItems: 'flex-start',
              gap: 12,
            }}
          >
            <div style={{ minWidth: 0, flex: '1 1 240px' }}>
              <h2 className="sm-page-title" style={{ margin: 0 }}>
                {project.name}
              </h2>
              {project.description && (
                <Typography.Text type="secondary" style={{ display: 'block', marginTop: 4 }}>
                  {project.description}
                </Typography.Text>
              )}
            </div>
            {canConfigure && (
              <Button icon={<EditOutlined />} onClick={() => setEditProjectOpen(true)}>
                编辑项目
              </Button>
            )}
          </div>
          <div
            style={{
              display: 'flex',
              flexWrap: 'wrap',
              alignItems: 'center',
              gap: 12,
              marginTop: tokens.space.sm,
            }}
          >
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: 6, minWidth: 0, maxWidth: '100%' }}>
              <Typography.Text type="secondary" style={{ flex: 'none' }}>
                仓库
              </Typography.Text>
              <Tooltip title={project.repo_url}>
                <Typography.Link
                  href={project.repo_url}
                  target="_blank"
                  rel="noreferrer"
                  copyable={{ text: project.repo_url }}
                  ellipsis
                  style={{ maxWidth: '100%' }}
                >
                  {project.repo_url}
                </Typography.Link>
              </Tooltip>
            </div>
            <Space size={4} style={{ flex: 'none' }}>
              <Typography.Text type="secondary">默认分支</Typography.Text>
              <Tag bordered={false} style={{ ...tintStyle('gray'), margin: 0 }}>
                {project.default_branch}
              </Tag>
            </Space>
            {project.credential_id && (
              <Tag bordered={false} style={{ ...tintStyle('blue'), margin: 0 }}>
                已关联凭证
              </Tag>
            )}
          </div>
        </Card>
      )}

      {(() => {
        const pipelinesSection = (
          <>
            <div
              style={{
                display: 'flex',
                flexWrap: 'wrap',
                justifyContent: 'space-between',
                alignItems: 'center',
                gap: 12,
                marginBottom: tokens.space.md,
              }}
            >
              <Space wrap size="middle">
                {!canConfigure && (
                  <h3 className="sm-heading" style={{ margin: 0 }}>
                    管道列表
                  </h3>
                )}
                <Input.Search
                  allowClear
                  placeholder="搜索管道"
                  value={keyword}
                  onChange={(e) => setKeyword(e.target.value)}
                  style={{ width: 220 }}
                />
              </Space>
              {canManagePipeline && (
                <Button
                  type="primary"
                  icon={<PlusOutlined />}
                  onClick={() => navigate(`/projects/${projectId}/pipelines/new`)}
                >
                  新建管道
                </Button>
              )}
            </div>

            <Card className="sm-glass" size="small">
              <Table
                rowKey="id"
                tableLayout="fixed"
                scroll={{ x: 860 }}
                columns={columns}
                dataSource={filteredPipelines}
                loading={isLoading}
                locale={{
                  emptyText: trimmedKeyword ? (
                    <Empty description="没有匹配的管道" />
                  ) : (
                    <Empty description="还没有管道">
                      {canManagePipeline && (
                        <Button
                          type="primary"
                          icon={<PlusOutlined />}
                          onClick={() => navigate(`/projects/${projectId}/pipelines/new`)}
                        >
                          新建管道
                        </Button>
                      )}
                    </Empty>
                  ),
                }}
                pagination={{
                  current: page,
                  pageSize: 20,
                  total: pipelinesData?.total ?? 0,
                  hideOnSinglePage: true,
                  onChange: (p) => setPage(p),
                  showTotal: (t) => `共 ${t} 条`,
                }}
              />
            </Card>
          </>
        );

        if (!projectId) {
          return pipelinesSection;
        }
        const tabItems = [
          { key: 'pipelines', label: '管道列表', children: pipelinesSection },
          {
            key: 'schedules',
            label: '定时触发',
            children: (
              <ProjectSchedulesPanel
                projectId={projectId}
                pipelines={pipelinesData?.items ?? []}
                canManagePipeline={canManagePipeline}
                canTriggerBuild={canTriggerBuild}
              />
            ),
          },
          ...(canConfigure
            ? [
                {
                  key: 'permissions',
                  label: '权限矩阵',
                  children: <ProjectPermissionsPanel projectId={projectId} />,
                },
              ]
            : []),
        ];
        return <Tabs defaultActiveKey="pipelines" items={tabItems} />;
      })()}

      <ProjectFormModal
        open={editProjectOpen}
        project={project}
        onClose={() => setEditProjectOpen(false)}
      />

      {/* 触发构建 Modal — 含分支选择与参数说明 */}
      <Modal
        title={`触发构建：${triggerTarget?.name ?? ''}`}
        open={!!triggerTarget}
        onOk={() => triggerForm.submit()}
        onCancel={() => setTriggerTarget(null)}
        confirmLoading={triggerMut.isPending}
        okText="触发"
        cancelText="取消"
        destroyOnClose
      >
        <Form form={triggerForm} layout="vertical" onFinish={submitTrigger}>
          {triggerPreflightLoading && (
            <div style={{ marginBottom: 12 }}>
              <Spin size="small" /> <Typography.Text type="secondary" style={{ fontSize: 12 }}>正在检查目标环境与镜像就绪状态…</Typography.Text>
            </div>
          )}
          {!triggerPreflightLoading && triggerPreflight?.warnings && triggerPreflight.warnings.length > 0 && (
            <Alert
              type="warning"
              showIcon
              style={{ marginBottom: 12 }}
              message={`触发前风险提示（环境：${triggerPreflight.environment?.name || '默认'}）`}
              description={
                <ul style={{ margin: '4px 0 0 18px', padding: 0, fontSize: 12 }}>
                  {triggerPreflight.warnings.map((w) => (
                    <li key={w}>{w}</li>
                  ))}
                </ul>
              }
            />
          )}
          <Form.Item
            name="branch"
            label="分支"
            rules={[{ required: true, message: '请选择或输入分支' }]}
            extra={branchesError ? '无法获取远端分支，可直接输入分支名' : undefined}
          >
            <AutoComplete
              allowClear
              placeholder="选择或输入分支"
              options={branchOptions}
              filterOption={(input, option) =>
                (option?.value ?? '').toString().toLowerCase().includes(input.toLowerCase())
              }
              notFoundContent={branchesLoading ? <Spin size="small" /> : undefined}
            />
          </Form.Item>
          {(triggerTarget?.definition?.params ?? []).map(renderParamField)}
          <button type="submit" hidden />
        </Form>
      </Modal>
    </div>
  );
};

export default PipelineDetail;
