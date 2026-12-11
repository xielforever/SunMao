import React, { useMemo, useState } from 'react';
import { Link, Navigate, useSearchParams } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
  Alert,
  Button,
  Card,
  DatePicker,
  Dropdown,
  Empty,
  Form,
  Input,
  Modal,
  Radio,
  Segmented,
  Select,
  Space,
  Switch,
  Table,
  Tabs,
  Tag,
  Tooltip,
  Typography,
  message,
} from 'antd';
import {
  ApiOutlined,
  AppstoreAddOutlined,
  CloudServerOutlined,
  CopyOutlined,
  DeleteOutlined,
  EditOutlined,
  KeyOutlined,
  LinkOutlined,
  MoreOutlined,
  PlusOutlined,
  SearchOutlined,
} from '@ant-design/icons';
import {
  createCredential,
  deleteCredential,
  generateSshKeyCredential,
  getCredentialReferences,
  getCredentials,
  testCredential,
  testDraftCredential,
  updateCredential,
  updateCredentialScope,
} from '../api/credentials';
import {
  createCredentialType,
  deleteCredentialType,
  getCredentialTypes,
  updateCredentialType,
} from '../api/credentialTypes';
import { getProjects } from '../api/projects';
import { useAuth } from '../hooks/useAuth';
import DynamicCredentialFields, { type KvRow } from '../components/DynamicCredentialFields';
import type {
  Credential,
  CredentialFieldDef,
  CredentialInputType,
  CredentialReferences,
  CredentialType,
} from '../types';
import { palette, tintStyle, tokens, type ToneName } from '../theme';
import dayjs, { type Dayjs } from 'dayjs';

