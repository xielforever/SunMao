import React, { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Alert,
  App,
  Button,
  Card,
  Collapse,
  Drawer,
  Dropdown,
  Form,
  Input,
  Modal,
  Segmented,
  Select,
  Space,
  Switch,
  Table,
  Tag,
  Tooltip,
  Typography,
  message,
} from 'antd';
import {
  ApiOutlined,
  CheckCircleOutlined,
  CloseCircleOutlined,
  CloudDownloadOutlined,
  CloudServerOutlined,
  ClusterOutlined,
  CopyOutlined,
  DesktopOutlined,
  EditOutlined,
  ExportOutlined,
  InfoCircleOutlined,
  KeyOutlined,
  MoreOutlined,
  PlusOutlined,
  StarOutlined,
  SyncOutlined,
  ThunderboltOutlined,
} from '@ant-design/icons';
import dayjs from 'dayjs';
import { generateSshKeyCredential, getCredentials } from '../api/credentials';
import {
  createExecutionEnvironment,
  deleteExecutionEnvironment,
  getExecutionCapabilities,
  getExecutionEnvironmentPipelineImages,
  getExecutionEnvironments,
  prepullExecutionEnvironmentImages,
  testDraftExecutionEnvironment,
  testExecutionEnvironment,
  updateExecutionEnvironment,
} from '../api/environments';
import { useAuth } from '../hooks/useAuth';
import { palette, tintStyle, tokens, type ToneName } from '../theme';
import type {
  EnvDiagnostics,
  EnvPipelineImagesResult,
  ExecutionEnvAuthMode,
  ExecutionEnvKind,
  ExecutionEnvironment,
  ImageAuthPolicy,
  ImageProfile,
  ImagePullPolicy,
  RuntimeAdapter,
  TestExecutionEnvResult,
} from '../types';

const kindLabel: Record<ExecutionEnvKind, { label: string; tone: ToneName }> = {
  local_docker: { label: '本地 Docker', tone: 'blue' },
  remote_docker: { label: '远程容器主机', tone: 'teal' },
  kubernetes: { label: 'Kubernetes', tone: 'purple' },
};

const authModeLabel: Record<ExecutionEnvAuthMode, string> = {
  none: '无认证',
  tls: 'mTLS 证书',
  ssh: 'SSH 密钥',
  kubeconfig: 'Kubeconfig',
};

const runtimeAdapterMeta: Record<RuntimeAdapter, { label: string; short: string; tone: ToneName }> = {
  auto: { label: '自动适配（推荐）', short: 'auto', tone: 'blue' },
  docker_socket: { label: 'Docker Socket（支持 image_build）', short: 'docker_socket', tone: 'green' },
  ssh_cli_docker: { label: 'SSH CLI · Docker（无 dial-stdio）', short: 'ssh_cli_docker', tone: 'teal' },
  ssh_cli_podman: { label: 'SSH CLI · Podman（兼容 3.x/4.x/5.x）', short: 'ssh_cli_podman', tone: 'purple' },
  ssh_cli_sudo_docker: { label: 'SSH CLI · sudo -n docker', short: 'ssh_cli_sudo_docker', tone: 'orange' },
  ssh_cli_sudo_podman: { label: 'SSH CLI · sudo -n podman', short: 'ssh_cli_sudo_podman', tone: 'orange' },
};

const checkStatusTone: Record<string, { label: string; tone: ToneName }> = {
  ok: { label: '通过', tone: 'green' },
  warn: { label: '告警', tone: 'orange' },
  fail: { label: '失败', tone: 'red' },
  skip: { label: '跳过', tone: 'gray' },
};

const imageCheckStatusTone: Record<string, { label: string; tone: ToneName }> = {
  READY: { label: '已就绪 (本地)', tone: 'green' },
  PULLABLE: { label: '可拉取', tone: 'blue' },
  ACTION_REQUIRED: { label: '待处理', tone: 'red' },
  SKIPPED: { label: '已跳过', tone: 'gray' },
};

function parseMappingLines(raw?: string): Record<string, string> {
  const out: Record<string, string> = {};
  if (!raw) return out;
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const eqIdx = trimmed.indexOf('=');
    const arrowIdx = trimmed.indexOf('->');
    const sep = eqIdx > 0 ? eqIdx : arrowIdx;
    const sepLen = eqIdx > 0 ? 1 : 2;
    if (sep <= 0) continue;
    const k = trimmed.slice(0, sep).trim();
    const v = trimmed.slice(sep + sepLen).trim();
    if (k && v) out[k] = v;
  }
  return out;
}

function formatMappingLines(map?: Record<string, string>): string {
  if (!map) return '';
  return Object.entries(map)
    .map(([k, v]) => `${k}=${v}`)
    .join('\n');
}

function parseImageListLines(raw?: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  if (!raw) return out;
  for (const part of raw.split(/[\r\n,]+/)) {
    const trimmed = part.trim();
    if (trimmed && !seen.has(trimmed)) {
      seen.add(trimmed);
      out.push(trimmed);
    }
  }
  return out;
}

function formatImageListLines(items?: string[]): string {
  return (items ?? []).join('\n');
}

function parseSshUriParts(uri: string): { user: string; host: string; port: string } {
  const trimmed = uri.trim();
  const match = trimmed.match(/^ssh:\/\/(?:([^@/\s]+)@)?([^:/\s]+)(?::(\d+))?$/);
  if (!match) return { user: 'root', host: '', port: '22' };
  return {
    user: match[1] || 'root',
    host: match[2] || '',
    port: match[3] || '22',
  };
}

function buildSshUri(user: string, host: string, port: string): string {
  const h = host.trim();
  if (!h) return '';
  const u = user.trim();
  const p = port.trim();
  const userPart = u ? `${u}@` : '';
  const portPart = p && p !== '22' ? `:${p}` : '';
  return `ssh://${userPart}${h}${portPart}`;
}

async function copyCmdText(text: string, label = '修复命令') {
  try {
    await navigator.clipboard.writeText(text);
    message.success(`${label}已复制`);
  } catch {
    message.warning(`自动复制失败，请手动选中复制${label}`);
  }
}

