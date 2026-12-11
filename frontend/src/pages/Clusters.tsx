import React, { useState } from 'react';
import {
  Alert,
  Button,
  Card,
  Descriptions,
  Drawer,
  Empty,
  Form,
  Input,
  Modal,
  Popconfirm,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from 'antd';
import {
  ApiOutlined,
  CheckCircleOutlined,
  ClusterOutlined,
  DeleteOutlined,
  DownloadOutlined,
  EditOutlined,
  EyeOutlined,
  LinkOutlined,
  PlusOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  createCluster,
  deleteCluster,
  getClusterCapabilities,
  getClusterPipelineImages,
  getClusterReferences,
  getClusters,
  prepullClusterImages,
  testCluster,
  testDraftCluster,
  updateCluster,
} from '../api/clusters';
import { getCredentials } from '../api/credentials';
import { getHosts } from '../api/hosts';
import { getRegistries } from '../api/registries';
import { useAuth } from '../hooks/useAuth';
import type {
  AssetReferencesResponse,
  ClusterKind,
  ClusterRole,
  ContainerCluster,
  EnvPipelineImagesResult,
  TestContainerClusterResult,
} from '../types';

const ROLE_LABELS: Record<ClusterRole, string> = {
  build_runner: '构建集群 (build_runner)',
  deploy_target: '部署目标 (deploy_target)',
};

const Clusters: React.FC = () => {
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManage = hasGlobalPerm('cluster.manage');

  const [kindFilter, setKindFilter] = useState<ClusterKind | undefined>();
  const [roleFilter, setRoleFilter] = useState<ClusterRole | undefined>();
  const [searchQ, setSearchQ] = useState('');

  const [modalOpen, setModalOpen] = useState(false);
  const [editing, setEditing] = useState<ContainerCluster | null>(null);
  const [draftResult, setDraftResult] = useState<TestContainerClusterResult | null>(null);
  const [testingDraft, setTestingDraft] = useState(false);
  const [diagCluster, setDiagCluster] = useState<ContainerCluster | null>(null);
  const [imagesModalData, setImagesModalData] = useState<EnvPipelineImagesResult | null>(null);
  const [refTarget, setRefTarget] = useState<AssetReferencesResponse | null>(null);
  const [form] = Form.useForm();

  const kindWatch = Form.useWatch('kind', form) as ClusterKind | undefined;
  const authModeWatch = Form.useWatch('auth_mode', form) as string | undefined;
  const wsModeWatch = Form.useWatch('workspace_mode', form) as string | undefined;

  const { data: caps } = useQuery({
    queryKey: ['cluster-capabilities'],
    queryFn: getClusterCapabilities,
  });

  const { data: clusters, isLoading } = useQuery({
    queryKey: ['clusters', kindFilter, roleFilter, searchQ],
    queryFn: () =>
      getClusters({
        kind: kindFilter,
        role: roleFilter,
        q: searchQ.trim() || undefined,
      }),
  });

  const { data: allCreds } = useQuery({
    queryKey: ['credentials-cluster-all'],
    queryFn: () => getCredentials(1, 200),
    enabled: modalOpen,
  });

  const { data: ociRegistries } = useQuery({
    queryKey: ['registries-oci'],
    queryFn: () => getRegistries({ kind: 'oci' }),
    enabled: modalOpen,
  });

  const { data: sshHosts } = useQuery({
    queryKey: ['hosts-all'],
    queryFn: () => getHosts(),
    enabled: modalOpen,
  });

  const saveMut = useMutation({
    mutationFn: async (v: Record<string, any>) => {
      const allowed_namespaces = String(v.allowed_namespaces_text || '')
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean);
      const workspace_mode = v.workspace_mode || 'local_hostpath';
      let workspace_config: Record<string, unknown> = {};
      if (workspace_mode === 'object_store') {
        workspace_config = {
          endpoint: v.s3_endpoint,
          region: v.s3_region || 'us-east-1',
          bucket: v.s3_bucket,
          prefix: v.s3_prefix || 'builds/',
          credential_id: v.s3_credential_id || null,
          force_path_style: v.s3_force_path_style ?? true,
          tls_verify: v.s3_tls_verify ?? true,
          sync_image: v.s3_sync_image || 'alpine:3.19',
        };
      } else if (workspace_mode === 'kube_pvc') {
        workspace_config = {
          pvc_mode: v.pvc_mode || 'dynamic_per_build',
          storage_class: v.pvc_storage_class || '',
          access_mode: 'ReadWriteMany',
          size: v.pvc_size || '10Gi',
          existing_pvc_name: v.pvc_existing_name || '',
        };
      }
      const payload = {
        name: v.name,
        kind: v.kind,
        description: v.description || '',
        docker_host: v.docker_host || null,
        auth_mode: v.auth_mode || 'none',
        runtime_adapter: v.runtime_adapter || 'auto',
        credential_id: v.credential_id || null,
        ssh_host_id: v.ssh_host_id || null,
        default_registry_id: v.default_registry_id || null,
        registries: (v.registry_ids || []).map((rid: string, idx: number) => ({
          registry_id: rid,
          repo_prefix: '',
          priority: (idx + 1) * 100,
        })),
        roles: v.roles || ['build_runner', 'deploy_target'],
        env_tag: v.env_tag || 'dev',
        allowed_namespaces,
        scope: 'global' as const,
        workspace_mode,
        workspace_config,
        k8s_namespace: v.k8s_namespace || null,
        enabled: v.enabled ?? true,
        is_default: v.is_default ?? false,
      };
      return editing ? updateCluster(editing.id, payload) : createCluster(payload);
    },
    onSuccess: () => {
      message.success(editing ? '容器集群已更新' : '容器集群已创建');
      queryClient.invalidateQueries({ queryKey: ['clusters'] });
      queryClient.invalidateQueries({ queryKey: ['cluster-capabilities'] });
      setModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const testMut = useMutation({
    mutationFn: testCluster,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ['clusters'] });
      if (res.ok) message.success(res.message);
      else message.error(res.message);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const prepullMut = useMutation({
    mutationFn: ({ id, images }: { id: string; images?: string[] }) => prepullClusterImages(id, images),
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ['clusters'] });
      if (res.ok) message.success(res.message);
      else message.warning(res.message);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: ({ id, force }: { id: string; force?: boolean }) => deleteCluster(id, force),
    onSuccess: () => {
      message.success('容器集群已删除');
      queryClient.invalidateQueries({ queryKey: ['clusters'] });
      queryClient.invalidateQueries({ queryKey: ['cluster-capabilities'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const openCreate = () => {
    setEditing(null);
    setDraftResult(null);
    form.resetFields();
    form.setFieldsValue({
      kind: 'kubernetes',
      auth_mode: 'kubeconfig',
      runtime_adapter: 'auto',
      roles: ['build_runner', 'deploy_target'],
      env_tag: 'dev',
      workspace_mode: 'local_hostpath',
      pvc_mode: 'dynamic_per_build',
      pvc_size: '10Gi',
      s3_region: 'us-east-1',
      s3_prefix: 'builds/',
      s3_force_path_style: true,
      s3_tls_verify: true,
      enabled: true,
      is_default: false,
    });
    setModalOpen(true);
  };

  const openCreateInCluster = () => {
    setEditing(null);
    setDraftResult(null);
    form.resetFields();
    form.setFieldsValue({
      name: 'in-cluster',
      kind: 'in_cluster_kubernetes',
      auth_mode: 'service_account',
      runtime_adapter: 'auto',
      roles: ['build_runner', 'deploy_target'],
      env_tag: 'default',
      workspace_mode: 'local_hostpath',
      pvc_mode: 'dynamic_per_build',
      pvc_size: '10Gi',
      s3_region: 'us-east-1',
      s3_prefix: 'builds/',
      s3_force_path_style: true,
      s3_tls_verify: true,
      enabled: true,
      is_default: true,
    });
    setModalOpen(true);
  };

  const openEdit = (c: ContainerCluster) => {
    setEditing(c);
    setDraftResult(null);
    const ws = c.workspace_config || {};
    form.setFieldsValue({
      name: c.name,
      kind: c.kind,
      description: c.description,
      docker_host: c.docker_host,
      auth_mode: c.auth_mode || 'none',
      runtime_adapter: c.runtime_adapter || 'auto',
      credential_id: c.credential_id || undefined,
      ssh_host_id: c.ssh_host_id || undefined,
      default_registry_id: c.default_registry_id || undefined,
      registry_ids: (c.registries || []).map((r) => r.registry_id),
      roles: c.roles,
      env_tag: c.env_tag,
      allowed_namespaces_text: c.allowed_namespaces.join(', '),
      workspace_mode: c.workspace_mode || 'local_hostpath',
      s3_endpoint: ws.endpoint,
      s3_region: ws.region || 'us-east-1',
      s3_bucket: ws.bucket,
      s3_prefix: ws.prefix || 'builds/',
      s3_credential_id: ws.credential_id || undefined,
      s3_force_path_style: ws.force_path_style ?? true,
      s3_tls_verify: ws.tls_verify ?? true,
      s3_sync_image: ws.sync_image || 'alpine:3.19',
      pvc_mode: ws.pvc_mode || 'dynamic_per_build',
      pvc_storage_class: ws.storage_class || '',
      pvc_size: ws.size || '10Gi',
      pvc_existing_name: ws.existing_pvc_name || '',
      k8s_namespace: c.k8s_namespace,
      enabled: c.enabled ?? true,
      is_default: c.is_default,
    });
    setModalOpen(true);
  };

  const handleTestDraft = async () => {
    const v = await form.validateFields(['kind']);
    setTestingDraft(true);
    try {
      const wsMode = form.getFieldValue('workspace_mode') || 'local_hostpath';
      let wsCfg: Record<string, unknown> = {};
      if (wsMode === 'object_store') {
        wsCfg = {
          endpoint: form.getFieldValue('s3_endpoint'),
          region: form.getFieldValue('s3_region') || 'us-east-1',
          bucket: form.getFieldValue('s3_bucket'),
          prefix: form.getFieldValue('s3_prefix') || 'builds/',
          credential_id: form.getFieldValue('s3_credential_id') || null,
          force_path_style: form.getFieldValue('s3_force_path_style') ?? true,
          tls_verify: form.getFieldValue('s3_tls_verify') ?? true,
        };
      } else if (wsMode === 'kube_pvc') {
        wsCfg = {
          pvc_mode: form.getFieldValue('pvc_mode') || 'dynamic_per_build',
          storage_class: form.getFieldValue('pvc_storage_class') || '',
          existing_pvc_name: form.getFieldValue('pvc_existing_name') || '',
        };
      }
      const res = await testDraftCluster({
        kind: v.kind,
        docker_host: form.getFieldValue('docker_host') || null,
        auth_mode: form.getFieldValue('auth_mode') || 'none',
        runtime_adapter: form.getFieldValue('runtime_adapter') || 'auto',
        credential_id: form.getFieldValue('credential_id') || null,
        ssh_host_id: form.getFieldValue('ssh_host_id') || null,
        default_registry_id: form.getFieldValue('default_registry_id') || null,
        allowed_namespaces: String(form.getFieldValue('allowed_namespaces_text') || '')
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        workspace_mode: wsMode,
        workspace_config: wsCfg,
        k8s_namespace: form.getFieldValue('k8s_namespace') || null,
      });
      setDraftResult(res);
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '探测失败');
    } finally {
      setTestingDraft(false);
    }
  };

  return (
    <Space direction="vertical" size={16} style={{ width: '100%' }}>
      {caps && (
        <Alert
          type={caps.effective_default === 'none' ? 'warning' : 'info'}
          showIcon
          message={caps.default_tier_description}
          action={
            caps.kubernetes && !caps.has_in_cluster_record && canManage ? (
              <Button size="small" type="primary" onClick={openCreateInCluster}>
                登记当前宿主集群
              </Button>
            ) : undefined
          }
        />
      )}

      <Card
        title={
          <Space>
            <ClusterOutlined />
            <span>容器集群与算力资源池</span>
          </Space>
        }
        extra={
          <Space wrap>
            <Select
              allowClear
              placeholder="集群类型"
              style={{ width: 150 }}
              value={kindFilter}
              onChange={setKindFilter}
              options={[
                { value: 'in_cluster_kubernetes', label: '本集群 K8s' },
                { value: 'kubernetes', label: '外部 K8s 集群' },
                { value: 'docker_host', label: 'Docker / Podman 节点' },
              ]}
            />
            <Select
              allowClear
              placeholder="角色过滤"
              style={{ width: 140 }}
              value={roleFilter}
              onChange={setRoleFilter}
              options={[
                { value: 'build_runner', label: 'build_runner' },
                { value: 'deploy_target', label: 'deploy_target' },
              ]}
            />
            <Input.Search
              allowClear
              placeholder="搜索集群名称"
              style={{ width: 200 }}
              onSearch={setSearchQ}
              onChange={(e) => {
                if (!e.target.value) setSearchQ('');
              }}
            />
            {canManage && (
              <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
                登记集群
              </Button>
            )}
          </Space>
        }
      >
        <Table
          rowKey="id"
          loading={isLoading}
          dataSource={clusters || []}
          pagination={{ pageSize: 15 }}
          columns={[
            {
              title: '名称',
              dataIndex: 'name',
              key: 'name',
              render: (name: string, r: ContainerCluster) => (
                <Space wrap>
                  <strong>{name}</strong>
                  {r.kind === 'in_cluster_kubernetes' && <Tag color="gold">内建主集群</Tag>}
                  {r.is_default && <Tag color="green">默认构建</Tag>}
                  {!r.enabled && <Tag color="red">已停用</Tag>}
                </Space>
              ),
            },
            {
              title: '类型 / 工作区',
              key: 'kind',
              render: (_: unknown, r: ContainerCluster) => (
                <Space direction="vertical" size={0}>
                  <Space>
                    <Tag color="blue">{r.kind}</Tag>
                    <Tag>{r.env_tag}</Tag>
                  </Space>
                  <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                    workspace: {r.workspace_mode}
                  </Typography.Text>
                </Space>
              ),
            },
            {
              title: '角色与命名空间约束',
              key: 'roles',
              render: (_: unknown, r: ContainerCluster) => (
                <Space direction="vertical" size={2}>
                  <Space wrap>
                    {r.roles.map((role) => (
                      <Tag key={role} color={role === 'build_runner' ? 'cyan' : 'purple'}>
                        {role}
                      </Tag>
                    ))}
                  </Space>
                  {r.allowed_namespaces.length > 0 && (
                    <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                      白名单 NS: {r.allowed_namespaces.join(', ')}
                    </Typography.Text>
                  )}
                </Space>
              ),
            },
            {
              title: '默认仓库与探测状态',
              key: 'status',
              render: (_: unknown, r: ContainerCluster) => (
                <Space wrap>
                  {r.default_registry_name && <Tag color="geekblue">{r.default_registry_name}</Tag>}
                  {r.last_test_ok == null ? (
                    <Tag>未探测</Tag>
                  ) : (
                    <Tag color={r.last_test_ok ? 'success' : 'error'}>
                      {r.last_test_ok ? '就绪' : '异常'}
                    </Tag>
                  )}
                </Space>
              ),
            },
            {
              title: '操作',
              key: 'actions',
              width: 340,
              render: (_: unknown, r: ContainerCluster) => (
                <Space wrap>
                  <Button size="small" icon={<EyeOutlined />} onClick={() => setDiagCluster(r)}>
                    诊断
                  </Button>
                  <Button
                    size="small"
                    icon={<DownloadOutlined />}
                    onClick={async () =>
                      setImagesModalData(
                        await getClusterPipelineImages(r.id).catch((e) => {
                          message.error(e.message);
                          return null;
                        })
                      )
                    }
                  >
                    镜像清单
                  </Button>
                  <Button
                    size="small"
                    icon={<LinkOutlined />}
                    onClick={async () =>
                      setRefTarget(
                        await getClusterReferences(r.id).catch((e) => {
                          message.error(e.message);
                          return null;
                        })
                      )
                    }
                  >
                    引用
                  </Button>
                  {canManage && (
                    <Button
                      size="small"
                      icon={<ApiOutlined />}
                      loading={testMut.isPending}
                      onClick={() => testMut.mutate(r.id)}
                    >
                      探测
                    </Button>
                  )}
                  {canManage && (
                    <Button size="small" icon={<EditOutlined />} onClick={() => openEdit(r)} />
                  )}
                  {canManage && (
                    <Popconfirm
                      title={`确定删除容器集群「${r.name}」？`}
                      onConfirm={() => deleteMut.mutate({ id: r.id })}
                    >
                      <Button size="small" danger icon={<DeleteOutlined />} />
                    </Popconfirm>
                  )}
                </Space>
              ),
            },
          ]}
        />
      </Card>

      <Modal
        title={editing ? `编辑容器集群：${editing.name}` : '登记容器集群'}
        open={modalOpen}
        width={760}
        onCancel={() => setModalOpen(false)}
        footer={[
          <Button key="test" icon={<ApiOutlined />} loading={testingDraft} onClick={handleTestDraft}>
            连通与后端预检
          </Button>,
          <Button key="cancel" onClick={() => setModalOpen(false)}>
            取消
          </Button>,
          <Button
            key="ok"
            type="primary"
            loading={saveMut.isPending}
            onClick={() => form.validateFields().then((v) => saveMut.mutate(v))}
          >
            保存
          </Button>,
        ]}
      >
        {draftResult && (
          <Alert
            style={{ marginBottom: 12 }}
            type={draftResult.ok ? 'success' : 'error'}
            showIcon
            message={draftResult.message}
          />
        )}
        <Form form={form} layout="vertical">
          <Space style={{ width: '100%' }} size={12}>
            <Form.Item name="name" label="集群名称" rules={[{ required: true }]} style={{ flex: 1 }}>
              <Input placeholder="k8s-prod-01" />
            </Form.Item>
            <Form.Item name="kind" label="集群类型" rules={[{ required: true }]} style={{ flex: 1 }}>
              <Select
                disabled={editing?.kind === 'in_cluster_kubernetes'}
                onChange={(val: ClusterKind) => {
                  setDraftResult(null);
                  if (val === 'in_cluster_kubernetes') {
                    form.setFieldsValue({
                      auth_mode: 'service_account',
                      runtime_adapter: 'auto',
                      credential_id: undefined,
                      ssh_host_id: undefined,
                      docker_host: undefined,
                    });
                  } else if (val === 'kubernetes') {
                    form.setFieldsValue({
                      auth_mode: 'kubeconfig',
                      runtime_adapter: 'auto',
                      ssh_host_id: undefined,
                      docker_host: undefined,
                    });
                  } else {
                    form.setFieldsValue({
                      auth_mode: 'local',
                      k8s_namespace: undefined,
                    });
                  }
                }}
                options={[
                  {
                    value: 'in_cluster_kubernetes',
                    label: !caps?.kubernetes
                      ? 'in_cluster_kubernetes（当前非集群内环境，不可用）'
                      : caps?.has_in_cluster_record && editing?.kind !== 'in_cluster_kubernetes'
                      ? 'in_cluster_kubernetes（当前宿主 K8s · 已登记）'
                      : 'in_cluster_kubernetes（当前宿主 K8s · ServiceAccount）',
                    disabled: !editing
                      ? !caps?.kubernetes || !!caps?.has_in_cluster_record
                      : editing.kind !== 'in_cluster_kubernetes',
                  },
                  { value: 'kubernetes', label: 'kubernetes（外部集群 kubeconfig）' },
                  { value: 'docker_host', label: 'docker_host（Docker / Podman 节点）' },
                ]}
              />
            </Form.Item>
          </Space>

          <Space style={{ width: '100%' }} size={12}>
            <Form.Item name="roles" label="集群角色" rules={[{ required: true }]} style={{ flex: 2 }}>
              <Select
                mode="multiple"
                options={(Object.keys(ROLE_LABELS) as ClusterRole[]).map((role) => ({
                  value: role,
                  label: ROLE_LABELS[role],
                }))}
              />
            </Form.Item>
            <Form.Item name="env_tag" label="环境标签" style={{ flex: 1 }}>
              <Select
                options={[
                  { value: 'default', label: 'default' },
                  { value: 'dev', label: 'dev' },
                  { value: 'staging', label: 'staging' },
                  { value: 'prod', label: 'prod' },
                ]}
              />
            </Form.Item>
          </Space>

          {kindWatch === 'docker_host' && (
            <>
              <Space style={{ width: '100%' }} size={12}>
                <Form.Item name="auth_mode" label="Docker 连接认证模式" style={{ flex: 1 }}>
                  <Select
                    options={[
                      { value: 'local', label: 'local（控制面本地 Docker Socket）' },
                      { value: 'ssh_host', label: 'ssh_host（复用主机台账）' },
                      { value: 'ssh', label: 'ssh（手工地址 + SSH 凭证）' },
                      { value: 'tls', label: 'tls（TCP + mTLS 凭证）' },
                      { value: 'none', label: 'none（TCP 无认证）' },
                    ]}
                  />
                </Form.Item>
                <Form.Item name="runtime_adapter" label="运行时通道" style={{ flex: 1 }}>
                  <Select
                    options={[
                      { value: 'auto', label: 'auto' },
                      { value: 'docker_socket', label: 'docker_socket' },
                      { value: 'ssh_cli_docker', label: 'ssh_cli_docker' },
                      { value: 'ssh_cli_podman', label: 'ssh_cli_podman' },
                    ]}
                  />
                </Form.Item>
              </Space>

              {authModeWatch === 'ssh_host' && (
                <Form.Item name="ssh_host_id" label="关联 SSH 主机" rules={[{ required: true }]}>
                  <Select
                    placeholder="选择已登记的 SSH 主机"
                    options={(sshHosts || []).map((h) => ({
                      value: h.id,
                      label: `${h.name} (${h.username}@${h.address}:${h.port})`,
                    }))}
                  />
                </Form.Item>
              )}

              {authModeWatch && !['local', 'ssh_host'].includes(authModeWatch) && (
                <Form.Item name="docker_host" label="DOCKER_HOST 地址" rules={[{ required: true }]}>
                  <Input placeholder="ssh://root@10.0.1.20:22 或 tcp://10.0.1.20:2376" />
                </Form.Item>
              )}

              {authModeWatch && !['local', 'none', 'ssh_host'].includes(authModeWatch) && (
                <Form.Item name="credential_id" label="认证凭证" rules={[{ required: true }]}>
                  <Select
                    options={(allCreds?.items || []).map((c) => ({
                      value: c.id,
                      label: `${c.name} (${c.cred_type})`,
                    }))}
                  />
                </Form.Item>
              )}
            </>
          )}

          {kindWatch === 'in_cluster_kubernetes' && (
            <Alert
              type="info"
              showIcon
              style={{ marginBottom: 12 }}
              message="将使用当前 SunMao Pod 挂载的 ServiceAccount 自动认证宿主 Kubernetes 集群，无需选择 Kubeconfig 凭据。"
            />
          )}

          {kindWatch === 'kubernetes' && (
            <Form.Item name="credential_id" label="Kubeconfig 凭证" rules={[{ required: true }]}>
              <Select
                placeholder="选择 kubeconfig 凭证"
                options={(allCreds?.items || [])
                  .filter((c) => c.capabilities?.includes('kubeconfig'))
                  .map((c) => ({ value: c.id, label: `${c.name} (${c.scope})` }))}
              />
            </Form.Item>
          )}

          {(kindWatch === 'kubernetes' || kindWatch === 'in_cluster_kubernetes') && (
            <>
              <Space style={{ width: '100%' }} size={12}>
                <Form.Item name="k8s_namespace" label="默认构建命名空间" style={{ flex: 1 }}>
                  <Input placeholder="留空使用平台工具链 build_namespace" />
                </Form.Item>
                <Form.Item
                  name="allowed_namespaces_text"
                  label="deploy_target 允许命名空间白名单（逗号分隔）"
                  style={{ flex: 2 }}
                >
                  <Input placeholder="dev, staging（留空表示不限制）" />
                </Form.Item>
              </Space>

              <Form.Item name="workspace_mode" label="跨步骤共享工作区后端 (WorkspaceBackend)">
                <Select
                  options={[
                    { value: 'local_hostpath', label: 'local_hostpath（本集群节点宿主路径 + nodeName 亲和）' },
                    { value: 'object_store', label: 'object_store（S3 / MinIO 对象存储中转）' },
                    { value: 'kube_pvc', label: 'kube_pvc（Kubernetes RWX PVC 共享）' },
                  ]}
                />
              </Form.Item>

              {wsModeWatch === 'object_store' && (
                <Card size="small" title="S3 / MinIO 对象存储配置" style={{ marginBottom: 12 }}>
                  <Space style={{ width: '100%' }} size={12}>
                    <Form.Item name="s3_endpoint" label="Endpoint URL" rules={[{ required: true }]} style={{ flex: 2 }}>
                      <Input placeholder="https://minio.corp.local:9000" />
                    </Form.Item>
                    <Form.Item name="s3_bucket" label="Bucket" rules={[{ required: true }]} style={{ flex: 1 }}>
                      <Input placeholder="sunmao-workspaces" />
                    </Form.Item>
                  </Space>
                  <Space style={{ width: '100%' }} size={12}>
                    <Form.Item name="s3_region" label="Region" style={{ flex: 1 }}>
                      <Input />
                    </Form.Item>
                    <Form.Item name="s3_prefix" label="Prefix" style={{ flex: 1 }}>
                      <Input />
                    </Form.Item>
                    <Form.Item name="s3_credential_id" label="S3 凭证" rules={[{ required: true }]} style={{ flex: 2 }}>
                      <Select
                        placeholder="选择 S3/MinIO 凭证"
                        options={(allCreds?.items || []).map((c) => ({
                          value: c.id,
                          label: `${c.name} (${c.cred_type})`,
                        }))}
                      />
                    </Form.Item>
                  </Space>
                </Card>
              )}

              {wsModeWatch === 'kube_pvc' && (
                <Card size="small" title="Kubernetes RWX PVC 配置" style={{ marginBottom: 12 }}>
                  <Space style={{ width: '100%' }} size={12}>
                    <Form.Item name="pvc_mode" label="PVC 模式" style={{ flex: 1 }}>
                      <Select
                        options={[
                          { value: 'dynamic_per_build', label: 'dynamic_per_build（按次动态申请与回收）' },
                          { value: 'shared_static', label: 'shared_static（复用已绑定的共享 RWX PVC）' },
                        ]}
                      />
                    </Form.Item>
                    <Form.Item name="pvc_storage_class" label="StorageClass" style={{ flex: 1 }}>
                      <Input placeholder="nfs-csi" />
                    </Form.Item>
                    <Form.Item name="pvc_size" label="容量大小" style={{ flex: 1 }}>
                      <Input placeholder="10Gi" />
                    </Form.Item>
                  </Space>
                  <Form.Item name="pvc_existing_name" label="已存在 RWX PVC 名称（shared_static 时必填）">
                    <Input placeholder="sunmao-shared-workspace" />
                  </Form.Item>
                </Card>
              )}
            </>
          )}

          <Space style={{ width: '100%' }} size={12}>
            <Form.Item name="default_registry_id" label="默认推送制品仓 (OCI)" style={{ flex: 1 }}>
              <Select
                allowClear
                placeholder="选择 OCI 制品仓库"
                options={(ociRegistries || []).map((r) => ({
                  value: r.id,
                  label: `${r.name} (${r.endpoint})`,
                }))}
              />
            </Form.Item>
            <Form.Item name="registry_ids" label="关联制品仓库列表" style={{ flex: 1 }}>
              <Select
                mode="multiple"
                allowClear
                options={(ociRegistries || []).map((r) => ({
                  value: r.id,
                  label: `${r.name} (${r.endpoint})`,
                }))}
              />
            </Form.Item>
          </Space>

          <Space size={24}>
            <Form.Item name="enabled" valuePropName="checked" label="启用">
              <Switch />
            </Form.Item>
            <Form.Item name="is_default" valuePropName="checked" label="设为同档默认构建集群">
              <Switch />
            </Form.Item>
          </Space>
          <Form.Item name="description" label="备注">
            <Input.TextArea rows={2} />
          </Form.Item>
        </Form>
      </Modal>

      <Drawer
        title={diagCluster ? `集群诊断与预检明细：${diagCluster.name}` : '诊断详情'}
        open={!!diagCluster}
        width={760}
        onClose={() => setDiagCluster(null)}
        extra={
          diagCluster &&
          canManage &&
          diagCluster.kind === 'docker_host' && (
            <Button
              icon={<DownloadOutlined />}
              loading={prepullMut.isPending}
              onClick={() => prepullMut.mutate({ id: diagCluster.id })}
            >
              预拉取缺失镜像
            </Button>
          )
        }
      >
        {diagCluster && (
          <Space direction="vertical" style={{ width: '100%' }} size={16}>
            <Descriptions size="small" column={2} bordered>
              <Descriptions.Item label="类型">{diagCluster.kind}</Descriptions.Item>
              <Descriptions.Item label="工作区">{diagCluster.workspace_mode}</Descriptions.Item>
              <Descriptions.Item label="最近状态">
                {diagCluster.last_test_ok == null
                  ? '未探测'
                  : diagCluster.last_test_ok
                  ? '通过'
                  : '失败'}
              </Descriptions.Item>
              <Descriptions.Item label="检测运行时">
                {diagCluster.detected_runtime || '-'}
              </Descriptions.Item>
            </Descriptions>

            {diagCluster.last_test_message && (
              <Alert
                type={diagCluster.last_test_ok ? 'success' : 'error'}
                message={diagCluster.last_test_message}
                showIcon
              />
            )}

            <Typography.Title level={5}>连通 / RBAC / 工作区检查项</Typography.Title>
            <Table
              size="small"
              rowKey="key"
              pagination={false}
              dataSource={diagCluster.last_test_details?.checks || []}
              columns={[
                { title: '检查项', dataIndex: 'label', key: 'label' },
                {
                  title: '状态',
                  dataIndex: 'status',
                  key: 'status',
                  width: 90,
                  render: (st: string) => (
                    <Tag color={st === 'ok' ? 'success' : st === 'warn' ? 'warning' : 'error'}>
                      {st}
                    </Tag>
                  ),
                },
                { title: '详情', dataIndex: 'detail', key: 'detail' },
              ]}
            />

            {(diagCluster.last_test_details?.image_checks?.length || 0) > 0 && (
              <>
                <Typography.Title level={5}>镜像可用性预检</Typography.Title>
                <Table
                  size="small"
                  rowKey="image"
                  pagination={false}
                  dataSource={diagCluster.last_test_details?.image_checks || []}
                  columns={[
                    { title: '原始镜像', dataIndex: 'image', key: 'image' },
                    { title: '解析目标', dataIndex: 'resolved_image', key: 'resolved_image' },
                    {
                      title: '状态',
                      dataIndex: 'status',
                      key: 'status',
                      width: 130,
                      render: (st: string) => (
                        <Tag
                          icon={<CheckCircleOutlined />}
                          color={
                            st === 'READY' || st === 'PULLABLE'
                              ? 'success'
                              : st === 'SKIPPED'
                              ? 'default'
                              : 'error'
                          }
                        >
                          {st}
                        </Tag>
                      ),
                    },
                    { title: '说明', dataIndex: 'detail', key: 'detail' },
                  ]}
                />
              </>
            )}
          </Space>
        )}
      </Drawer>

      <Modal
        title={imagesModalData ? `关联流水线镜像汇总：${imagesModalData.environment_name}` : '镜像汇总'}
        open={!!imagesModalData}
        width={760}
        onCancel={() => setImagesModalData(null)}
        footer={null}
      >
        {imagesModalData && (
          <Space direction="vertical" style={{ width: '100%' }} size={12}>
            <Alert
              type="info"
              message={`共匹配 ${imagesModalData.pipeline_count} 条流水线，静态依赖镜像 ${imagesModalData.static_images.length} 个`}
              showIcon
            />
            <Table
              size="small"
              rowKey="resolved_image"
              pagination={false}
              dataSource={imagesModalData.static_images}
              columns={[
                { title: '镜像', dataIndex: 'resolved_image', key: 'resolved_image' },
                { title: '引用流水线', key: 'pipelines', render: (_: unknown, r) => r.pipelines.join(', ') },
                { title: '缓存状态', dataIndex: 'cached_status', key: 'cached_status', render: (v) => v || '-' },
              ]}
            />
            {imagesModalData.offline_export_script && (
              <Input.TextArea rows={4} readOnly value={imagesModalData.offline_export_script} />
            )}
          </Space>
        )}
      </Modal>

      <Modal
        title={refTarget ? `引用关系：${refTarget.resource_name}` : '引用关系'}
        open={!!refTarget}
        onCancel={() => setRefTarget(null)}
        footer={null}
      >
        {refTarget &&
          (refTarget.references.length === 0 ? (
            <Empty description="暂无流水线静态引用" />
          ) : (
            <Space direction="vertical">
              {refTarget.references.map((item) => (
                <Tag key={`${item.kind}-${item.id}`} color="blue">
                  {item.kind}: {item.name} {item.detail ? `(${item.detail})` : ''}
                </Tag>
              ))}
            </Space>
          ))}
      </Modal>
    </Space>
  );
};

export default Clusters;