function buildSshInstallCommand(publicKey: string): string {
  const normalized = publicKey.split(/\r?\n/)[0].trim();
  const escaped = normalized.replace(/'/g, "'\\''");
  return `mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys && (grep -qxF '${escaped}' ~/.ssh/authorized_keys || echo '${escaped}' >> ~/.ssh/authorized_keys)`;
}

async function copyText(text: string, label: string) {
  try {
    await navigator.clipboard.writeText(text);
    message.success(`已复制${label}`);
  } catch {
    message.warning(`自动复制失败，请手动全选复制${label}`);
  }
}

const DB_TONE_TO_THEME: Record<string, ToneName> = {
  indigo: 'blue',
  sky: 'blue',
  teal: 'teal',
  amber: 'orange',
  emerald: 'green',
  rose: 'red',
  violet: 'purple',
  slate: 'gray',
};

function toneOf(dbTone?: string): ToneName {
  return (dbTone && DB_TONE_TO_THEME[dbTone]) || 'gray';
}

const CATEGORY_TABS = [
  { label: '全部', value: 'all' },
  { label: 'Git 代码库', value: 'git' },
  { label: '镜像仓库', value: 'registry' },
  { label: '基础设施', value: 'infra' },
  { label: '通用密钥', value: 'generic' },
  { label: '自定义', value: 'custom' },
];

const CAPABILITY_LABELS: Record<string, string> = {
  git_clone: 'Git 克隆',
  git_api: 'Git API',
  registry_auth: '镜像仓库鉴权',
  kubeconfig: 'K8s 集群',
  docker_tls: 'Docker mTLS',
  ssh: 'SSH 连接',
  pipeline_env: '环境变量注入',
  pipeline_file: '文件只读挂载',
  testable: '在线连通测试',
};

const Settings: React.FC = () => {
  const [searchParams] = useSearchParams();
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManageGlobal = hasGlobalPerm('credential.manage');

  // 顶层页面 Tab：实例 vs 类型模板
  const [activeTab, setActiveTab] = useState<string>('instances');

  // 凭证实例筛选状态
  const [categoryFilter, setCategoryFilter] = useState<string>('all');
  const [searchText, setSearchText] = useState<string>('');
  const [scopeFilter, setScopeFilter] = useState<'global' | 'project' | undefined>();
  const [projectFilter, setProjectFilter] = useState<string | undefined>();
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(20);

  // 新建 / 编辑弹窗状态
  const [modalOpen, setModalOpen] = useState(false);
  const [editingCred, setEditingCred] = useState<Credential | null>(null);
  const [selectedTypeKey, setSelectedTypeKey] = useState<string>('git_token');
  const [sshKeyMode, setSshKeyMode] = useState<'generate' | 'manual'>('generate');
  const [createScope, setCreateScope] = useState<'global' | 'project'>(
    canManageGlobal ? 'global' : 'project'
  );
  const [kvRows, setKvRows] = useState<KvRow[]>([{ key: '', value: '', secret: true }]);
  const [testingDraft, setTestingDraft] = useState(false);
  const [testingIds, setTestingIds] = useState<Record<string, boolean>>({});
  const [form] = Form.useForm();
  const watchedData = Form.useWatch('data', form) as Record<string, unknown> | undefined;

  // 作用域、引用详情、SSH 公钥引导弹窗
  const [scopeModalCred, setScopeModalCred] = useState<Credential | null>(null);
  const [scopeForm] = Form.useForm();
  const [refModalData, setRefModalData] = useState<CredentialReferences | null>(null);
  const [refLoading, setRefLoading] = useState(false);
  const [sshGuide, setSshGuide] = useState<{
    name: string;
    publicKey: string;
    installCommand: string;
  } | null>(null);

  // 自定义类型模板弹窗状态
  const [typeModalOpen, setTypeModalOpen] = useState(false);
  const [editingType, setEditingType] = useState<CredentialType | null>(null);
  const [typeForm] = Form.useForm();
  const [typeFieldsDraft, setTypeFieldsDraft] = useState<CredentialFieldDef[]>([
    { key: 'endpoint', label: 'Endpoint', input_type: 'text', required: true, secret: false },
    { key: 'access_key', label: 'Access Key', input_type: 'text', required: true, secret: false },
    { key: 'secret_key', label: 'Secret Key', input_type: 'password', required: true, secret: true },
  ]);

  const { data: credTypes = [] } = useQuery({
    queryKey: ['credential-types'],
    queryFn: () => getCredentialTypes(),
  });

  const typeMap = useMemo(() => {
    const map: Record<string, CredentialType> = {};
    for (const t of credTypes) map[t.type_key] = t;
    return map;
  }, [credTypes]);

  const selectedType = typeMap[selectedTypeKey] || credTypes[0];

  const { data: projectsData } = useQuery({
    queryKey: ['projects-options'],
    queryFn: () => getProjects(1, 100),
  });
  const projectOptions = (projectsData?.items ?? []).map((p) => ({
    value: p.id,
    label: p.name,
  }));
  const canCreateAny = canManageGlobal || projectOptions.length > 0;

  const { data, isLoading } = useQuery({
    queryKey: [
      'credentials',
      page,
      pageSize,
      scopeFilter,
      projectFilter,
      categoryFilter,
      searchText,
    ],
    queryFn: () =>
      getCredentials(page, pageSize, {
        scope: scopeFilter,
        project_id: projectFilter,
        category: categoryFilter === 'all' ? undefined : categoryFilter,
        q: searchText.trim() || undefined,
      }),
  });

  const invalidateCreds = () => {
    queryClient.invalidateQueries({ queryKey: ['credentials'] });
    queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
    queryClient.invalidateQueries({ queryKey: ['credentials-git'] });
    queryClient.invalidateQueries({ queryKey: ['credential-types'] });
  };

  const createMut = useMutation({
    mutationFn: createCredential,
    onSuccess: () => {
      message.success('凭证创建成功');
      invalidateCreds();
      closeCredModal();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: Parameters<typeof updateCredential>[1] }) =>
      updateCredential(id, payload),
    onSuccess: () => {
      message.success('凭证已更新');
      invalidateCreds();
      closeCredModal();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const generateSshMut = useMutation({
    mutationFn: generateSshKeyCredential,
    onSuccess: (res) => {
      message.success('SSH 密钥凭证已生成');
      invalidateCreds();
      closeCredModal();
      setSshGuide({
        name: res.credential.name,
        publicKey: res.public_key,
        installCommand: res.install_command,
      });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateScopeMut = useMutation({
    mutationFn: ({
      id,
      scope,
      project_id,
    }: {
      id: string;
      scope: 'global' | 'project';
      project_id?: string | null;
    }) => updateCredentialScope(id, { scope, project_id }),
    onSuccess: () => {
      message.success('凭证作用域已更新');
      invalidateCreds();
      setScopeModalCred(null);
      scopeForm.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteCredential,
    onSuccess: () => {
      message.success('凭证已删除');
      invalidateCreds();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const createTypeMut = useMutation({
    mutationFn: createCredentialType,
    onSuccess: () => {
      message.success('自定义凭证类型已创建');
      invalidateCreds();
      setTypeModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateTypeMut = useMutation({
    mutationFn: ({
      typeKey,
      payload,
    }: {
      typeKey: string;
      payload: Parameters<typeof updateCredentialType>[1];
    }) => updateCredentialType(typeKey, payload),
    onSuccess: () => {
      message.success('凭证类型模板已更新');
      invalidateCreds();
      setTypeModalOpen(false);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteTypeMut = useMutation({
    mutationFn: deleteCredentialType,
    onSuccess: () => {
      message.success('自定义凭证类型已删除');
      invalidateCreds();
    },
    onError: (e: Error) => message.error(e.message),
  });

  // 兼容旧链接 /settings?tab=tokens，统一跳转到个人中心 PAT 页签
  if (searchParams.get('tab') === 'tokens') {
    return <Navigate to="/account?tab=tokens" replace />;
  }

  function closeCredModal() {
    setModalOpen(false);
    setEditingCred(null);
    form.resetFields();
    setSelectedTypeKey('git_token');
    setSshKeyMode('generate');
    setKvRows([{ key: '', value: '', secret: true }]);
    setCreateScope(canManageGlobal ? 'global' : 'project');
  }

  function openCreateModal(initialType = 'git_token', sshMode: 'generate' | 'manual' = 'generate') {
    const defaultScope = canManageGlobal ? 'global' : 'project';
    setEditingCred(null);
    setCreateScope(defaultScope);
    setSelectedTypeKey(initialType);
    setSshKeyMode(sshMode);
    setKvRows([{ key: '', value: '', secret: true }]);
    form.resetFields();
    form.setFieldsValue({
      scope: defaultScope,
      cred_type: initialType,
    });
    setModalOpen(true);
  }

  function openEditModal(record: Credential) {
    setEditingCred(record);
    setSelectedTypeKey(record.cred_type);
    const scope = (record.scope as 'global' | 'project') || 'global';
    setCreateScope(scope);
    setSshKeyMode('manual');

    const schema = typeMap[record.cred_type];
    const isKv = schema?.fields?.length === 1 && schema.fields[0].input_type === 'kv';
    if (isKv) {
      const secretSet = new Set(record.secret_keys || []);
      const plain = record.plain_fields || {};
      const keys = record.field_keys || [];
      const rows: KvRow[] =
        keys.length > 0
          ? keys.map((k) => ({
              key: k,
              value: secretSet.has(k) ? '' : String(plain[k] ?? ''),
              secret: secretSet.has(k),
            }))
          : [{ key: '', value: '', secret: true }];
      setKvRows(rows);
    }

    form.resetFields();
    form.setFieldsValue({
      name: record.name,
      cred_type: record.cred_type,
      description: record.description || '',
      scope,
      project_id: record.project_id || undefined,
      expires_at: record.expires_at ? dayjs(record.expires_at) : null,
      data: { ...(record.plain_fields || {}) },
    });
    setModalOpen(true);
  }

  const handleViewReferences = async (record: Credential) => {
    setRefLoading(true);
    try {
      const refs = await getCredentialReferences(record.id);
      setRefModalData(refs);
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '加载引用关系失败');
    } finally {
      setRefLoading(false);
    }
  };

  const handleCredFinish = (values: {
    name: string;
    cred_type: string;
    description?: string;
    scope?: 'global' | 'project';
    project_id?: string;
    comment?: string;
    expires_at?: Dayjs | null;
    data?: Record<string, unknown>;
  }) => {
    const targetScope = values.scope || createScope;
    const resolvedType = editingCred ? editingCred.cred_type : values.cred_type || selectedTypeKey;
    const isKv = selectedType?.fields?.length === 1 && selectedType.fields[0].input_type === 'kv';

    if (!editingCred && resolvedType === 'ssh_key' && sshKeyMode === 'generate') {
      generateSshMut.mutate({
        name: String(values.name),
        scope: targetScope,
        project_id: targetScope === 'project' ? values.project_id : undefined,
        comment:
          typeof values.comment === 'string' && values.comment.trim()
            ? values.comment.trim()
            : undefined,
      });
      return;
    }

    let payloadData: Record<string, unknown> = { ...(values.data || {}) };
    let secretKeys: string[] | undefined;

    if (isKv) {
      const cleanedRows = kvRows.filter((r) => r.key.trim().length > 0);
      if (cleanedRows.length === 0) {
        message.error('至少需要填写一条键值对');
        return;
      }
      payloadData = {};
      secretKeys = [];
      for (const row of cleanedRows) {
        const k = row.key.trim();
        payloadData[k] = row.value;
        if (row.secret) secretKeys.push(k);
      }
    }

    const expiresIso = values.expires_at ? values.expires_at.toISOString() : null;

    if (editingCred) {
      updateMut.mutate({
        id: editingCred.id,
        payload: {
          description: values.description ?? '',
          data: payloadData,
          secret_keys: secretKeys,
          scope: canManageGlobal ? targetScope : undefined,
          project_id: canManageGlobal
            ? targetScope === 'project'
              ? values.project_id || null
              : null
            : undefined,
          expires_at: expiresIso,
          clear_expires_at: !values.expires_at && Boolean(editingCred.expires_at),
        },
      });
    } else {
      createMut.mutate({
        name: String(values.name).trim(),
        cred_type: resolvedType,
        description: values.description ?? '',
        scope: targetScope,
        project_id: targetScope === 'project' ? values.project_id : undefined,
        data: payloadData,
        secret_keys: secretKeys,
        expires_at: expiresIso,
      });
    }
  };

  const handleTestInModal = async () => {
    const rawData = (form.getFieldValue('data') || {}) as Record<string, unknown>;
    setTestingDraft(true);
    try {
      let res;
      if (editingCred) {
        const secretFields = (selectedType?.fields || []).filter((f) => f.secret).map((f) => f.key);
        const hasNewSecret = secretFields.some((k) => {
          const val = rawData[k];
          return typeof val === 'string' && val.trim().length > 0;
        });
        if (!hasNewSecret) {
          res = await testCredential(editingCred.id);
        } else {
          res = await testDraftCredential({ cred_type: editingCred.cred_type, data: rawData });
        }
      } else {
        res = await testDraftCredential({ cred_type: selectedTypeKey, data: rawData });
      }
      if (res.ok) message.success(res.message);
      else message.error(res.message);
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '连接测试失败');
    } finally {
      setTestingDraft(false);
    }
  };

  const columns = [
    {
      title: '凭证名称 / 字段引用',
      key: 'name',
      render: (_: unknown, record: Credential) => {
        const expDate = record.expires_at ? dayjs(record.expires_at) : null;
        const isExpired = expDate ? expDate.isBefore(dayjs()) : false;
        return (
          <div style={{ minWidth: 0 }}>
            <Space size={6} wrap>
              <Typography.Text strong className="sm-mono">
                {record.name}
              </Typography.Text>
              {expDate && (isExpired || record.expiring_soon) && (
                <Tag color={isExpired ? 'error' : 'warning'} style={{ margin: 0, fontSize: 11 }}>
                  {isExpired ? '已过期' : `即将过期 (${expDate.format('MM-DD')})`}
                </Tag>
              )}
            </Space>
            {record.description && (
              <div style={{ fontSize: 12, color: palette.textSecondary, marginTop: 2 }}>
                {record.description}
              </div>
            )}
            {record.field_keys && record.field_keys.length > 0 && (
              <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4, marginTop: 4 }}>
                {record.field_keys.map((fk) => {
                  const refExpr = `cred:${record.name}.${fk}`;
                  const isSec = record.secret_keys?.includes(fk);
                  return (
                    <Tooltip key={fk} title={`点击复制 ${refExpr}`}>
                      <Tag
                        bordered={false}
                        className="sm-mono"
                        style={{
                          cursor: 'pointer',
                          fontSize: 11,
                          lineHeight: '18px',
                          margin: 0,
                          background: isSec
                            ? 'rgba(255, 159, 10, 0.14)'
                            : 'rgba(120, 120, 128, 0.12)',
                          color: isSec ? '#b25b00' : palette.textSecondary,
                        }}
                        onClick={() => copyText(refExpr, `引用 ${refExpr}`)}
                      >
                        {fk}
                      </Tag>
                    </Tooltip>
                  );
                })}
              </div>
            )}
          </div>
        );
      },
    },
    {
      title: '类型',
      dataIndex: 'cred_type',
      key: 'cred_type',
      width: 148,
      render: (t: string, record: Credential) => (
        <Tag bordered={false} style={tintStyle(toneOf(record.tone))}>
          {record.type_label || t}
        </Tag>
      ),
    },
    {
      title: '作用域',
      dataIndex: 'scope',
      key: 'scope',
      width: 136,
      render: (scope: string | undefined, record: Credential) =>
        scope === 'project' ? (
          <Tag bordered={false} style={tintStyle('blue')}>
            项目: {record.project_name || record.project_id?.slice(0, 8)}
          </Tag>
        ) : (
          <Tag bordered={false} style={tintStyle('purple')}>
            全局 (Global)
          </Tag>
        ),
    },
    {
      title: '地址 / 目标',
      dataIndex: 'account_url',
      key: 'account_url',
      ellipsis: true,
      render: (url: string | null) => {
        if (!url) return <span style={{ color: palette.textTertiary }}>-</span>;
        if (/^https?:\/\//i.test(url)) {
          return (
            <Tooltip title={url}>
              <Typography.Link href={url} target="_blank" rel="noopener noreferrer" ellipsis>
                {url}
              </Typography.Link>
            </Tooltip>
          );
        }
        return (
          <Typography.Text className="sm-mono sm-cell-ellipsis" ellipsis={{ tooltip: url }}>
            {url}
          </Typography.Text>
        );
      },
    },
    {
      title: '最近使用',
      dataIndex: 'last_used_at',
      key: 'last_used_at',
      width: 110,
      render: (v: string | null) =>
        v ? (
          <span title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
            {dayjs(v).format('MM-DD HH:mm')}
          </span>
        ) : (
          <span style={{ color: palette.textTertiary }}>未使用</span>
        ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 148,
      render: (_: unknown, record: Credential) => {
        const canModifyThis = canManageGlobal || record.scope === 'project';
        const canTest = Boolean(record.capabilities?.includes('testable'));
        const menuItems = [
          canModifyThis
            ? {
                key: 'edit',
                icon: <EditOutlined />,
                label: '编辑 / 轮换密钥',
                onClick: () => openEditModal(record),
              }
            : null,
          {
            key: 'refs',
            icon: <LinkOutlined />,
            label: '查看引用关系',
            onClick: () => handleViewReferences(record),
          },
          record.cred_type === 'ssh_key' && record.public_key
            ? {
                key: 'pubkey',
                icon: <KeyOutlined />,
                label: '查看公钥',
                onClick: () =>
                  setSshGuide({
                    name: record.name,
                    publicKey: record.public_key as string,
                    installCommand: buildSshInstallCommand(record.public_key as string),
                  }),
              }
            : null,
          canManageGlobal
            ? {
                key: 'scope',
                icon: <EditOutlined />,
                label: '调整作用域',
                onClick: () => {
                  setScopeModalCred(record);
                  scopeForm.setFieldsValue({
                    scope: record.scope || 'global',
                    project_id: record.project_id || undefined,
                  });
                },
              }
            : null,
          canModifyThis
            ? {
                key: 'delete',
                danger: true,
                label: '删除',
                onClick: () =>
                  Modal.confirm({
                    title: `确认删除凭证「${record.name}」？`,
                    okText: '删除',
                    okButtonProps: { danger: true },
                    cancelText: '取消',
                    onOk: () => deleteMut.mutateAsync(record.id),
                  }),
              }
            : null,
        ].filter((item): item is NonNullable<typeof item> => item !== null);

        return (
          <Space size={4}>
            {canTest && (
              <Button
                size="small"
                icon={<ApiOutlined />}
                loading={Boolean(testingIds[record.id])}
                onClick={async () => {
                  setTestingIds((prev) => ({ ...prev, [record.id]: true }));
                  try {
                    const result = await testCredential(record.id);
                    if (result.ok) {
                      message.success(result.message);
                      invalidateCreds();
                    } else {
                      message.error(result.message);
                    }
                  } catch (e: unknown) {
                    message.error(e instanceof Error ? e.message : '连接测试失败');
                  } finally {
                    setTestingIds((prev) => {
                      const next = { ...prev };
                      delete next[record.id];
                      return next;
                    });
                  }
                }}
              >
                测试
              </Button>
            )}
            {menuItems.length > 0 && (
              <Dropdown menu={{ items: menuItems }} trigger={['click']}>
                <Button size="small" icon={<MoreOutlined />} aria-label="更多操作" />
              </Dropdown>
            )}
          </Space>
        );
      },
    },
  ];

  // 自定义类型模板弹窗打开与提交
  const openCreateTypeModal = () => {
    setEditingType(null);
    setTypeFieldsDraft([
      { key: 'endpoint', label: 'Endpoint', input_type: 'text', required: true, secret: false },
      { key: 'access_key', label: 'Access Key', input_type: 'text', required: true, secret: false },
      { key: 'secret_key', label: 'Secret Key', input_type: 'password', required: true, secret: true },
    ]);
    typeForm.resetFields();
    typeForm.setFieldsValue({ tone: 'violet', category: 'custom' });
    setTypeModalOpen(true);
  };

  const openEditTypeModal = (t: CredentialType) => {
    setEditingType(t);
    setTypeFieldsDraft(JSON.parse(JSON.stringify(t.fields)));
    typeForm.resetFields();
    typeForm.setFieldsValue({
      type_key: t.type_key,
      label: t.label,
      tone: t.tone,
      description: t.description,
    });
    setTypeModalOpen(true);
  };

  const handleSaveCustomType = (values: {
    type_key?: string;
    label: string;
    tone: string;
    description?: string;
  }) => {
    const cleaned = typeFieldsDraft
      .filter((f) => f.key.trim() && f.label.trim())
      .map((f) => ({
        ...f,
        key: f.key.trim(),
        label: f.label.trim(),
      }));
    if (cleaned.length === 0) {
      message.error('至少定义一个有效字段');
      return;
    }
    if (editingType) {
      updateTypeMut.mutate({
        typeKey: editingType.type_key,
        payload: {
          label: values.label.trim(),
          tone: values.tone,
          description: values.description ?? '',
          fields: cleaned,
        },
      });
    } else {
      createTypeMut.mutate({
        type_key: String(values.type_key || '').trim(),
        label: values.label.trim(),
        category: 'custom',
        tone: values.tone || 'slate',
        description: values.description ?? '',
        fields: cleaned,
      });
    }
  };

  const instancesTabContent = (
    <>
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          alignItems: 'center',
          gap: tokens.space.sm,
          marginBottom: tokens.space.md,
          flexWrap: 'wrap',
        }}
      >
        <Segmented
          options={CATEGORY_TABS}
          value={categoryFilter}
          onChange={(val) => {
            setCategoryFilter(String(val));
            setPage(1);
          }}
        />
        <Space wrap>
          <Input
            allowClear
            prefix={<SearchOutlined />}
            placeholder="搜索名称/描述"
            style={{ width: 190 }}
            value={searchText}
            onChange={(e) => {
              setSearchText(e.target.value);
              setPage(1);
            }}
          />
          <Select
            placeholder="作用域"
            allowClear
            style={{ width: 130 }}
            value={scopeFilter}
            onChange={(v) => {
              setScopeFilter(v);
              if (v === 'global') setProjectFilter(undefined);
              setPage(1);
            }}
            options={[
              { value: 'global', label: '全局' },
              { value: 'project', label: '项目私有' },
            ]}
          />
          <Select
            placeholder="按归属项目"
            allowClear
            showSearch
            optionFilterProp="label"
            style={{ width: 180 }}
            value={projectFilter}
            onChange={(v) => {
              setProjectFilter(v);
              if (v) setScopeFilter('project');
              setPage(1);
            }}
            options={projectOptions}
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
    </>
  );

  const typeColumns = [
    {
      title: '类型标识',
      dataIndex: 'type_key',
      key: 'type_key',
      width: 170,
      render: (k: string, t: CredentialType) => (
        <Space size={6}>
          <Tag bordered={false} style={tintStyle(toneOf(t.tone))} className="sm-mono">
            {k}
          </Tag>
          {t.is_builtin && (
            <Tag bordered={false} style={{ margin: 0, fontSize: 10 }}>
              内置
            </Tag>
          )}
        </Space>
      ),
    },
    {
      title: '显示名称与说明',
      key: 'label',
      render: (_: unknown, t: CredentialType) => (
        <div>
          <Typography.Text strong>{t.label}</Typography.Text>
          {t.description && (
            <div style={{ fontSize: 12, color: palette.textSecondary }}>{t.description}</div>
          )}
        </div>
      ),
    },
    {
      title: '能力标签 (Capabilities)',
      dataIndex: 'capabilities',
      key: 'capabilities',
      render: (caps: string[]) => (
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }}>
          {caps.map((c) => (
            <Tag key={c} bordered={false} style={{ margin: 0, fontSize: 11 }}>
              {CAPABILITY_LABELS[c] || c}
            </Tag>
          ))}
        </div>
      ),
    },
    {
      title: '字段数 / 实例数',
      key: 'counts',
      width: 120,
      render: (_: unknown, t: CredentialType) => (
        <span>
          {t.fields.length} 字段 · {t.credential_count} 实例
        </span>
      ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 130,
      render: (_: unknown, t: CredentialType) =>
        t.is_builtin ? (
          <Typography.Text type="secondary" style={{ fontSize: 12 }}>
            系统内置（只读）
          </Typography.Text>
        ) : canManageGlobal ? (
          <Space size={4}>
            <Button size="small" icon={<EditOutlined />} onClick={() => openEditTypeModal(t)}>
              编辑
            </Button>
            <Button
              size="small"
              danger
              icon={<DeleteOutlined />}
              onClick={() =>
                Modal.confirm({
                  title: `确认删除自定义类型「${t.label} (${t.type_key})」？`,
                  okText: '删除',
                  okButtonProps: { danger: true },
                  cancelText: '取消',
                  onOk: () => deleteTypeMut.mutateAsync(t.type_key),
                })
              }
            />
          </Space>
        ) : null,
    },
  ];

  const typesTabContent = (
    <Card
      className="sm-glass"
      size="small"
      extra={
        canManageGlobal && (
          <Button type="primary" size="small" icon={<AppstoreAddOutlined />} onClick={openCreateTypeModal}>
            新建自定义凭证类型
          </Button>
        )
      }
      title="凭证类型元模型（内置与自定义同构 Schema）"
    >
      <Table
        rowKey="type_key"
        size="small"
        columns={typeColumns}
        dataSource={credTypes}
        pagination={false}
      />
    </Card>
  );

  return (
    <div>
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          alignItems: 'flex-start',
          gap: tokens.space.sm,
          marginBottom: tokens.space.md,
          flexWrap: 'wrap',
        }}
      >
        <div>
          <h2 className="sm-page-title" style={{ margin: 0 }}>
            凭据中心
          </h2>
          <Typography.Text type="secondary" style={{ fontSize: 13 }}>
            统一管理内置与自定义扩展凭证；支持原地轮换密钥、在流水线通过{' '}
            <code className="sm-mono">cred:&lt;name&gt;.&lt;field&gt;</code> 或{' '}
            <code className="sm-mono">shell.credentials</code> 安全注入。镜像仓库亦可前往{' '}
            <Link to="/registries">
              <CloudServerOutlined style={{ marginRight: 4 }} />
              镜像仓库
            </Link>{' '}
            专页管理。
          </Typography.Text>
        </div>
        {canCreateAny && activeTab === 'instances' && (
          <Space>
            <Button
              icon={<KeyOutlined />}
              onClick={() => openCreateModal('ssh_key', 'generate')}
            >
              一键生成 SSH 密钥
            </Button>
            <Button
              type="primary"
              icon={<PlusOutlined />}
              onClick={() => openCreateModal('git_token', 'manual')}
            >
              新建凭证
            </Button>
          </Space>
        )}
      </div>

      <Tabs
        activeKey={activeTab}
        onChange={setActiveTab}
        items={[
          {
            key: 'instances',
            label: `凭证实例 (${data?.total ?? 0})`,
            children: instancesTabContent,
          },
          {
            key: 'types',
            label: `凭证类型模板 (${credTypes.length})`,
            children: typesTabContent,
          },
        ]}
      />

      {/* 新建 / 编辑与轮换凭证弹窗（完全 Schema 驱动） */}
      <Modal
        title={
          editingCred
            ? `编辑 / 轮换凭证：${editingCred.name}`
            : '新建凭证'
        }
        open={modalOpen}
        width={680}
        onCancel={closeCredModal}
        onOk={() => form.submit()}
        okText={
          !editingCred && selectedTypeKey === 'ssh_key' && sshKeyMode === 'generate'
            ? '生成密钥并保存'
            : editingCred
              ? '保存更新'
              : '创建凭证'
        }
        confirmLoading={createMut.isPending || updateMut.isPending || generateSshMut.isPending}
      >
        <Form form={form} layout="vertical" onFinish={handleCredFinish}>
          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 12 }}>
            <Form.Item name="name" label="凭证名称" rules={[{ required: true }]}>
              <Input
                className="sm-mono"
                disabled={Boolean(editingCred)}
                placeholder="例如 prod-gitlab / oss-prod"
              />
            </Form.Item>
            <Form.Item name="cred_type" label="凭证类型" rules={[{ required: true }]}>
              <Select
                disabled={Boolean(editingCred)}
                showSearch
                optionFilterProp="label"
                onChange={(v) => {
                  setSelectedTypeKey(v);
                  form.setFieldValue('data', {});
                  setKvRows([{ key: '', value: '', secret: true }]);
                }}
                options={credTypes.map((t) => ({
                  value: t.type_key,
                  label: `${t.label} (${t.type_key})`,
                }))}
              />
            </Form.Item>
          </div>

          <div style={{ display: 'grid', gridTemplateColumns: '1fr 220px', gap: 12 }}>
            <Form.Item name="description" label="用途说明（可选）">
              <Input placeholder="描述该凭证适用环境、权限范围或归属系统" />
            </Form.Item>
            <Form.Item name="expires_at" label="过期提醒日期（可选）">
              <DatePicker style={{ width: '100%' }} placeholder="可选过期时间" />
            </Form.Item>
          </div>

          <Form.Item
            name="scope"
            label="凭证作用域"
            initialValue={createScope}
            rules={[{ required: true }]}
          >
            <Radio.Group
              disabled={Boolean(editingCred) && !canManageGlobal}
              onChange={(e) => {
                setCreateScope(e.target.value);
                if (e.target.value === 'global') {
                  form.setFieldValue('project_id', undefined);
                }
              }}
            >
              <Radio value="global" disabled={!canManageGlobal}>
                全局共享（仅全局凭证管理员）
              </Radio>
              <Radio value="project">项目私有（仅该项目流水线可用）</Radio>
            </Radio.Group>
          </Form.Item>

          {createScope === 'project' && (
            <Form.Item
              name="project_id"
              label="归属项目"
              rules={[{ required: true, message: '请选择归属项目' }]}
            >
              <Select
                showSearch
                optionFilterProp="label"
                placeholder="选择绑定项目"
                options={projectOptions}
              />
            </Form.Item>
          )}

          {!editingCred && selectedTypeKey === 'ssh_key' && (
            <Form.Item label="密钥来源" style={{ marginBottom: 12 }}>
              <Radio.Group
                value={sshKeyMode}
                onChange={(e) => setSshKeyMode(e.target.value)}
              >
                <Radio value="generate">一键生成 Ed25519 密钥对（推荐）</Radio>
                <Radio value="manual">手动粘贴/上传已有私钥</Radio>
              </Radio.Group>
            </Form.Item>
          )}

          {!editingCred && selectedTypeKey === 'ssh_key' && sshKeyMode === 'generate' ? (
            <>
              <Alert
                type="info"
                showIcon
                style={{ marginBottom: 12 }}
                message="服务端将自动生成 Ed25519 密钥对，私钥加密存库，创建后立即给出写入目标主机的单行公钥命令。"
              />
              <Form.Item name="comment" label="公钥备注（可选）">
                <Input placeholder="默认 sunmao-<凭证名称>" />
              </Form.Item>
            </>
          ) : selectedType ? (
            <DynamicCredentialFields
              fields={selectedType.fields}
              values={watchedData || {}}
              isEdit={Boolean(editingCred)}
              kvRows={kvRows}
              onKvRowsChange={setKvRows}
            />
          ) : null}

          {selectedType?.capabilities?.includes('testable') && (
            <Button
              icon={<ApiOutlined />}
              loading={testingDraft}
              onClick={handleTestInModal}
              style={{ marginTop: 4 }}
            >
              测试连接
            </Button>
          )}
        </Form>
      </Modal>

      {/* 调整作用域弹窗 */}
      <Modal
        title={`调整凭证作用域：${scopeModalCred?.name ?? ''}`}
        open={Boolean(scopeModalCred)}
        onCancel={() => {
          setScopeModalCred(null);
          scopeForm.resetFields();
        }}
        onOk={() => scopeForm.submit()}
        confirmLoading={updateScopeMut.isPending}
      >
        <Form
          form={scopeForm}
          layout="vertical"
          onFinish={(vals: { scope: 'global' | 'project'; project_id?: string }) => {
            if (!scopeModalCred) return;
            updateScopeMut.mutate({
              id: scopeModalCred.id,
              scope: vals.scope,
              project_id: vals.scope === 'project' ? vals.project_id ?? null : null,
            });
          }}
        >
          <Form.Item name="scope" label="作用域" rules={[{ required: true }]}>
            <Radio.Group
              onChange={(e) => {
                if (e.target.value === 'global') {
                  scopeForm.setFieldValue('project_id', undefined);
                }
              }}
            >
              <Radio value="global">全局共享 (Global)</Radio>
              <Radio value="project">项目私有 (Project)</Radio>
            </Radio.Group>
          </Form.Item>
          <Form.Item noStyle shouldUpdate={(prev, cur) => prev.scope !== cur.scope}>
            {({ getFieldValue }) =>
              getFieldValue('scope') === 'project' ? (
                <Form.Item
                  name="project_id"
                  label="归属项目"
                  rules={[{ required: true, message: '请选择项目' }]}
                >
                  <Select showSearch optionFilterProp="label" options={projectOptions} />
                </Form.Item>
              ) : null
            }
          </Form.Item>
        </Form>
      </Modal>

      {/* 引用详情弹窗 */}
      <Modal
        title={`凭证引用详情：${refModalData?.credential_name ?? ''}`}
        open={Boolean(refModalData) || refLoading}
        onCancel={() => setRefModalData(null)}
        footer={[
          <Button key="ok" type="primary" onClick={() => setRefModalData(null)}>
            关闭
          </Button>,
        ]}
      >
        {refModalData && (
          <Space direction="vertical" size="middle" style={{ width: '100%' }}>
            <div>
              <Typography.Text strong>关联项目 ({refModalData.projects.length})</Typography.Text>
              <div style={{ marginTop: 6 }}>
                {refModalData.projects.length === 0 ? (
                  <Typography.Text type="secondary">无</Typography.Text>
                ) : (
                  refModalData.projects.map((p) => (
                    <Tag key={p.id} style={{ marginBottom: 4 }}>
                      {p.name}
                    </Tag>
                  ))
                )}
              </div>
            </div>
            <div>
              <Typography.Text strong>
                关联容器集群 ({refModalData.container_clusters.length})
              </Typography.Text>
              <div style={{ marginTop: 6 }}>
                {refModalData.container_clusters.length === 0 ? (
                  <Typography.Text type="secondary">无</Typography.Text>
                ) : (
                  refModalData.container_clusters.map((e) => (
                    <Tag key={e.id} color="purple" style={{ marginBottom: 4 }}>
                      {e.name}
                    </Tag>
                  ))
                )}
              </div>
            </div>
            <div>
              <Typography.Text strong>
                关联制品仓库 ({refModalData.artifact_registries.length})
              </Typography.Text>
              <div style={{ marginTop: 6 }}>
                {refModalData.artifact_registries.length === 0 ? (
                  <Typography.Text type="secondary">无</Typography.Text>
                ) : (
                  refModalData.artifact_registries.map((r) => (
                    <Tag key={r.id} color="cyan" style={{ marginBottom: 4 }}>
                      {r.name}
                    </Tag>
                  ))
                )}
              </div>
            </div>
            <div>
              <Typography.Text strong>
                关联代码托管源 ({refModalData.git_providers.length})
              </Typography.Text>
              <div style={{ marginTop: 6 }}>
                {refModalData.git_providers.length === 0 ? (
                  <Typography.Text type="secondary">无</Typography.Text>
                ) : (
                  refModalData.git_providers.map((g) => (
                    <Tag key={g.id} color="geekblue" style={{ marginBottom: 4 }}>
                      {g.name}
                    </Tag>
                  ))
                )}
              </div>
            </div>
            <div>
              <Typography.Text strong>
                关联 SSH 主机 ({refModalData.ssh_hosts.length})
              </Typography.Text>
              <div style={{ marginTop: 6 }}>
                {refModalData.ssh_hosts.length === 0 ? (
                  <Typography.Text type="secondary">无</Typography.Text>
                ) : (
                  refModalData.ssh_hosts.map((h) => (
                    <Tag key={h.id} color="orange" style={{ marginBottom: 4 }}>
                      {h.name}
                    </Tag>
                  ))
                )}
              </div>
            </div>
            <div>
              <Typography.Text strong>引用流水线 ({refModalData.pipelines.length})</Typography.Text>
              <div style={{ marginTop: 6 }}>
                {refModalData.pipelines.length === 0 ? (
                  <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="暂无流水线静态引用" />
                ) : (
                  refModalData.pipelines.map((pl) => (
                    <Tag key={pl.id} color="blue" style={{ marginBottom: 4 }}>
                      {pl.project_name} / {pl.name}
                    </Tag>
                  ))
                )}
              </div>
            </div>
          </Space>
        )}
      </Modal>

      {/* 新建 / 编辑自定义凭证类型模板弹窗（含右侧实时表单预览） */}
      <Modal
        title={
          editingType
            ? `编辑自定义凭证类型：${editingType.type_key}`
            : '新建自定义凭证类型模板'
        }
        open={typeModalOpen}
        width={920}
        onCancel={() => setTypeModalOpen(false)}
        onOk={() => typeForm.submit()}
        confirmLoading={createTypeMut.isPending || updateTypeMut.isPending}
      >
        <div style={{ display: 'grid', gridTemplateColumns: '1.25fr 1fr', gap: 20 }}>
          <Form form={typeForm} layout="vertical" onFinish={handleSaveCustomType}>
            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 10 }}>
              <Form.Item
                name="type_key"
                label="类型标识 (type_key)"
                rules={
                  editingType
                    ? undefined
                    : [
                        { required: true, message: '请输入唯一 type_key' },
                        { pattern: /^[a-z][a-z0-9_]{1,47}$/, message: '仅小写字母开头与数字/下划线' },
                      ]
                }
              >
                <Input
                  className="sm-mono"
                  disabled={Boolean(editingType)}
                  placeholder="例如 aliyun_oss / mch_cert"
                />
              </Form.Item>
              <Form.Item name="label" label="显示名称" rules={[{ required: true }]}>
                <Input placeholder="例如 阿里云 OSS 凭证" />
              </Form.Item>
            </div>
            <div style={{ display: 'grid', gridTemplateColumns: '140px 1fr', gap: 10 }}>
              <Form.Item name="tone" label="颜色主题" initialValue="violet">
                <Select
                  options={['indigo', 'sky', 'teal', 'amber', 'emerald', 'rose', 'violet', 'slate'].map(
                    (v) => ({ value: v, label: v })
                  )}
                />
              </Form.Item>
              <Form.Item name="description" label="用途说明">
                <Input placeholder="描述如何在流水线中使用此类型凭证" />
              </Form.Item>
            </div>

            <div style={{ marginBottom: 8, fontWeight: 500 }}>字段 Schema 编排</div>
            <Space direction="vertical" size={8} style={{ width: '100%' }}>
              {typeFieldsDraft.map((f, idx) => (
                <div
                  key={idx}
                  style={{
                    border: `1px solid ${palette.border}`,
                    borderRadius: 8,
                    padding: 8,
                    background: 'rgba(255,255,255,0.4)',
                  }}
                >
                  <div
                    style={{
                      display: 'grid',
                      gridTemplateColumns: '1fr 1fr 110px auto',
                      gap: 6,
                      marginBottom: 6,
                    }}
                  >
                    <Input
                      size="small"
                      className="sm-mono"
                      placeholder="key (如 ak / sk)"
                      value={f.key}
                      onChange={(e) => {
                        const next = [...typeFieldsDraft];
                        next[idx] = { ...next[idx], key: e.target.value };
                        setTypeFieldsDraft(next);
                      }}
                    />
                    <Input
                      size="small"
                      placeholder="字段显示名"
                      value={f.label}
                      onChange={(e) => {
                        const next = [...typeFieldsDraft];
                        next[idx] = { ...next[idx], label: e.target.value };
                        setTypeFieldsDraft(next);
                      }}
                    />
                    <Select
                      size="small"
                      value={f.input_type}
                      onChange={(val: CredentialInputType) => {
                        const next = [...typeFieldsDraft];
                        next[idx] = { ...next[idx], input_type: val };
                        setTypeFieldsDraft(next);
                      }}
                      options={[
                        { value: 'text', label: '单行文本' },
                        { value: 'password', label: '密文输入' },
                        { value: 'textarea', label: '多行文本' },
                        { value: 'file', label: '证书/文件' },
                        { value: 'boolean', label: '布尔开关' },
                      ]}
                    />
                    <Button
                      size="small"
                      danger
                      icon={<DeleteOutlined />}
                      disabled={typeFieldsDraft.length <= 1}
                      onClick={() =>
                        setTypeFieldsDraft(typeFieldsDraft.filter((_, j) => j !== idx))
                      }
                    />
                  </div>
                  <Space size={16} wrap>
                    <Switch
                      size="small"
                      checked={Boolean(f.required)}
                      checkedChildren="必填"
                      unCheckedChildren="选填"
                      onChange={(checked) => {
                        const next = [...typeFieldsDraft];
                        next[idx] = { ...next[idx], required: checked };
                        setTypeFieldsDraft(next);
                      }}
                    />
                    <Switch
                      size="small"
                      checked={Boolean(f.secret)}
                      checkedChildren="加密脱敏"
                      unCheckedChildren="明文可显"
                      onChange={(checked) => {
                        const next = [...typeFieldsDraft];
                        next[idx] = { ...next[idx], secret: checked };
                        setTypeFieldsDraft(next);
                      }}
                    />
                    <Input
                      size="small"
                      style={{ width: 220 }}
                      placeholder="输入提示 placeholder（可选）"
                      value={f.placeholder || ''}
                      onChange={(e) => {
                        const next = [...typeFieldsDraft];
                        next[idx] = { ...next[idx], placeholder: e.target.value };
                        setTypeFieldsDraft(next);
                      }}
                    />
                  </Space>
                </div>
              ))}
            </Space>
            <Button
              type="dashed"
              size="small"
              icon={<PlusOutlined />}
              style={{ marginTop: 8 }}
              onClick={() =>
                setTypeFieldsDraft([
                  ...typeFieldsDraft,
                  { key: '', label: '', input_type: 'text', required: false, secret: false },
                ])
              }
            >
              添加字段
            </Button>
          </Form>

          <div
            style={{
              borderLeft: `1px solid ${palette.border}`,
              paddingLeft: 16,
            }}
          >
            <Typography.Text strong style={{ display: 'block', marginBottom: 8 }}>
              表单实时预览
            </Typography.Text>
            <div
              style={{
                background: 'rgba(255,255,255,0.5)',
                borderRadius: 10,
                padding: 12,
                border: `1px solid ${palette.border}`,
                marginBottom: 12,
              }}
            >
              <DynamicCredentialFields fields={typeFieldsDraft} values={{}} previewOnly />
            </div>
            <Typography.Text strong style={{ display: 'block', marginBottom: 4 }}>
              流水线引用示例
            </Typography.Text>
            <pre
              className="sm-mono"
              style={{
                fontSize: 11,
                background: 'rgba(0,0,0,0.04)',
                padding: 8,
                borderRadius: 6,
                overflowX: 'auto',
              }}
            >
              {[
                '- type: shell',
                '  name: deploy-job',
                '  credentials:',
                '    - credential: my-cred',
                '      env_prefix: APP_',
                ...typeFieldsDraft
                  .filter((f) => f.key.trim())
                  .slice(0, 2)
                  .map((f) => `  # 引用单字段: cred:my-cred.${f.key.trim()}`),
              ].join('\n')}
            </pre>
          </div>
        </div>
      </Modal>

      {/* SSH 公钥部署指引弹窗 */}
      <Modal
        title={`SSH 公钥配置指引：${sshGuide?.name ?? ''}`}
        open={Boolean(sshGuide)}
        width={680}
        onCancel={() => setSshGuide(null)}
        footer={[
          <Button key="close" type="primary" onClick={() => setSshGuide(null)}>
            完成
          </Button>,
        ]}
      >
        {sshGuide && (
          <Space direction="vertical" size="middle" style={{ width: '100%' }}>
            <Alert
              type="info"
              showIcon
              message="私钥已使用 AES-256-GCM 加密保存在 SunMao 服务端，不会再次明文展示。"
              description="请在目标 Docker 主机以对应登录用户执行下方一行命令；若非 root 用户，请同时执行 sudo usermod -aG docker $USER。"
            />
            <div>
              <div
                style={{
                  display: 'flex',
                  justifyContent: 'space-between',
                  alignItems: 'center',
                  marginBottom: 6,
                }}
              >
                <Typography.Text strong>一行写入目标主机命令（可重复执行，不会重复追加）</Typography.Text>
                <Button
                  type="primary"
                  size="small"
                  icon={<CopyOutlined />}
                  onClick={() => copyText(sshGuide.installCommand, '一行写入命令')}
                >
                  复制一行命令
                </Button>
              </div>
              <Input.TextArea
                readOnly
                autoSize={{ minRows: 2, maxRows: 4 }}
                className="sm-mono"
                value={sshGuide.installCommand}
              />
            </div>
            <div>
              <div
                style={{
                  display: 'flex',
                  justifyContent: 'space-between',
                  alignItems: 'center',
                  marginBottom: 6,
                }}
              >
                <Typography.Text strong>SSH 公钥（id_ed25519.pub）</Typography.Text>
                <Button
                  size="small"
                  icon={<CopyOutlined />}
                  onClick={() => copyText(sshGuide.publicKey, '公钥')}
                >
                  复制公钥
                </Button>
              </div>
              <Input.TextArea
                readOnly
                autoSize={{ minRows: 2, maxRows: 4 }}
                className="sm-mono"
                value={sshGuide.publicKey}
              />
            </div>
          </Space>
        )}
      </Modal>
    </div>
  );
};

export default Settings;