function renderDiagnosticsCard(
  diag: EnvDiagnostics,
  options?: {
    currentAdapter?: RuntimeAdapter;
    onAdoptAdapter?: (adapter: RuntimeAdapter) => void;
  }
) {
  const effectiveMeta = diag.effective_adapter
    ? runtimeAdapterMeta[diag.effective_adapter as RuntimeAdapter]
    : undefined;
  const recommendedAdapter = diag.recommended_adapter as RuntimeAdapter | undefined;
  const recommendedMeta = recommendedAdapter ? runtimeAdapterMeta[recommendedAdapter] : undefined;
  const canAdoptRecommended =
    Boolean(options?.onAdoptAdapter) &&
    Boolean(recommendedAdapter) &&
    recommendedAdapter !== options?.currentAdapter;

  return (
    <Card size="small" style={{ marginTop: 8, background: 'rgba(0, 0, 0, 0.02)' }}>
      <Space direction="vertical" size="small" style={{ width: '100%' }}>
        <Space wrap size={[6, 6]} align="center">
          {diag.detected_runtime && (
            <Tag bordered={false} style={tintStyle('blue')}>
              运行时：{diag.detected_runtime}
            </Tag>
          )}
          {diag.remote_user && (
            <Tag bordered={false} style={tintStyle('teal')}>
              远端用户：{diag.remote_user}
            </Tag>
          )}
          {diag.target_platform && (
            <Tag bordered={false} style={tintStyle('purple')}>
              目标架构：{diag.target_platform}
            </Tag>
          )}
          {recommendedMeta && (
            <Tag bordered={false} style={tintStyle(recommendedMeta.tone)}>
              推荐通道：{recommendedMeta.short}
            </Tag>
          )}
          {effectiveMeta && (
            <Tag bordered={false} style={tintStyle('green')}>
              生效通道：{effectiveMeta.short}
            </Tag>
          )}
          {canAdoptRecommended && recommendedAdapter && recommendedMeta && (
            <Button
              size="small"
              type="link"
              icon={<ThunderboltOutlined />}
              style={{ paddingInline: 4 }}
              onClick={() => options?.onAdoptAdapter?.(recommendedAdapter)}
            >
              采纳推荐通道 ({recommendedMeta.short})
            </Button>
          )}
        </Space>

        {diag.checks && diag.checks.length > 0 && (
          <Space direction="vertical" size={6} style={{ width: '100%' }}>
            {diag.checks.map((chk) => {
              const st = checkStatusTone[chk.status] || { label: chk.status, tone: 'gray' as ToneName };
              return (
                <div
                  key={`${chk.key}-${chk.label}`}
                  style={{ display: 'flex', alignItems: 'flex-start', gap: 8, fontSize: 13 }}
                >
                  <Tag bordered={false} style={{ ...tintStyle(st.tone), flexShrink: 0 }}>
                    {st.label}
                  </Tag>
                  <div>
                    <Typography.Text strong style={{ marginRight: 6 }}>
                      {chk.label}：
                    </Typography.Text>
                    <Typography.Text type="secondary">{chk.detail}</Typography.Text>
                  </div>
                </div>
              );
            })}
          </Space>
        )}

        {diag.image_checks && diag.image_checks.length > 0 && (
          <div style={{ marginTop: 4 }}>
            <Typography.Text strong style={{ fontSize: 13, display: 'block', marginBottom: 6 }}>
              镜像可用性预检 ({diag.image_checks.length})
            </Typography.Text>
            <Space direction="vertical" size={8} style={{ width: '100%' }}>
              {diag.image_checks.map((imgChk) => {
                const st = imageCheckStatusTone[imgChk.status] || {
                  label: imgChk.status,
                  tone: 'gray' as ToneName,
                };
                const rewritten =
                  imgChk.resolved_image && imgChk.resolved_image !== imgChk.image;
                return (
                  <div
                    key={`${imgChk.image}-${imgChk.resolved_image}`}
                    style={{
                      padding: '8px 10px',
                      borderRadius: 6,
                      background: 'rgba(255, 255, 255, 0.72)',
                      border: `1px solid ${palette.border}`,
                    }}
                  >
                    <Space wrap size={6} align="center" style={{ marginBottom: 4 }}>
                      <Tag bordered={false} style={tintStyle(st.tone)}>
                        {st.label}
                      </Tag>
                      <Typography.Text strong className="sm-mono" style={{ fontSize: 12 }}>
                        {imgChk.image}
                      </Typography.Text>
                      {rewritten && (
                        <Typography.Text type="secondary" className="sm-mono" style={{ fontSize: 12 }}>
                          → {imgChk.resolved_image}
                        </Typography.Text>
                      )}
                      {imgChk.credential_name && (
                        <Tag bordered={false} style={tintStyle('purple')}>
                          凭证：{imgChk.credential_name}
                        </Tag>
                      )}
                    </Space>
                    <div style={{ fontSize: 12 }}>
                      <Typography.Text type="secondary">{imgChk.detail}</Typography.Text>
                    </div>
                    {imgChk.fix_commands && imgChk.fix_commands.length > 0 && (
                      <Space direction="vertical" size={6} style={{ width: '100%', marginTop: 6 }}>
                        {imgChk.fix_commands.map((fx) => (
                          <div key={`${imgChk.image}-${fx.title}`}>
                            <div
                              style={{
                                display: 'flex',
                                justifyContent: 'space-between',
                                alignItems: 'center',
                                marginBottom: 2,
                              }}
                            >
                              <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                                {fx.title}
                              </Typography.Text>
                              <Button
                                size="small"
                                icon={<CopyOutlined />}
                                onClick={() => copyCmdText(fx.command)}
                              >
                                复制命令
                              </Button>
                            </div>
                            <Input.TextArea
                              readOnly
                              autoSize={{ minRows: 1, maxRows: 4 }}
                              className="sm-mono"
                              value={fx.command}
                            />
                          </div>
                        ))}
                      </Space>
                    )}
                  </div>
                );
              })}
            </Space>
          </div>
        )}

        {diag.fix_commands && diag.fix_commands.length > 0 && (
          <div style={{ marginTop: 4 }}>
            <Typography.Text strong style={{ fontSize: 13, display: 'block', marginBottom: 6 }}>
              排查与一键修复建议
            </Typography.Text>
            <Space direction="vertical" size="small" style={{ width: '100%' }}>
              {diag.fix_commands.map((fx) => (
                <div key={fx.title}>
                  <div
                    style={{
                      display: 'flex',
                      justifyContent: 'space-between',
                      alignItems: 'center',
                      marginBottom: 4,
                    }}
                  >
                    <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                      {fx.title}
                    </Typography.Text>
                    <Button
                      size="small"
                      icon={<CopyOutlined />}
                      onClick={() => copyCmdText(fx.command)}
                    >
                      复制命令
                    </Button>
                  </div>
                  <Input.TextArea
                    readOnly
                    autoSize={{ minRows: 1, maxRows: 3 }}
                    className="sm-mono"
                    value={fx.command}
                  />
                </div>
              ))}
            </Space>
          </div>
        )}
      </Space>
    </Card>
  );
}

