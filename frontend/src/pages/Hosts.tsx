import React, { useState } from 'react';
import {
  Alert,
  Button,
  Card,
  Empty,
  Form,
  Input,
  InputNumber,
  Modal,
  Popconfirm,
  Select,
  Space,
  Table,
  Tabs,
  Tag,
  Typography,
  message,
} from 'antd';
import {
  ApiOutlined,
  CloudUploadOutlined,
  DeleteOutlined,
  DesktopOutlined,
  EditOutlined,
  LinkOutlined,
  PlusOutlined,
} from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  createHost,
  createHostGroup,
  deleteHost,
  deleteHostGroup,
  getHostGroupReferences,
  getHostGroups,
  getHostReferences,
  getHosts,
  promoteHostToDockerCluster,
  testDraftHost,
  testHost,
  testHostGroup,
  updateHost,
  updateHostGroup,
} from '../api/hosts';
import { getCredentials } from '../api/credentials';
import { useAuth } from '../hooks/useAuth';
import type {
  AssetReferencesResponse,
  SshHost,
  SshHostGroup,
  TestSshHostGroupResult,
  TestSshHostResult,
} from '../types';

const Hosts: React.FC = () => {
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManageHost = hasGlobalPerm('host.manage');
  const canManageCluster = hasGlobalPerm('cluster.manage');

  const [searchQ, setSearchQ] = useState('');
  const [hostModalOpen, setHostModalOpen] = useState(false);
  const [editingHost, setEditingHost] = useState<SshHost | null>(null);
  const [draftHostProbe, setDraftHostProbe] = useState<TestSshHostResult | null>(null);
  const [testingDraft, setTestingDraft] = useState(false);
  const [hostForm] = Form.useForm();

  const [groupModalOpen, setGroupModalOpen] = useState(false);
  const [editingGroup, setEditingGroup] = useState<SshHostGroup | null>(null);
  const [groupForm] = Form.useForm();

  const [promoteTarget, setPromoteTarget] = useState<SshHost | null>(null);
  const [promoteForm] = Form.useForm();
  const [refModal, setRefModal] = useState<AssetReferencesResponse | null>(null);
  const [groupTestModal, setGroupTestModal] = useState<TestSshHostGroupResult | null>(null);

  const { data: hosts, isLoading: loadingHosts } = useQuery({
    queryKey: ['hosts', searchQ],
    queryFn: () => getHosts({ q: searchQ.trim() || undefined }),
  });

  const { data: hostGroups, isLoading: loadingGroups } = useQuery({
    queryKey: ['host-groups', searchQ],
    queryFn: () => getHostGroups({ q: searchQ.trim() || undefined }),
  });

  const { data: sshCreds } = useQuery({
    queryKey: ['credentials-ssh'],
    queryFn: () => getCredentials(1, 200, { capability: 'ssh' }),
    enabled: hostModalOpen,
  });

  const saveHostMut = useMutation({
    mutationFn: async (v: Record<string, any>) => {
      if (editingHost) {
        return updateHost(editingHost.id, v);
      }
      return createHost(v as Parameters<typeof createHost>[0]);
    },
    onSuccess: () => {
      message.success(editingHost ? '主机已更新' : '主机已添加');
      queryClient.invalidateQueries({ queryKey: ['hosts'] });
      setHostModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteHostMut = useMutation({
    mutationFn: deleteHost,
    onSuccess: () => {
      message.success('主机已删除');
      queryClient.invalidateQueries({ queryKey: ['hosts'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const testHostMut = useMutation({
    mutationFn: testHost,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ['hosts'] });
      if (res.ok) message.success(res.message);
      else message.error(res.message);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const promoteMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: Parameters<typeof promoteHostToDockerCluster>[1] }) =>
      promoteHostToDockerCluster(id, payload),
    onSuccess: (cluster) => {
      message.success(`已一键纳管为 Docker 集群「${cluster.name}」`);
      queryClient.invalidateQueries({ queryKey: ['clusters'] });
      setPromoteTarget(null);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const saveGroupMut = useMutation({
    mutationFn: async (v: Record<string, any>) => {
      const members = ((v.host_ids || []) as string[]).map((hid, idx) => ({
        host_id: hid,
        sort_order: (idx + 1) * 10,
      }));
      const payload = {
        name: v.name,
        env_tag: v.env_tag || 'dev',
        description: v.description || '',
        scope: 'global' as const,
        members,
      };
      return editingGroup ? updateHostGroup(editingGroup.id, payload) : createHostGroup(payload);
    },
    onSuccess: () => {
      message.success(editingGroup ? '主机组已更新' : '主机组已创建');
      queryClient.invalidateQueries({ queryKey: ['host-groups'] });
      setGroupModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteGroupMut = useMutation({
    mutationFn: deleteHostGroup,
    onSuccess: () => {
      message.success('主机组已删除');
      queryClient.invalidateQueries({ queryKey: ['host-groups'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const testGroupMut = useMutation({
    mutationFn: testHostGroup,
    onSuccess: (res) => {
      queryClient.invalidateQueries({ queryKey: ['hosts'] });
      setGroupTestModal(res);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const openNewHost = () => {
    setEditingHost(null);
    setDraftHostProbe(null);
    hostForm.resetFields();
    hostForm.setFieldsValue({ port: 22, username: 'root', env_tag: 'dev' });
    setHostModalOpen(true);
  };

  const openEditHost = (h: SshHost) => {
    setEditingHost(h);
    setDraftHostProbe(null);
    hostForm.setFieldsValue({
      name: h.name,
      address: h.address,
      port: h.port,
      username: h.username,
      credential_id: h.credential_id,
      env_tag: h.env_tag,
      description: h.description,
    });
    setHostModalOpen(true);
  };

  const handleTestDraftHost = async () => {
    const v = await hostForm.validateFields(['address', 'port', 'username', 'credential_id']);
    setTestingDraft(true);
    try {
      setDraftHostProbe(await testDraftHost(v));
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '探测失败');
    } finally {
      setTestingDraft(false);
    }
  };

  const openNewGroup = () => {
    setEditingGroup(null);
    groupForm.resetFields();
    groupForm.setFieldsValue({ env_tag: 'dev', host_ids: [] });
    setGroupModalOpen(true);
  };

  const openEditGroup = (g: SshHostGroup) => {
    setEditingGroup(g);
    groupForm.setFieldsValue({
      name: g.name,
      env_tag: g.env_tag,
      description: g.description,
      host_ids: g.members.map((m) => m.host_id),
    });
    setGroupModalOpen(true);
  };

  const openPromote = (h: SshHost) => {
    setPromoteTarget(h);
    promoteForm.setFieldsValue({
      cluster_name: `docker-${h.name}`,
      roles: ['build_runner', 'deploy_target'],
      runtime_adapter:
        h.detected_runtime === 'podman'
          ? 'ssh_cli_podman'
          : h.detected_runtime === 'docker'
          ? 'ssh_cli_docker'
          : 'auto',
    });
  };

  return (
    <Space direction="vertical" size={16} style={{ width: '100%' }}>
      <Card
        title={
          <Space>
            <DesktopOutlined />
            <span>主机与主机组资产</span>
          </Space>
        }
        extra={
          <Input.Search
            allowClear
            placeholder="搜索主机/主机组名称或 IP"
            style={{ width: 240 }}
            onSearch={setSearchQ}
            onChange={(e) => {
              if (!e.target.value) setSearchQ('');
            }}
          />
        }
      >
        <Tabs
          items={[
            {
              key: 'hosts',
              label: `SSH 主机台账 (${hosts?.length ?? 0})`,
              children: (
                <Space direction="vertical" style={{ width: '100%' }} size={12}>
                  {canManageHost && (
                    <div>
                      <Button type="primary" icon={<PlusOutlined />} onClick={openNewHost}>
                        登记 SSH 主机
                      </Button>
                    </div>
                  )}
                  <Table
                    rowKey="id"
                    loading={loadingHosts}
                    dataSource={hosts || []}
                    pagination={{ pageSize: 15 }}
                    columns={[
                      {
                        title: '主机名',
                        dataIndex: 'name',
                        key: 'name',
                        render: (name: string, r: SshHost) => (
                          <Space>
                            <strong>{name}</strong>
                            <Tag>{r.env_tag}</Tag>
                          </Space>
                        ),
                      },
                      {
                        title: 'SSH 连接',
                        key: 'conn',
                        render: (_: unknown, r: SshHost) => (
                          <Typography.Text code>
                            {r.username}@{r.address}:{r.port}
                          </Typography.Text>
                        ),
                      },
                      {
                        title: 'SSH 凭证',
                        dataIndex: 'credential_name',
                        key: 'credential_name',
                        render: (n: string | null) => <Tag color="blue">{n || '-'}</Tag>,
                      },
                      {
                        title: '系统与容器运行时',
                        key: 'runtime',
                        render: (_: unknown, r: SshHost) => (
                          <Space wrap>
                            {r.os_info && <Tag>{r.os_info}</Tag>}
                            {r.docker_detected && (
                              <Tag color="green">{r.detected_runtime || 'docker'}</Tag>
                            )}
                            {r.last_test_ok != null && (
                              <Tag color={r.last_test_ok ? 'success' : 'error'}>
                                {r.last_test_ok ? '在线' : '失败'}
                              </Tag>
                            )}
                          </Space>
                        ),
                      },
                      {
                        title: '操作',
                        key: 'actions',
                        width: 340,
                        render: (_: unknown, r: SshHost) => (
                          <Space wrap>
                            <Button
                              size="small"
                              icon={<LinkOutlined />}
                              onClick={async () =>
                                setRefModal(await getHostReferences(r.id).catch((e) => {
                                  message.error(e.message);
                                  return null;
                                }))
                              }
                            >
                              引用
                            </Button>
                            {canManageHost && (
                              <Button
                                size="small"
                                icon={<ApiOutlined />}
                                loading={testHostMut.isPending}
                                onClick={() => testHostMut.mutate(r.id)}
                              >
                                探测
                              </Button>
                            )}
                            {canManageHost && canManageCluster && r.docker_detected && (
                              <Button
                                size="small"
                                type="dashed"
                                icon={<CloudUploadOutlined />}
                                onClick={() => openPromote(r)}
                              >
                                纳管为集群
                              </Button>
                            )}
                            {canManageHost && (
                              <Button
                                size="small"
                                icon={<EditOutlined />}
                                onClick={() => openEditHost(r)}
                              />
                            )}
                            {canManageHost && (
                              <Popconfirm
                                title={`确定删除主机「${r.name}」？`}
                                onConfirm={() => deleteHostMut.mutate(r.id)}
                              >
                                <Button size="small" danger icon={<DeleteOutlined />} />
                              </Popconfirm>
                            )}
                          </Space>
                        ),
                      },
                    ]}
                  />
                </Space>
              ),
            },
            {
              key: 'groups',
              label: `SSH 主机组 (${hostGroups?.length ?? 0})`,
              children: (
                <Space direction="vertical" style={{ width: '100%' }} size={12}>
                  {canManageHost && (
                    <div>
                      <Button type="primary" icon={<PlusOutlined />} onClick={openNewGroup}>
                        新建主机组
                      </Button>
                    </div>
                  )}
                  <Table
                    rowKey="id"
                    loading={loadingGroups}
                    dataSource={hostGroups || []}
                    pagination={{ pageSize: 15 }}
                    columns={[
                      {
                        title: '主机组名',
                        dataIndex: 'name',
                        key: 'name',
                        render: (name: string, r: SshHostGroup) => (
                          <Space>
                            <strong>{name}</strong>
                            <Tag>{r.env_tag}</Tag>
                          </Space>
                        ),
                      },
                      {
                        title: '有序成员节点',
                        key: 'members',
                        render: (_: unknown, r: SshHostGroup) => (
                          <Space wrap>
                            {r.members.length === 0 ? (
                              <Typography.Text type="secondary">空</Typography.Text>
                            ) : (
                              r.members.map((m, idx) => (
                                <Tag key={m.host_id} color="blue">
                                  #{idx + 1} {m.host_name} ({m.address})
                                </Tag>
                              ))
                            )}
                          </Space>
                        ),
                      },
                      {
                        title: '操作',
                        key: 'actions',
                        width: 260,
                        render: (_: unknown, r: SshHostGroup) => (
                          <Space>
                            <Button
                              size="small"
                              icon={<LinkOutlined />}
                              onClick={async () =>
                                setRefModal(await getHostGroupReferences(r.id).catch((e) => {
                                  message.error(e.message);
                                  return null;
                                }))
                              }
                            >
                              引用
                            </Button>
                            {canManageHost && (
                              <Button
                                size="small"
                                icon={<ApiOutlined />}
                                loading={testGroupMut.isPending}
                                onClick={() => testGroupMut.mutate(r.id)}
                              >
                                并发探测
                              </Button>
                            )}
                            {canManageHost && (
                              <Button
                                size="small"
                                icon={<EditOutlined />}
                                onClick={() => openEditGroup(r)}
                              />
                            )}
                            {canManageHost && (
                              <Popconfirm
                                title={`确定删除主机组「${r.name}」？`}
                                onConfirm={() => deleteGroupMut.mutate(r.id)}
                              >
                                <Button size="small" danger icon={<DeleteOutlined />} />
                              </Popconfirm>
                            )}
                          </Space>
                        ),
                      },
                    ]}
                  />
                </Space>
              ),
            },
          ]}
        />
      </Card>

      <Modal
        title={editingHost ? `编辑 SSH 主机：${editingHost.name}` : '登记 SSH 主机'}
        open={hostModalOpen}
        onCancel={() => setHostModalOpen(false)}
        footer={[
          <Button
            key="test"
            icon={<ApiOutlined />}
            loading={testingDraft}
            onClick={handleTestDraftHost}
          >
            SSH 探测
          </Button>,
          <Button key="cancel" onClick={() => setHostModalOpen(false)}>
            取消
          </Button>,
          <Button
            key="ok"
            type="primary"
            loading={saveHostMut.isPending}
            onClick={() => hostForm.validateFields().then((v) => saveHostMut.mutate(v))}
          >
            保存
          </Button>,
        ]}
      >
        {draftHostProbe && (
          <Alert
            style={{ marginBottom: 12 }}
            type={draftHostProbe.ok ? 'success' : 'error'}
            showIcon
            message={draftHostProbe.message}
          />
        )}
        <Form form={hostForm} layout="vertical">
          <Form.Item name="name" label="主机名称" rules={[{ required: true }]}>
            <Input placeholder="prod-app-01" />
          </Form.Item>
          <Space style={{ width: '100%' }} size={12}>
            <Form.Item name="address" label="IP 或主机名" rules={[{ required: true }]} style={{ flex: 2 }}>
              <Input placeholder="10.0.1.20" />
            </Form.Item>
            <Form.Item name="port" label="端口" rules={[{ required: true }]} style={{ width: 100 }}>
              <InputNumber min={1} max={65535} style={{ width: '100%' }} />
            </Form.Item>
            <Form.Item name="username" label="用户名" rules={[{ required: true }]} style={{ width: 120 }}>
              <Input placeholder="root" />
            </Form.Item>
          </Space>
          <Form.Item name="credential_id" label="SSH 凭证" rules={[{ required: true }]}>
            <Select
              placeholder="选择具备 ssh 能力的凭证"
              options={(sshCreds?.items || []).map((c) => ({
                value: c.id,
                label: `${c.name} (${c.type_label || c.cred_type})`,
              }))}
            />
          </Form.Item>
          <Form.Item name="env_tag" label="环境标签">
            <Select
              options={[
                { value: 'dev', label: 'dev' },
                { value: 'staging', label: 'staging' },
                { value: 'prod', label: 'prod' },
              ]}
            />
          </Form.Item>
          <Form.Item name="description" label="备注">
            <Input.TextArea rows={2} />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={editingGroup ? `编辑主机组：${editingGroup.name}` : '新建主机组'}
        open={groupModalOpen}
        onCancel={() => setGroupModalOpen(false)}
        onOk={() => groupForm.validateFields().then((v) => saveGroupMut.mutate(v))}
        confirmLoading={saveGroupMut.isPending}
      >
        <Form form={groupForm} layout="vertical">
          <Form.Item name="name" label="主机组名" rules={[{ required: true }]}>
            <Input placeholder="prod-web-nodes" />
          </Form.Item>
          <Form.Item name="env_tag" label="环境标签">
            <Select
              options={[
                { value: 'dev', label: 'dev' },
                { value: 'staging', label: 'staging' },
                { value: 'prod', label: 'prod' },
              ]}
            />
          </Form.Item>
          <Form.Item name="host_ids" label="有序成员节点（按选择顺序滚动发布）">
            <Select
              mode="multiple"
              placeholder="选择已登记的 SSH 主机"
              options={(hosts || []).map((h) => ({
                value: h.id,
                label: `${h.name} (${h.username}@${h.address})`,
              }))}
            />
          </Form.Item>
          <Form.Item name="description" label="备注">
            <Input.TextArea rows={2} />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={promoteTarget ? `将 SSH 主机「${promoteTarget.name}」纳管为 Docker 容器集群` : '一键纳管'}
        open={!!promoteTarget}
        onCancel={() => setPromoteTarget(null)}
        onOk={() =>
          promoteForm.validateFields().then((v) =>
            promoteMut.mutate({ id: promoteTarget!.id, payload: v })
          )
        }
        confirmLoading={promoteMut.isPending}
      >
        <Form form={promoteForm} layout="vertical">
          <Form.Item name="cluster_name" label="新容器集群名称" rules={[{ required: true }]}>
            <Input />
          </Form.Item>
          <Form.Item name="roles" label="集群角色" rules={[{ required: true }]}>
            <Select
              mode="multiple"
              options={[
                { value: 'build_runner', label: 'build_runner（构建节点）' },
                { value: 'deploy_target', label: 'deploy_target（部署目标）' },
              ]}
            />
          </Form.Item>
          <Form.Item name="runtime_adapter" label="运行时通道">
            <Select
              options={[
                { value: 'auto', label: 'auto（自动）' },
                { value: 'ssh_cli_docker', label: 'ssh_cli_docker' },
                { value: 'ssh_cli_podman', label: 'ssh_cli_podman' },
                { value: 'ssh_cli_sudo_docker', label: 'ssh_cli_sudo_docker' },
                { value: 'ssh_cli_sudo_podman', label: 'ssh_cli_sudo_podman' },
              ]}
            />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={refModal ? `引用关系：${refModal.resource_name}` : '引用关系'}
        open={!!refModal}
        onCancel={() => setRefModal(null)}
        footer={null}
      >
        {refModal &&
          (refModal.references.length === 0 ? (
            <Empty description="暂无引用" />
          ) : (
            <Space direction="vertical">
              {refModal.references.map((item) => (
                <Tag key={`${item.kind}-${item.id}`} color="blue">
                  {item.kind}: {item.name} {item.detail ? `(${item.detail})` : ''}
                </Tag>
              ))}
            </Space>
          ))}
      </Modal>

      <Modal
        title="主机组并发探测结果"
        open={!!groupTestModal}
        onCancel={() => setGroupTestModal(null)}
        footer={null}
        width={640}
      >
        {groupTestModal && (
          <Space direction="vertical" style={{ width: '100%' }}>
            <Alert
              type={groupTestModal.ok ? 'success' : 'warning'}
              message={groupTestModal.message}
              showIcon
            />
            <Table
              size="small"
              rowKey="host_id"
              pagination={false}
              dataSource={groupTestModal.results}
              columns={[
                { title: '主机', dataIndex: 'host_name', key: 'host_name' },
                { title: '地址', dataIndex: 'address', key: 'address' },
                {
                  title: '状态',
                  dataIndex: 'ok',
                  key: 'ok',
                  render: (ok: boolean) => (
                    <Tag color={ok ? 'success' : 'error'}>{ok ? '通过' : '失败'}</Tag>
                  ),
                },
                { title: '诊断信息', dataIndex: 'message', key: 'message' },
              ]}
            />
          </Space>
        )}
      </Modal>
    </Space>
  );
};

export default Hosts;