const Environments: React.FC = () => {
  const queryClient = useQueryClient();
  const { modal } = App.useApp();
  const { hasGlobalPerm } = useAuth();
  const canManage = hasGlobalPerm('environment.manage');
  const canManageGlobalCreds = hasGlobalPerm('credential.manage');

  const [drawerOpen, setDrawerOpen] = useState(false);
  const [editTarget, setEditTarget] = useState<ExecutionEnvironment | null>(null);
  const [detailEnv, setDetailEnv] = useState<ExecutionEnvironment | null>(null);
  const [testingRowId, setTestingRowId] = useState<string | null>(null);
  const [modalProbing, setModalProbing] = useState(false);
  const [modalPrepulling, setModalPrepulling] = useState(false);
  const [aggregatingImages, setAggregatingImages] = useState(false);
  const [offlineScriptLoading, setOfflineScriptLoading] = useState(false);
  const [offlineScriptData, setOfflineScriptData] = useState<EnvPipelineImagesResult | null>(null);
  const [draftTesting, setDraftTesting] = useState(false);
  const [savingAndProbing, setSavingAndProbing] = useState(false);
  const [draftResult, setDraftResult] = useState<TestExecutionEnvResult | null>(null);
  const [hostInputMode, setHostInputMode] = useState<'structured' | 'uri'>('structured');
  const [sshUser, setSshUser] = useState('root');
  const [sshHost, setSshHost] = useState('');
  const [sshPort, setSshPort] = useState('22');
  const [inlineSshGuide, setInlineSshGuide] = useState<{
    name: string;
    publicKey: string;
    installCommand: string;
  } | null>(null);
  const [form] = Form.useForm();

  const kindWatch: ExecutionEnvKind = Form.useWatch('kind', form) ?? 'remote_docker';
  const authModeWatch: ExecutionEnvAuthMode = Form.useWatch('auth_mode', form) ?? 'ssh';
  const runtimeAdapterWatch: RuntimeAdapter = Form.useWatch('runtime_adapter', form) ?? 'auto';
  const dockerHostWatch: string = Form.useWatch('docker_host', form) ?? '';

  const { data: caps } = useQuery({
    queryKey: ['execution-capabilities'],
    queryFn: getExecutionCapabilities,
    retry: false,
  });

  const { data: environments, isLoading } = useQuery({
    queryKey: ['execution-environments'],
    queryFn: getExecutionEnvironments,
  });

  const { data: credsData } = useQuery({
    queryKey: ['credentials-all'],
    queryFn: () => getCredentials(1, 100),
    enabled: canManage,
  });

  const createMut = useMutation({
    mutationFn: createExecutionEnvironment,
    onError: (e: Error) => message.error(e.message),
  });

  const updateMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: Parameters<typeof updateExecutionEnvironment>[1] }) =>
      updateExecutionEnvironment(id, payload),
    onError: (e: Error) => message.error(e.message),
  });

  const generateSshMut = useMutation({
    mutationFn: generateSshKeyCredential,
    onSuccess: (res) => {
      message.success(`已生成 SSH 密钥凭证「${res.credential.name}」并自动选中`);
      queryClient.invalidateQueries({ queryKey: ['credentials-all'] });
      queryClient.invalidateQueries({ queryKey: ['credentials'] });
      form.setFieldValue('credential_id', res.credential.id);
      setDraftResult(null);
      setInlineSshGuide({
        name: res.credential.name,
        publicKey: res.public_key,
        installCommand: res.install_command,
      });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const closeDrawer = () => {
    setDrawerOpen(false);
    setEditTarget(null);
    setDraftResult(null);
    setInlineSshGuide(null);
    setSshUser('root');
    setSshHost('');
    setSshPort('22');
    form.resetFields();
  };

  const openCreate = () => {
    setEditTarget(null);
    setDraftResult(null);
    setInlineSshGuide(null);
    setHostInputMode('structured');
    setSshUser('root');
    setSshHost('');
    setSshPort('22');
    form.resetFields();
    form.setFieldsValue({
      kind: 'remote_docker',
      auth_mode: 'ssh',
      runtime_adapter: 'auto',
      default_registry_credential_id: undefined,
      registry_credential_ids: [],
      ip_auth_policy: 'auto_by_domain',
      ip_pull_policy: 'if_not_present',
      ip_git_clone_image: '',
      ip_kaniko_image: '',
      ip_helm_image: '',
      ip_default_build_image: '',
      ip_default_runtime_image: '',
      ip_registry_mirrors_text: '',
      ip_image_aliases_text: '',
      ip_required_images_text: '',
      enabled: true,
      is_default: false,
    });
    setDrawerOpen(true);
  };

  const openEdit = (env: ExecutionEnvironment) => {
    setEditTarget(env);
    setDraftResult(null);
    setInlineSshGuide(null);
    const resolvedAuth = env.auth_mode || (env.kind === 'kubernetes' ? 'kubeconfig' : 'none');
    if (env.kind === 'remote_docker' && resolvedAuth === 'ssh' && env.docker_host) {
      const parts = parseSshUriParts(env.docker_host);
      setSshUser(parts.user);
      setSshHost(parts.host);
      setSshPort(parts.port);
      setHostInputMode(parts.host ? 'structured' : 'uri');
    } else {
      setHostInputMode('uri');
    }
    form.resetFields();
    const ip = env.image_profile ?? {};
    form.setFieldsValue({
      name: env.name,
      description: env.description || '',
      kind: env.kind,
      docker_host: env.docker_host || '',
      auth_mode: resolvedAuth,
      runtime_adapter: env.runtime_adapter || 'auto',
      credential_id: env.credential_id || undefined,
      default_registry_credential_id: env.default_registry_credential_id || undefined,
      registry_credential_ids: (env.registries ?? []).map((r) => r.credential_id),
      ip_auth_policy: ip.image_auth_policy || 'auto_by_domain',
      ip_pull_policy: ip.pull_policy || 'if_not_present',
      ip_git_clone_image: ip.git_clone_image || '',
      ip_kaniko_image: ip.kaniko_image || '',
      ip_helm_image: ip.helm_image || '',
      ip_default_build_image: ip.default_build_image || '',
      ip_default_runtime_image: ip.default_runtime_image || '',
      ip_registry_mirrors_text: formatMappingLines(ip.registry_mirrors),
      ip_image_aliases_text: formatMappingLines(ip.image_aliases),
      ip_required_images_text: formatImageListLines(ip.required_images),
      k8s_namespace: env.k8s_namespace || '',
      enabled: env.enabled ?? true,
      is_default: env.is_default,
    });
    setDrawerOpen(true);
  };

  const handleSelectKind = (val: ExecutionEnvKind) => {
    form.setFieldValue('kind', val);
    setDraftResult(null);
    setInlineSshGuide(null);
    if (val === 'kubernetes') {
      form.setFieldsValue({ auth_mode: 'kubeconfig', credential_id: undefined });
    } else if (val === 'local_docker') {
      form.setFieldsValue({ auth_mode: 'none', credential_id: undefined, docker_host: '' });
    } else {
      setHostInputMode('structured');
      form.setFieldsValue({
        auth_mode: 'ssh',
        runtime_adapter: 'auto',
        credential_id: undefined,
      });
    }
  };

  const syncStructuredHost = (nextUser: string, nextHost: string, nextPort: string) => {
    setSshUser(nextUser);
    setSshHost(nextHost);
    setSshPort(nextPort);
    form.setFieldValue('docker_host', buildSshUri(nextUser, nextHost, nextPort));
    setDraftResult(null);
  };

  const handleInlineGenerateSsh = () => {
    const rawName = String(form.getFieldValue('name') || '').trim();
    const suffix = String(Date.now()).slice(-4);
    const credName = rawName ? `${rawName}-ssh-${suffix}` : `env-ssh-${suffix}`;
    generateSshMut.mutate({
      name: credName,
      scope: 'global',
      comment: `sunmao-${credName}`,
    });
  };

  const buildRegistryBindings = (ids?: string[]) =>
    (ids ?? []).map((cid, idx) => ({
      credential_id: cid,
      repo_prefix: '',
      priority: (idx + 1) * 10,
    }));

  const openOfflineScriptModal = async (envId: string) => {
    setOfflineScriptLoading(true);
    try {
      const data = await getExecutionEnvironmentPipelineImages(envId);
      setOfflineScriptData(data);
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '加载关联流水线镜像清单失败');
    } finally {
      setOfflineScriptLoading(false);
    }
  };

  const handleAggregateFromPipelines = async () => {
    if (!editTarget) return;
    setAggregatingImages(true);
    try {
      const res = await getExecutionEnvironmentPipelineImages(editTarget.id);
      const existing = parseImageListLines(form.getFieldValue('ip_required_images_text'));
      const merged = [...existing];
      let added = 0;
      for (const item of res.static_images) {
        if (!merged.includes(item.image)) {
          merged.push(item.image);
          added += 1;
        }
      }
      form.setFieldValue('ip_required_images_text', merged.join('\n'));
      setDraftResult(null);
      if (res.pipeline_count === 0) {
        message.info('当前暂无引用此执行环境的流水线');
      } else {
        message.success(
          `已扫描 ${res.pipeline_count} 条关联流水线，新增 ${added} 个静态镜像（共 ${merged.length} 个）`
        );
      }
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '汇总关联流水线镜像失败');
    } finally {
      setAggregatingImages(false);
    }
  };

  const buildImageProfilePayload = (v: Record<string, unknown>): ImageProfile | Record<string, never> => {
    const authPolicy = (String(v.ip_auth_policy || 'auto_by_domain') as ImageAuthPolicy);
    const pullPolicy = (String(v.ip_pull_policy || 'if_not_present') as ImagePullPolicy);
    const gitClone = String(v.ip_git_clone_image || '').trim();
    const kaniko = String(v.ip_kaniko_image || '').trim();
    const helm = String(v.ip_helm_image || '').trim();
    const buildImg = String(v.ip_default_build_image || '').trim();
    const runtimeImg = String(v.ip_default_runtime_image || '').trim();
    const mirrors = parseMappingLines(v.ip_registry_mirrors_text as string | undefined);
    const aliases = parseMappingLines(v.ip_image_aliases_text as string | undefined);
    const required = parseImageListLines(v.ip_required_images_text as string | undefined);

    const hasSavedProfile =
      Boolean(editTarget?.image_profile) &&
      Object.keys(editTarget?.image_profile ?? {}).length > 0;
    const hasCustomValue =
      authPolicy !== 'auto_by_domain' ||
      pullPolicy !== 'if_not_present' ||
      Boolean(gitClone || kaniko || helm || buildImg || runtimeImg) ||
      Object.keys(mirrors).length > 0 ||
      Object.keys(aliases).length > 0 ||
      required.length > 0;

    if (!hasSavedProfile && !hasCustomValue) {
      return {};
    }

    return {
      image_auth_policy: authPolicy,
      pull_policy: pullPolicy,
      ...(gitClone ? { git_clone_image: gitClone } : {}),
      ...(kaniko ? { kaniko_image: kaniko } : {}),
      ...(helm ? { helm_image: helm } : {}),
      ...(buildImg ? { default_build_image: buildImg } : {}),
      ...(runtimeImg ? { default_runtime_image: runtimeImg } : {}),
      image_aliases: aliases,
      registry_mirrors: mirrors,
      required_images: required,
    };
  };

  const handleSave = async (autoProbe: boolean) => {
    await form.validateFields();
    const v = form.getFieldsValue(true);
    const defaultRegId = v.default_registry_credential_id || null;
    const registries = buildRegistryBindings(v.registry_credential_ids as string[] | undefined);
    const payload = {
      name: String(v.name).trim(),
      description: v.description || '',
      kind: v.kind as ExecutionEnvKind,
      docker_host: v.kind === 'remote_docker' ? String(v.docker_host || '').trim() : null,
      auth_mode:
        v.kind === 'kubernetes'
          ? ('kubeconfig' as const)
          : v.kind === 'local_docker'
            ? ('none' as const)
            : (v.auth_mode as ExecutionEnvAuthMode),
      runtime_adapter:
        v.kind === 'remote_docker'
          ? ((v.runtime_adapter || 'auto') as RuntimeAdapter)
          : ('auto' as const),
      credential_id:
        v.kind === 'local_docker' || (v.kind === 'remote_docker' && v.auth_mode === 'none')
          ? null
          : v.credential_id ?? null,
      default_registry_credential_id: defaultRegId,
      clear_default_registry: !defaultRegId,
      registries,
      image_profile: buildImageProfilePayload(v),
      k8s_namespace: v.kind === 'kubernetes' ? v.k8s_namespace || null : null,
      enabled: v.enabled ?? true,
      is_default: !!v.is_default,
    };

    try {
      setSavingAndProbing(true);
      const saved = editTarget
        ? await updateMut.mutateAsync({ id: editTarget.id, payload })
        : await createMut.mutateAsync(payload);

      message.success(editTarget ? '执行环境已更新' : '执行环境已登记');
      closeDrawer();

      if (autoProbe && saved?.id) {
        try {
          const probeRes = await testExecutionEnvironment(saved.id);
          if (probeRes.ok) {
            message.success(`连通性探测通过：${probeRes.message}`);
          } else {
            message.warning(`已保存，但探测未通过：${probeRes.message}`);
            if (probeRes.diagnostics) {
              setDetailEnv({
                ...saved,
                last_test_ok: probeRes.ok,
                last_test_message: probeRes.message,
                last_test_details: probeRes.diagnostics,
                detected_runtime: probeRes.diagnostics.detected_runtime ?? saved.detected_runtime,
              });
            }
          }
        } catch (probeErr: unknown) {
          message.warning(
            `环境已保存，自动探测失败：${probeErr instanceof Error ? probeErr.message : '未知错误'}`
          );
        }
      }

      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
    } finally {
      setSavingAndProbing(false);
    }
  };

  const handleDraftTest = async () => {
    try {
      await form.validateFields([
        'kind',
        'docker_host',
        'auth_mode',
        'runtime_adapter',
        'credential_id',
        'k8s_namespace',
      ]);
      const v = form.getFieldsValue(true);
      setDraftTesting(true);
      setDraftResult(null);
      const res = await testDraftExecutionEnvironment({
        kind: v.kind,
        docker_host: v.kind === 'remote_docker' ? String(v.docker_host || '').trim() : null,
        auth_mode: v.kind === 'kubernetes' ? 'kubeconfig' : v.kind === 'local_docker' ? 'none' : v.auth_mode,
        runtime_adapter: v.kind === 'remote_docker' ? v.runtime_adapter || 'auto' : 'auto',
        credential_id: v.credential_id ?? null,
        default_registry_credential_id: v.default_registry_credential_id ?? null,
        registries: buildRegistryBindings(v.registry_credential_ids as string[] | undefined),
        image_profile: buildImageProfilePayload(v),
        k8s_namespace: v.kind === 'kubernetes' ? v.k8s_namespace || null : null,
      });
      setDraftResult(res);
    } catch (e: unknown) {
      if (e instanceof Error) message.error(e.message);
    } finally {
      setDraftTesting(false);
    }
  };

  const handleRowTest = async (env: ExecutionEnvironment) => {
    setTestingRowId(env.id);
    try {
      const res = await testExecutionEnvironment(env.id);
      if (res.ok) {
        message.success(res.message);
      } else {
        message.error(res.message);
        if (res.diagnostics) {
          setDetailEnv({
            ...env,
            last_test_ok: res.ok,
            last_test_message: res.message,
            last_test_details: res.diagnostics,
            detected_runtime: res.diagnostics.detected_runtime ?? env.detected_runtime,
          });
        }
      }
      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
    } catch (e: unknown) {
      message.error(e instanceof Error ? e.message : '探测失败');
    } finally {
      setTestingRowId(null);
    }
  };

  const handleDelete = async (env: ExecutionEnvironment) => {
    try {
      await deleteExecutionEnvironment(env.id, false);
      message.success('执行环境已删除');
      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : '删除失败';
      if (msg.includes('正被以下管道引用')) {
        modal.confirm({
          title: `执行环境「${env.name}」仍被引用`,
          content: `${msg}。确定要强制删除吗？`,
          okText: '强制删除',
          okButtonProps: { danger: true },
          cancelText: '取消',
          onOk: async () => {
            await deleteExecutionEnvironment(env.id, true);
            message.success('执行环境已强制删除');
            queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
          },
        });
      } else {
        message.error(msg);
      }
    }
  };

  const filteredCredentials = (credsData?.items ?? []).filter((c) => {
    if (c.scope === 'project') return false;
    const caps = c.capabilities ?? [];
    if (kindWatch === 'kubernetes') {
      return caps.includes('kubeconfig') || c.cred_type === 'kubeconfig';
    }
    if (kindWatch === 'remote_docker' && authModeWatch === 'tls') {
      return caps.includes('docker_tls') || c.cred_type === 'docker_tls';
    }
    if (kindWatch === 'remote_docker' && authModeWatch === 'ssh') {
      return caps.includes('ssh') || c.cred_type === 'ssh_key';
    }
    return false;
  });

  const globalRegistryCredentials = (credsData?.items ?? []).filter(
    (c) =>
      c.scope !== 'project' &&
      ((c.capabilities?.includes('registry_auth') ?? false) || c.cred_type === 'registry')
  );

  const columns = [
    {
      title: '名称',
      key: 'name',
      ellipsis: true,
      render: (_: unknown, r: ExecutionEnvironment) => (
        <div style={{ minWidth: 0, width: '100%' }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
            <Typography.Text strong ellipsis={{ tooltip: true }} style={{ flex: '1 1 auto', minWidth: 0 }}>
              {r.name}
            </Typography.Text>
            {r.is_default && (
              <Tag bordered={false} style={{ ...tintStyle('orange'), flex: 'none', margin: 0 }}>
                默认
              </Tag>
            )}
          </div>
          {r.description && (
            <Typography.Text type="secondary" ellipsis={{ tooltip: true }} style={{ fontSize: 12, width: '100%' }}>
              {r.description}
            </Typography.Text>
          )}
        </div>
      ),
    },
    {
      title: '种类',
      dataIndex: 'kind',
      key: 'kind',
      width: 112,
      render: (k: ExecutionEnvKind) => {
        const meta = kindLabel[k] || { label: k, tone: 'gray' as ToneName };
        return (
          <Tag bordered={false} style={tintStyle(meta.tone)}>
            {meta.label}
          </Tag>
        );
      },
    },
    {
      title: '目标地址 / 命名空间',
      key: 'target',
      ellipsis: true,
      render: (_: unknown, r: ExecutionEnvironment) => {
        const targetText =
          r.kind === 'kubernetes'
            ? r.k8s_namespace
              ? `ns: ${r.k8s_namespace}`
              : '默认命名空间'
            : r.docker_host || '本机 Docker';
        return (
          <Typography.Text className="sm-mono sm-cell-ellipsis" ellipsis={{ tooltip: true }}>
            {targetText}
          </Typography.Text>
        );
      },
    },
    {
      title: '认证与执行通道',
      key: 'auth',
      ellipsis: true,
      render: (_: unknown, r: ExecutionEnvironment) => {
        const mode = r.auth_mode || 'none';
        const effectiveAdapter =
          r.last_test_details?.effective_adapter ||
          r.last_test_details?.recommended_adapter ||
          (r.runtime_adapter && r.runtime_adapter !== 'auto' ? r.runtime_adapter : undefined);
        const adapterMeta = effectiveAdapter
          ? runtimeAdapterMeta[effectiveAdapter as RuntimeAdapter]
          : undefined;
        const boundCount = r.registries?.length ?? 0;
        const adapterText =
          r.kind === 'remote_docker'
            ? r.runtime_adapter === 'auto' && adapterMeta
              ? `auto → ${adapterMeta.short}`
              : runtimeAdapterMeta[r.runtime_adapter || 'auto']?.short || r.runtime_adapter || 'auto'
            : '';
        return (
          <Space size={4} wrap style={{ maxWidth: '100%' }}>
            <Tag bordered={false} style={tintStyle('gray')}>
              {authModeLabel[mode] || mode}
            </Tag>
            {adapterText && (
              <Tooltip title={r.detected_runtime || adapterText}>
                <Tag bordered={false} style={tintStyle(adapterMeta?.tone || 'blue')}>
                  {adapterText}
                </Tag>
              </Tooltip>
            )}
            {r.credential_name && (
              <Typography.Text type="secondary" ellipsis={{ tooltip: true }} className="sm-cell-ellipsis">
                {r.credential_name}
              </Typography.Text>
            )}
            {(r.default_registry_credential_name || boundCount > 0) && (
              <Space size={4} wrap>
                <Tag bordered={false} style={tintStyle('purple')}>
                  镜像仓: {r.default_registry_credential_name || r.registries?.[0]?.credential_name}
                  {boundCount > (r.default_registry_credential_name ? 0 : 1) ? ` (+${boundCount})` : ''}
                </Tag>
              </Space>
            )}
          </Space>
        );
      },
    },
    {
      title: '状态',
      key: 'enabled',
      width: 72,
      render: (_: unknown, r: ExecutionEnvironment) => {
        const enabled = r.enabled !== false;
        return (
          <Tag bordered={false} style={tintStyle(enabled ? 'green' : 'gray')}>
            {enabled ? '启用' : '停用'}
          </Tag>
        );
      },
    },
    {
      title: '最近探测',
      key: 'last_test',
      width: 140,
      render: (_: unknown, r: ExecutionEnvironment) => {
        if (r.last_test_ok === undefined || r.last_test_ok === null) {
          return <Typography.Text type="secondary">未探测</Typography.Text>;
        }
        return (
          <Space size={4} style={{ maxWidth: '100%' }}>
            <Tooltip title={r.last_test_message || (r.last_test_ok ? '连通' : '异常')}>
              <Tag
                bordered={false}
                style={{
                  ...tintStyle(r.last_test_ok ? 'green' : 'red'),
                  cursor: r.last_test_details ? 'pointer' : 'default',
                  margin: 0,
                }}
                onClick={() => {
                  if (r.last_test_details) setDetailEnv(r);
                }}
              >
                {r.last_test_ok ? '连通' : '异常'}
              </Tag>
            </Tooltip>
            {r.last_tested_at && (
              <Typography.Text type="secondary" ellipsis={{ tooltip: true }} style={{ fontSize: 12, minWidth: 0 }}>
                {dayjs(r.last_tested_at).fromNow()}
              </Typography.Text>
            )}
            {r.last_test_details && (
              <Tooltip title="诊断详情">
                <Button
                  type="text"
                  size="small"
                  aria-label="诊断详情"
                  icon={<InfoCircleOutlined />}
                  onClick={() => setDetailEnv(r)}
                />
              </Tooltip>
            )}
          </Space>
        );
      },
    },
    ...(canManage
      ? [
          {
            title: '操作',
            key: 'actions',
            width: 112,
            render: (_: unknown, r: ExecutionEnvironment) => (
              <Space size={4}>
                <Button
                  size="small"
                  icon={<ApiOutlined />}
                  loading={testingRowId === r.id}
                  onClick={() => handleRowTest(r)}
                >
                  测试
                </Button>
                <Dropdown
                  trigger={['click']}
                  menu={{
                    items: [
                      ...(!r.is_default
                        ? [{
                            key: 'default',
                            icon: <StarOutlined />,
                            label: '设为默认',
                            onClick: () => {
                              updateMut
                                .mutateAsync({ id: r.id, payload: { is_default: true } })
                                .then(() => {
                                  message.success(`已将「${r.name}」设为默认`);
                                  queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
                                })
                                .catch(() => {});
                            },
                          }]
                        : []),
                      {
                        key: 'edit',
                        icon: <EditOutlined />,
                        label: '编辑',
                        onClick: () => openEdit(r),
                      },
                      {
                        key: 'delete',
                        danger: true,
                        label: '删除',
                        onClick: () => {
                          modal.confirm({
                            title: `确认删除执行环境「${r.name}」？`,
                            okText: '删除',
                            okButtonProps: { danger: true },
                            cancelText: '取消',
                            onOk: () => handleDelete(r),
                          });
                        },
                      },
                    ],
                  }}
                >
                  <Button size="small" icon={<MoreOutlined />} aria-label="更多操作" />
                </Dropdown>
              </Space>
            ),
          },
        ]
      : []),
  ];

  const kindCards: {
    value: ExecutionEnvKind;
    title: string;
    desc: string;
    icon: React.ReactNode;
    unavailable?: boolean;
  }[] = [
    {
      value: 'remote_docker',
      title: '远程容器主机',
      desc: 'Docker / Podman，支持 SSH 自适应与 mTLS',
      icon: <CloudServerOutlined style={{ fontSize: 18, color: palette.primary }} />,
    },
    {
      value: 'kubernetes',
      title: '外部 Kubernetes',
      desc: '通过全局 Kubeconfig 接入远程集群',
      icon: <ClusterOutlined style={{ fontSize: 18, color: '#af52de' }} />,
    },
    {
      value: 'local_docker',
      title: '本地 Docker',
      desc: '使用 SunMao 宿主本机 Docker Socket',
      icon: <DesktopOutlined style={{ fontSize: 18, color: '#0a84ff' }} />,
      unavailable: caps ? !caps.local_docker : false,
    },
  ];

  const isBusy = savingAndProbing || createMut.isPending || updateMut.isPending;

  return (
    <div>
      {caps && (
        <Card size="small" className="sm-glass" style={{ marginBottom: tokens.space.md }}>
          <Space wrap size="middle" style={{ width: '100%', justifyContent: 'space-between' }}>
            <Space wrap size="middle">
              <ClusterOutlined style={{ fontSize: 18, color: '#0071e3' }} />
              <span style={{ fontWeight: 600 }}>SunMao 宿主运行能力</span>
              <Tag bordered={false} style={tintStyle(caps.kubernetes ? 'green' : 'gray')}>
                {caps.kubernetes ? <CheckCircleOutlined /> : <CloseCircleOutlined />} 宿主 Kubernetes
              </Tag>
              <Tag bordered={false} style={tintStyle(caps.local_docker ? 'green' : 'gray')}>
                {caps.local_docker ? <CheckCircleOutlined /> : <CloseCircleOutlined />} 本地 Docker
              </Tag>
            </Space>
            <Typography.Text type="secondary" style={{ fontSize: 13 }}>
              {caps.default_tier_description}
            </Typography.Text>
          </Space>
        </Card>
      )}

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
        <h2 className="sm-page-title" style={{ margin: 0 }}>
          执行环境
        </h2>
        {canManage && (
          <Button type="primary" icon={<PlusOutlined />} onClick={openCreate}>
            登记环境
          </Button>
        )}
      </div>

      <Card className="sm-glass" size="small">
        <Table
          rowKey="id"
          tableLayout="fixed"
          size="small"
          loading={isLoading}
          dataSource={environments}
          columns={columns}
          pagination={{
            pageSize: 15,
            showSizeChanger: true,
            hideOnSinglePage: true,
            showTotal: (t) => `共 ${t} 个执行环境`,
          }}
        />
      </Card>

      <Drawer
        title={editTarget ? `编辑执行环境：${editTarget.name}` : '登记执行环境'}
        open={drawerOpen}
        width="min(680px, calc(100vw - 24px))"
        onClose={closeDrawer}
        destroyOnClose={false}
        footer={
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap' }}>
            <Button icon={<ApiOutlined />} loading={draftTesting} onClick={handleDraftTest}>
              测试连接与镜像仓
            </Button>
            <Space>
              <Button onClick={closeDrawer} disabled={isBusy}>
                取消
              </Button>
              <Button onClick={() => handleSave(false)} disabled={isBusy}>
                仅保存
              </Button>
              <Button type="primary" loading={isBusy} onClick={() => handleSave(true)}>
                保存并测试
              </Button>
            </Space>
          </div>
        }
      >
        <Form form={form} layout="vertical">
          <Form.Item name="kind" label="环境类型" rules={[{ required: true }]}>
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(185px, 1fr))', gap: 10 }}>
              {kindCards.map((item) => {
                const selected = kindWatch === item.value;
                return (
                  <div
                    key={item.value}
                    role="button"
                    tabIndex={0}
                    onClick={() => handleSelectKind(item.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault();
                        handleSelectKind(item.value);
                      }
                    }}
                    style={{
                      padding: '10px 12px',
                      borderRadius: tokens.radiusSm,
                      border: `1.5px solid ${selected ? palette.primary : palette.border}`,
                      background: selected ? 'rgba(0, 113, 227, 0.06)' : 'rgba(255, 255, 255, 0.5)',
                      cursor: 'pointer',
                      opacity: item.unavailable && !selected ? 0.72 : 1,
                      transition: 'all 0.16s ease',
                    }}
                  >
                    <Space size={8} align="center" style={{ marginBottom: 4 }}>
                      {item.icon}
                      <Typography.Text strong>{item.title}</Typography.Text>
                    </Space>
                    <div style={{ fontSize: 12, color: palette.textSecondary, lineHeight: 1.4 }}>{item.desc}</div>
                    {item.unavailable && (
                      <Tag bordered={false} style={{ ...tintStyle('orange'), marginTop: 6 }}>
                        当前宿主不可用
                      </Tag>
                    )}
                  </div>
                );
              })}
            </div>
          </Form.Item>

          {kindWatch === 'local_docker' && caps && !caps.local_docker && (
            <Alert
              type="warning"
              showIcon
              style={{ marginBottom: 16 }}
              message="当前 SunMao 宿主未检测到本地 Docker Socket（例如部署在 Kubernetes 集群内），保存后构建可能无法调度到本地 Docker。"
            />
          )}

          <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
            <Form.Item name="name" label="环境名称" rules={[{ required: true, message: '请输入环境名称' }]}>
              <Input placeholder="edge-docker / prod-k8s" />
            </Form.Item>
            <Form.Item name="description" label="说明">
              <Input placeholder="用途备注（可选）" />
            </Form.Item>
          </div>

          {kindWatch === 'remote_docker' && (
            <>
              <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
                <Form.Item name="auth_mode" label="连接认证方式" rules={[{ required: true }]}>
                  <Select
                    onChange={(val: ExecutionEnvAuthMode) => {
                      form.setFieldValue('credential_id', undefined);
                      setInlineSshGuide(null);
                      if (val !== 'ssh') {
                        form.setFieldValue('runtime_adapter', 'auto');
                        setHostInputMode('uri');
                      } else {
                        setHostInputMode('structured');
                      }
                      setDraftResult(null);
                    }}
                    options={[
                      { value: 'ssh', label: 'SSH 隧道（ssh:// + ssh_key，支持 Docker/Podman 自适应）' },
                      { value: 'tls', label: 'mTLS 证书（tcp:// + docker_tls 凭证）' },
                      { value: 'none', label: '无认证（仅限内网调试）' },
                    ]}
                  />
                </Form.Item>
                <Form.Item
                  name="runtime_adapter"
                  label="执行通道"
                  tooltip="auto 模式将在测试连接或首次运行前自动探测远端 Docker / Podman 最佳通道"
                >
                  <Select
                    onChange={() => setDraftResult(null)}
                    options={(Object.keys(runtimeAdapterMeta) as RuntimeAdapter[]).map((k) => ({
                      value: k,
                      label: runtimeAdapterMeta[k].label,
                      disabled: authModeWatch !== 'ssh' && k.startsWith('ssh_cli_'),
                    }))}
                  />
                </Form.Item>
              </div>

              {authModeWatch === 'ssh' && (
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 8 }}>
                  <Typography.Text strong style={{ fontSize: 13 }}>
                    目标主机地址（DOCKER_HOST）
                  </Typography.Text>
                  <Segmented
                    size="small"
                    value={hostInputMode}
                    onChange={(val) => {
                      const mode = val as 'structured' | 'uri';
                      setHostInputMode(mode);
                      if (mode === 'structured' && dockerHostWatch) {
                        const parts = parseSshUriParts(dockerHostWatch);
                        setSshUser(parts.user);
                        setSshHost(parts.host);
                        setSshPort(parts.port);
                      }
                    }}
                    options={[
                      { label: '结构化填写', value: 'structured' },
                      { label: '原始 URI', value: 'uri' },
                    ]}
                  />
                </div>
              )}

              {authModeWatch === 'ssh' && hostInputMode === 'structured' && (
                <div
                  style={{
                    display: 'grid',
                    gridTemplateColumns: '120px minmax(180px, 1fr) 90px',
                    gap: 8,
                    marginBottom: 8,
                  }}
                >
                  <Input
                    addonBefore="用户"
                    className="sm-mono"
                    value={sshUser}
                    placeholder="root"
                    onChange={(e) => syncStructuredHost(e.target.value, sshHost, sshPort)}
                  />
                  <Input
                    addonBefore="主机"
                    className="sm-mono"
                    value={sshHost}
                    placeholder="10.0.0.8"
                    onChange={(e) => syncStructuredHost(sshUser, e.target.value, sshPort)}
                  />
                  <Input
                    addonBefore="端口"
                    className="sm-mono"
                    value={sshPort}
                    placeholder="22"
                    onChange={(e) => syncStructuredHost(sshUser, sshHost, e.target.value)}
                  />
                </div>
              )}

              <Form.Item
                name="docker_host"
                label={authModeWatch === 'ssh' ? undefined : 'DOCKER_HOST'}
                rules={[
                  { required: true, message: '请输入目标主机地址' },
                  {
                    validator: (_, value: string) => {
                      const v = (value || '').trim();
                      if (!v) return Promise.resolve();
                      if (authModeWatch === 'ssh') {
                        if (!v.startsWith('ssh://')) {
                          return Promise.reject(new Error('SSH 模式地址须以 ssh:// 开头，例如 ssh://root@10.0.0.8'));
                        }
                        if (!/^ssh:\/\/[^/\s@]+@[^/\s:]+(?::\d+)?$/.test(v)) {
                          return Promise.reject(new Error('建议包含登录用户名，格式如 ssh://root@10.0.0.8 或 ssh://ops@10.0.0.8:2222'));
                        }
                      } else if (!/^(tcp|https?|unix):\/\//.test(v)) {
                        return Promise.reject(new Error('地址须以 tcp://、https:// 或 unix:// 开头'));
                      }
                      return Promise.resolve();
                    },
                  },
                ]}
                extra={
                  authModeWatch === 'ssh' && hostInputMode === 'structured' && dockerHostWatch ? (
                    <Typography.Text type="secondary" style={{ fontSize: 12 }}>
                      已拼接 URI：<span className="sm-mono">{dockerHostWatch}</span>
                    </Typography.Text>
                  ) : undefined
                }
              >
                <Input
                  className="sm-mono"
                  hidden={authModeWatch === 'ssh' && hostInputMode === 'structured'}
                  placeholder={authModeWatch === 'ssh' ? 'ssh://root@10.0.0.8' : 'tcp://10.0.0.8:2376'}
                  onChange={() => setDraftResult(null)}
                />
              </Form.Item>

              {authModeWatch !== 'none' && (
                <Form.Item
                  name="credential_id"
                  label={
                    <Space size={8}>
                      <span>{authModeWatch === 'tls' ? '关联全局 Docker TLS 凭证' : '关联全局 SSH 密钥凭证'}</span>
                      {authModeWatch === 'ssh' && canManageGlobalCreds && (
                        <Button
                          size="small"
                          type="link"
                          icon={<KeyOutlined />}
                          loading={generateSshMut.isPending}
                          style={{ paddingInline: 4, height: 'auto' }}
                          onClick={handleInlineGenerateSsh}
                        >
                          原地一键生成 SSH 密钥
                        </Button>
                      )}
                    </Space>
                  }
                  rules={[{ required: true, message: '请选择关联凭证' }]}
                >
                  <Select
                    showSearch
                    optionFilterProp="label"
                    placeholder={
                      authModeWatch === 'ssh'
                        ? '选择已有全局 SSH 密钥，或点击上方「原地一键生成」'
                        : '请在「凭据管理」提前创建全局 Docker TLS 凭证'
                    }
                    onChange={() => setDraftResult(null)}
                    options={filteredCredentials.map((c) => ({
                      value: c.id,
                      label: `${c.name} (${c.cred_type})`,
                    }))}
                  />
                </Form.Item>
              )}

              {inlineSshGuide && authModeWatch === 'ssh' && (
                <Alert
                  type="info"
                  showIcon
                  closable
                  onClose={() => setInlineSshGuide(null)}
                  style={{ marginBottom: 16 }}
                  message={`已生成密钥「${inlineSshGuide.name}」，请先在目标主机执行下方命令写入公钥，再点左下角「测试连接」`}
                  description={
                    <Space direction="vertical" size={8} style={{ width: '100%', marginTop: 6 }}>
                      <div>
                        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 4 }}>
                          <Typography.Text strong style={{ fontSize: 12 }}>
                            一行写入目标主机命令（可重复执行）
                          </Typography.Text>
                          <Button
                            size="small"
                            type="primary"
                            icon={<CopyOutlined />}
                            onClick={() => copyCmdText(inlineSshGuide.installCommand, '一行写入命令')}
                          >
                            复制命令
                          </Button>
                        </div>
                        <Input.TextArea
                          readOnly
                          autoSize={{ minRows: 2, maxRows: 4 }}
                          className="sm-mono"
                          value={inlineSshGuide.installCommand}
                        />
                      </div>
                      <Button
                        size="small"
                        icon={<CopyOutlined />}
                        onClick={() => copyCmdText(inlineSshGuide.publicKey, 'SSH 公钥')}
                      >
                        仅复制公钥 (id_ed25519.pub)
                      </Button>
                    </Space>
                  }
                />
              )}
            </>
          )}

          {kindWatch === 'kubernetes' && (
            <>
              <Form.Item
                name="credential_id"
                label="关联全局 Kubeconfig 凭证"
                rules={[{ required: true, message: '请选择 kubeconfig 凭证' }]}
              >
                <Select
                  showSearch
                  optionFilterProp="label"
                  placeholder="选择全局 kubeconfig 凭证"
                  onChange={() => setDraftResult(null)}
                  options={filteredCredentials.map((c) => ({
                    value: c.id,
                    label: c.name,
                  }))}
                />
              </Form.Item>
              <Form.Item name="k8s_namespace" label="默认构建命名空间（可选）">
                <Input className="sm-mono" placeholder="留空使用平台 executor.build_namespace" />
              </Form.Item>
            </>
          )}

          <Collapse
            size="small"
            defaultActiveKey={
              editTarget?.default_registry_credential_id ||
              (editTarget?.registries?.length ?? 0) > 0 ||
              (editTarget?.image_profile && Object.keys(editTarget.image_profile).length > 0)
                ? ['registries']
                : []
            }
            style={{ marginBottom: 16 }}
            items={[
              {
                key: 'registries',
                forceRender: true,
                label: (
                  <Space size={6}>
                    <CloudServerOutlined style={{ color: palette.primary }} />
                    <span>镜像仓库关联与镜像治理策略（可选）</span>
                  </Space>
                ),
                children: (
                  <>
                    <Form.Item
                      name="default_registry_credential_id"
                      label="默认镜像仓库凭证"
                      extra="当流水线步骤未显式指定 registry_credential 且未按域名命中关联仓时，自动回退使用此仓库"
                    >
                      <Select
                        allowClear
                        showSearch
                        optionFilterProp="label"
                        placeholder="选择全局镜像仓库凭证（可在「镜像仓库」页面添加）"
                        onChange={() => setDraftResult(null)}
                        options={globalRegistryCredentials.map((c) => ({
                          value: c.id,
                          label: c.account_url ? `${c.name} (${c.account_url})` : c.name,
                        }))}
                      />
                    </Form.Item>
                    <Form.Item
                      name="registry_credential_ids"
                      label="额外关联镜像仓库（多选，按域名自动匹配）"
                      extra="支持同时绑定多个全局镜像仓（如 Harbor 基础仓 + SWR 业务仓），测试连接时将一并验证仓库登录"
                    >
                      <Select
                        mode="multiple"
                        allowClear
                        showSearch
                        optionFilterProp="label"
                        placeholder="可选择多个全局镜像仓库"
                        onChange={() => setDraftResult(null)}
                        options={globalRegistryCredentials.map((c) => ({
                          value: c.id,
                          label: c.account_url ? `${c.name} (${c.account_url})` : c.name,
                        }))}
                      />
                    </Form.Item>
                    <Space style={{ display: 'flex', width: '100%' }} size={12} align="start">
                      <Form.Item
                        name="ip_auth_policy"
                        label="环境鉴权策略"
                        style={{ flex: 1 }}
                      >
                        <Select
                          onChange={() => setDraftResult(null)}
                          options={[
                            { value: 'auto_by_domain', label: '按域名自动匹配 (auto_by_domain)' },
                            { value: 'explicit', label: '必须显式绑定/凭证 (explicit)' },
                            { value: 'public', label: '匿名公开优先 (public)' },
                            { value: 'local_only', label: '纯本地离线 (local_only)' },
                          ]}
                        />
                      </Form.Item>
                      <Form.Item
                        name="ip_pull_policy"
                        label="默认拉取策略"
                        style={{ flex: 1 }}
                      >
                        <Select
                          onChange={() => setDraftResult(null)}
                          options={[
                            { value: 'if_not_present', label: '本地缺失时拉取 (if_not_present)' },
                            { value: 'always', label: '每次尝试拉取 (always)' },
                            { value: 'never', label: '禁止拉取 / 严格离线 (never)' },
                          ]}
                        />
                      </Form.Item>
                    </Space>
                    <Space style={{ display: 'flex', width: '100%' }} size={12} align="start">
                      <Form.Item
                        name="ip_git_clone_image"
                        label="Git 克隆工具镜像覆盖"
                        style={{ flex: 1 }}
                      >
                        <Input
                          className="sm-mono"
                          placeholder="如 harbor.corp/ci/alpine-git:v2.45"
                          onChange={() => setDraftResult(null)}
                        />
                      </Form.Item>
                      <Form.Item
                        name="ip_kaniko_image"
                        label="Kaniko 构建镜像覆盖"
                        style={{ flex: 1 }}
                      >
                        <Input
                          className="sm-mono"
                          placeholder="如 harbor.corp/ci/kaniko-executor:v1.23"
                          onChange={() => setDraftResult(null)}
                        />
                      </Form.Item>
                    </Space>
                    <Space style={{ display: 'flex', width: '100%' }} size={12} align="start">
                      <Form.Item
                        name="ip_helm_image"
                        label="Helm 工具镜像覆盖"
                        style={{ flex: 1 }}
                      >
                        <Input
                          className="sm-mono"
                          placeholder="如 harbor.corp/ci/helm:3.16.4"
                          onChange={() => setDraftResult(null)}
                        />
                      </Form.Item>
                      <Form.Item
                        name="ip_default_runtime_image"
                        label="Shell 默认运行镜像"
                        style={{ flex: 1 }}
                      >
                        <Input
                          className="sm-mono"
                          placeholder="步骤未指定 image 时回退（默认 alpine:3.19）"
                          onChange={() => setDraftResult(null)}
                        />
                      </Form.Item>
                    </Space>
                    <Form.Item
                      name="ip_default_build_image"
                      label="默认构建基线镜像（可选）"
                    >
                      <Input
                        className="sm-mono"
                        placeholder="如 harbor.corp/base/golang:1.23"
                        onChange={() => setDraftResult(null)}
                      />
                    </Form.Item>
                    <Form.Item
                      name="ip_registry_mirrors_text"
                      label="Registry Mirror 前缀重写（每行一条：源域名=目标镜像库前缀）"
                      extra="步骤未显式绑定冲突凭证时，自动将如 docker.io/library/nginx:alpine 重写为 harbor.corp/dockerhub-cache/library/nginx:alpine"
                    >
                      <Input.TextArea
                        className="sm-mono"
                        autoSize={{ minRows: 2, maxRows: 4 }}
                        placeholder={'docker.io=harbor.corp/dockerhub-cache\ngcr.io=harbor.corp/gcr-cache'}
                        onChange={() => setDraftResult(null)}
                      />
                    </Form.Item>
                    <Form.Item
                      name="ip_image_aliases_text"
                      label="精确镜像别名重写（每行一条：原镜像=内网替代镜像）"
                    >
                      <Input.TextArea
                        className="sm-mono"
                        autoSize={{ minRows: 2, maxRows: 4 }}
                        placeholder="alpine:3.19=harbor.corp/base/alpine:3.19"
                        onChange={() => setDraftResult(null)}
                      />
                    </Form.Item>
                    <Form.Item
                      name="ip_required_images_text"
                      label={
                        <Space size={8} wrap>
                          <span>预检关键镜像清单（每行或逗号分隔，最多 20 个）</span>
                          {editTarget && (
                            <>
                              <Button
                                size="small"
                                type="link"
                                style={{ paddingInline: 4 }}
                                loading={aggregatingImages}
                                onClick={handleAggregateFromPipelines}
                              >
                                从关联流水线汇总
                              </Button>
                              {editTarget.kind !== 'kubernetes' && (
                                <Button
                                  size="small"
                                  type="link"
                                  icon={<ExportOutlined />}
                                  style={{ paddingInline: 4 }}
                                  loading={offlineScriptLoading}
                                  onClick={() => openOfflineScriptModal(editTarget.id)}
                                >
                                  离线迁移脚本
                                </Button>
                              )}
                            </>
                          )}
                        </Space>
                      }
                      extra="测试连接时仅探测这里与工具槽位镜像，不会自动触发拉取"
                    >
                      <Input.TextArea
                        className="sm-mono"
                        autoSize={{ minRows: 2, maxRows: 4 }}
                        placeholder={'nginx:alpine\nharbor.corp/base/openjdk:21-jre'}
                        onChange={() => setDraftResult(null)}
                      />
                    </Form.Item>
                  </>
                ),
              },
            ]}
          />

          <Space size="large" style={{ marginBottom: 12 }}>
            <Form.Item name="enabled" label="启用状态" valuePropName="checked" style={{ marginBottom: 0 }}>
              <Switch checkedChildren="启用" unCheckedChildren="停用" />
            </Form.Item>
            <Form.Item
              name="is_default"
              label="设为同档位默认"
              valuePropName="checked"
              style={{ marginBottom: 0 }}
            >
              <Switch checkedChildren="是" unCheckedChildren="否" />
            </Form.Item>
          </Space>

          {draftResult && (
            <div style={{ marginTop: 8 }}>
              <Alert
                type={draftResult.ok ? 'success' : 'error'}
                message={draftResult.message}
                showIcon
              />
              {draftResult.diagnostics &&
                renderDiagnosticsCard(draftResult.diagnostics, {
                  currentAdapter: runtimeAdapterWatch,
                  onAdoptAdapter: (adapter) => {
                    form.setFieldValue('runtime_adapter', adapter);
                    message.success(`已采纳推荐通道：${adapter}`);
                  },
                })}
            </div>
          )}
        </Form>
      </Drawer>

      <Modal
        title={`执行环境诊断详情：${detailEnv?.name ?? ''}`}
        open={Boolean(detailEnv)}
        width={720}
        onCancel={() => setDetailEnv(null)}
        footer={[
          ...(canManage &&
          detailEnv &&
          (detailEnv.kind === 'local_docker' || detailEnv.kind === 'remote_docker')
            ? [
                <Button
                  key="offline-script"
                  icon={<ExportOutlined />}
                  loading={offlineScriptLoading}
                  onClick={() => openOfflineScriptModal(detailEnv.id)}
                >
                  离线迁移脚本
                </Button>,
              ]
            : []),
          ...(canManage &&
          detailEnv &&
          (detailEnv.kind === 'local_docker' || detailEnv.kind === 'remote_docker') &&
          detailEnv.image_profile?.pull_policy !== 'never' &&
          detailEnv.image_profile?.image_auth_policy !== 'local_only'
            ? [
                <Button
                  key="prepull"
                  icon={<CloudDownloadOutlined />}
                  loading={modalPrepulling}
                  onClick={async () => {
                    if (!detailEnv) return;
                    setModalPrepulling(true);
                    try {
                      const res = await prepullExecutionEnvironmentImages(detailEnv.id);
                      if (res.ok) {
                        message.success(res.message);
                      } else {
                        message.warning(res.message);
                      }
                      if (res.diagnostics) {
                        setDetailEnv({
                          ...detailEnv,
                          last_test_details: res.diagnostics,
                          detected_runtime:
                            res.diagnostics.detected_runtime ?? detailEnv.detected_runtime,
                        });
                      }
                      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
                    } catch (e: unknown) {
                      message.error(e instanceof Error ? e.message : '预拉取镜像失败');
                    } finally {
                      setModalPrepulling(false);
                    }
                  }}
                >
                  预拉取缺失镜像
                </Button>,
              ]
            : []),
          ...(canManage && detailEnv
            ? [
                <Button
                  key="recheck"
                  icon={<SyncOutlined />}
                  loading={modalProbing}
                  onClick={async () => {
                    if (!detailEnv) return;
                    setModalProbing(true);
                    try {
                      const res = await testExecutionEnvironment(detailEnv.id);
                      if (res.ok) {
                        message.success(res.message);
                      } else {
                        message.warning(res.message);
                      }
                      setDetailEnv({
                        ...detailEnv,
                        last_test_ok: res.ok,
                        last_test_message: res.message,
                        last_test_details: res.diagnostics ?? detailEnv.last_test_details,
                        detected_runtime:
                          res.diagnostics?.detected_runtime ?? detailEnv.detected_runtime,
                      });
                      queryClient.invalidateQueries({ queryKey: ['execution-environments'] });
                    } catch (e: unknown) {
                      message.error(e instanceof Error ? e.message : '重新确认失败');
                    } finally {
                      setModalProbing(false);
                    }
                  }}
                >
                  重新确认
                </Button>,
              ]
            : []),
          <Button key="close" type="primary" onClick={() => setDetailEnv(null)}>
            关闭
          </Button>,
        ]}
      >
        {detailEnv && (
          <div>
            {detailEnv.last_test_message && (
              <Alert
                type={detailEnv.last_test_ok ? 'success' : 'error'}
                message={detailEnv.last_test_message}
                showIcon
              />
            )}
            {detailEnv.last_test_details ? (
              renderDiagnosticsCard(detailEnv.last_test_details)
            ) : (
              <Typography.Text type="secondary">暂无结构化诊断记录，请点击列表中的「测试」重新探测。</Typography.Text>
            )}
          </div>
        )}
      </Modal>

      <Modal
        title={`批量离线镜像迁移脚本：${offlineScriptData?.environment_name ?? ''}`}
        open={Boolean(offlineScriptData)}
        width={760}
        onCancel={() => setOfflineScriptData(null)}
        footer={[
          <Button key="close" type="primary" onClick={() => setOfflineScriptData(null)}>
            关闭
          </Button>,
        ]}
      >
        {offlineScriptData && (
          <Space direction="vertical" size="middle" style={{ width: '100%' }}>
            <Space wrap size={6}>
              <Tag bordered={false} style={tintStyle('blue')}>
                关联流水线：{offlineScriptData.pipeline_count} 条
              </Tag>
              <Tag bordered={false} style={tintStyle('green')}>
                静态依赖镜像：{offlineScriptData.static_images.length} 个
              </Tag>
              <Tag bordered={false} style={tintStyle('purple')}>
                动态产物（免迁移）：{offlineScriptData.dynamic_artifacts.length} 个
              </Tag>
              <Tag bordered={false} style={tintStyle('teal')}>
                目标架构：{offlineScriptData.target_platform || 'linux/amd64'}
              </Tag>
              <Tag bordered={false} style={tintStyle('gray')}>
                通道：{offlineScriptData.runtime_adapter || 'docker'}
              </Tag>
            </Space>

            {offlineScriptData.static_images.length > 0 && (
              <div>
                <Typography.Text strong style={{ fontSize: 13, display: 'block', marginBottom: 6 }}>
                  关联流水线静态依赖镜像清单
                </Typography.Text>
                <Space direction="vertical" size={4} style={{ width: '100%' }}>
                  {offlineScriptData.static_images.map((item) => (
                    <div
                      key={`${item.image}-${item.resolved_image}`}
                      style={{
                        display: 'flex',
                        justifyContent: 'space-between',
                        gap: 8,
                        fontSize: 12,
                        padding: '4px 8px',
                        borderRadius: 6,
                        background: 'rgba(0, 0, 0, 0.02)',
                      }}
                    >
                      <Typography.Text className="sm-mono">{item.image}</Typography.Text>
                      <Space size={4} wrap>
                        {item.cached_status && (
                          <Tag bordered={false} style={tintStyle(item.cached_status === 'READY' ? 'green' : 'orange')}>
                            {item.cached_status}
                          </Tag>
                        )}
                        <Typography.Text type="secondary">
                          {item.pipelines.join(', ')}
                        </Typography.Text>
                      </Space>
                    </div>
                  ))}
                </Space>
              </div>
            )}

            <div>
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 4 }}>
                <Typography.Text strong style={{ fontSize: 13 }}>
                  步骤 1：在有网机器批量拉取并打包导出（{offlineScriptData.target_platform || 'linux/amd64'}）
                </Typography.Text>
                <Button
                  size="small"
                  icon={<CopyOutlined />}
                  onClick={() => copyCmdText(offlineScriptData.offline_export_script, '导出脚本')}
                >
                  复制导出脚本
                </Button>
              </div>
              <Input.TextArea
                readOnly
                autoSize={{ minRows: 4, maxRows: 10 }}
                className="sm-mono"
                value={offlineScriptData.offline_export_script}
              />
            </div>

            <div>
              <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 4 }}>
                <Typography.Text strong style={{ fontSize: 13 }}>
                  步骤 2：拷贝 `sunmao-offline-images.tar` 至目标节点并批量导入
                </Typography.Text>
                <Button
                  size="small"
                  icon={<CopyOutlined />}
                  onClick={() => copyCmdText(offlineScriptData.offline_import_script, '导入脚本')}
                >
                  复制导入脚本
                </Button>
              </div>
              <Input.TextArea
                readOnly
                autoSize={{ minRows: 3, maxRows: 6 }}
                className="sm-mono"
                value={offlineScriptData.offline_import_script}
              />
            </div>
          </Space>
        )}
      </Modal>
    </div>
  );
};

export default Environments;
