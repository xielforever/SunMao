import React, { useEffect, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  AutoComplete,
  Button,
  Collapse,
  Drawer,
  Form,
  Input,
  InputNumber,
  Popover,
  Radio,
  Select,
  Space,
  Switch,
  Tag,
  Typography,
  message,
} from 'antd';
import { DeleteOutlined, KeyOutlined, PlusOutlined } from '@ant-design/icons';
import { getUserOptions } from '../api/users';
import { getCredentials } from '../api/credentials';
import { getClusters } from '../api/clusters';
import { getRegistries } from '../api/registries';
import { getToolchainHelmVersions } from '../api/toolchain';
import { getHostGroups, getHosts } from '../api/hosts';
import { getStepTypeMeta, type FormFieldDef } from '../utils/stepConfig';
import { palette } from '../theme';
import type {
  ArtifactRegistry,
  ContainerCluster,
  Credential,
  ShellCredentialBinding,
  SshHost,
  SshHostGroup,
  StepDef,
  ToolchainHelmVersionOption,
  UserOption,
} from '../types';

const { TextArea } = Input;
const { Text } = Typography;

interface StepConfigPanelProps {
  open: boolean;
  step: StepDef | null;
  index: number | null;
  onSave: (index: number, step: StepDef) => void;
  onClose: () => void;
}

/** 快捷选取 `cred:<name>.<field>` 弹窗选择器 */
const CredRefPicker: React.FC<{
  credentials: Credential[];
  onPick: (expr: string) => void;
  buttonText?: string;
}> = ({ credentials, onPick, buttonText = '插入凭证' }) => {
  const [open, setOpen] = useState(false);
  const [selectedCred, setSelectedCred] = useState<string | undefined>();

  const credObj = credentials.find((c) => c.name === selectedCred);
  const fieldOptions = (credObj?.field_keys && credObj.field_keys.length > 0)
    ? credObj.field_keys
    : ['value', 'token', 'password', 'content'];

  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      trigger="click"
      title="选择引用凭证与字段"
      content={
        <Space direction="vertical" size={8} style={{ width: 250 }}>
          <Select
            size="small"
            showSearch
            optionFilterProp="label"
            placeholder="选择凭证"
            value={selectedCred}
            onChange={(v) => setSelectedCred(v)}
            options={credentials.map((c) => ({
              value: c.name,
              label: `${c.name} (${c.type_label || c.cred_type})`,
            }))}
          />
          {selectedCred && (
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }}>
              {fieldOptions.map((fk) => (
                <Tag
                  key={fk}
                  color="blue"
                  style={{ cursor: 'pointer', margin: 0 }}
                  onClick={() => {
                    onPick(`cred:${selectedCred}.${fk}`);
                    setOpen(false);
                  }}
                >
                  {fk}
                </Tag>
              ))}
            </div>
          )}
        </Space>
      }
    >
      <Button size="small" icon={<KeyOutlined />} title="插入 cred:<凭证名>.<字段>">
        {buttonText}
      </Button>
    </Popover>
  );
};

/** Shell 步骤声明式凭证绑定编辑器 */
const ShellCredentialsControl: React.FC<{
  value?: ShellCredentialBinding[];
  onChange?: (val: ShellCredentialBinding[]) => void;
  credentials: Credential[];
}> = ({ value = [], onChange, credentials }) => {
  const items = Array.isArray(value) ? value : [];

  const updateItem = (idx: number, patch: Partial<ShellCredentialBinding>) => {
    const next = [...items];
    next[idx] = { ...next[idx], ...patch };
    onChange?.(next);
  };

  const modeOf = (b: ShellCredentialBinding): 'prefix' | 'map' | 'file' => {
    if (b.file_env || b.mount_path || b.field) return 'file';
    if (b.env && Object.keys(b.env).length > 0) return 'map';
    return 'prefix';
  };

  return (
    <Space direction="vertical" size={8} style={{ width: '100%' }}>
      {items.map((item, idx) => {
        const matchedCred = credentials.find((c) => c.name === item.credential);
        const fieldKeys = matchedCred?.field_keys ?? [];
        const mode = modeOf(item);
        return (
          <div
            key={idx}
            style={{
              border: `1px solid ${palette.border}`,
              borderRadius: 8,
              padding: 8,
              background: 'rgba(255,255,255,0.45)',
            }}
          >
            <Space style={{ width: '100%', justifyContent: 'space-between', marginBottom: 6 }}>
              <Select
                size="small"
                showSearch
                optionFilterProp="label"
                style={{ width: 250 }}
                placeholder="选择凭证"
                value={item.credential || undefined}
                onChange={(v) => updateItem(idx, { credential: v })}
                options={credentials.map((c) => ({
                  value: c.name,
                  label: `${c.name} (${c.type_label || c.cred_type})`,
                }))}
              />
              <Button
                size="small"
                danger
                icon={<DeleteOutlined />}
                onClick={() => onChange?.(items.filter((_, j) => j !== idx))}
              />
            </Space>

            <Radio.Group
              size="small"
              value={mode}
              style={{ marginBottom: 8, display: 'block' }}
              onChange={(e) => {
                const m = e.target.value as 'prefix' | 'map' | 'file';
                if (m === 'prefix') {
                  updateItem(idx, {
                    env_prefix: item.env_prefix ?? '',
                    env: undefined,
                    field: undefined,
                    file_env: undefined,
                    mount_path: undefined,
                  });
                } else if (m === 'map') {
                  updateItem(idx, {
                    env_prefix: undefined,
                    env: item.env && Object.keys(item.env).length > 0 ? item.env : { '': fieldKeys[0] || '' },
                    field: undefined,
                    file_env: undefined,
                    mount_path: undefined,
                  });
                } else {
                  updateItem(idx, {
                    env_prefix: undefined,
                    env: undefined,
                    field: fieldKeys.includes('content') ? 'content' : fieldKeys[0] || 'content',
                    file_env: 'CRED_FILE_PATH',
                  });
                }
              }}
            >
              <Radio.Button value="prefix">整组环境变量前缀</Radio.Button>
              <Radio.Button value="map">指定字段映射</Radio.Button>
              <Radio.Button value="file">只读文件挂载 (0400)</Radio.Button>
            </Radio.Group>

            {mode === 'prefix' && (
              <Input
                size="small"
                addonBefore="env_prefix"
                placeholder="如 OSS_（留空直接用字段大写名）"
                value={item.env_prefix ?? ''}
                onChange={(e) => updateItem(idx, { env_prefix: e.target.value })}
              />
            )}

            {mode === 'map' && (
              <Space direction="vertical" size={4} style={{ width: '100%' }}>
                {Object.entries(item.env || {}).map(([envName, fieldName], mIdx) => (
                  <Space key={mIdx} style={{ width: '100%' }}>
                    <Input
                      size="small"
                      style={{ width: 150 }}
                      placeholder="ENV_VAR"
                      value={envName}
                      onChange={(e) => {
                        const nextEnv = { ...(item.env || {}) };
                        delete nextEnv[envName];
                        nextEnv[e.target.value] = fieldName;
                        updateItem(idx, { env: nextEnv });
                      }}
                    />
                    <AutoComplete
                      size="small"
                      style={{ width: 140 }}
                      placeholder="凭证字段名"
                      value={fieldName}
                      options={fieldKeys.map((fk) => ({ value: fk, label: fk }))}
                      onChange={(v) => updateItem(idx, { env: { ...(item.env || {}), [envName]: v } })}
                    />
                    <Button
                      size="small"
                      danger
                      icon={<DeleteOutlined />}
                      onClick={() => {
                        const nextEnv = { ...(item.env || {}) };
                        delete nextEnv[envName];
                        updateItem(idx, { env: nextEnv });
                      }}
                    />
                  </Space>
                ))}
                <Button
                  size="small"
                  type="dashed"
                  icon={<PlusOutlined />}
                  onClick={() =>
                    updateItem(idx, { env: { ...(item.env || {}), '': fieldKeys[0] || '' } })
                  }
                >
                  添加映射
                </Button>
              </Space>
            )}

            {mode === 'file' && (
              <Space direction="vertical" size={4} style={{ width: '100%' }}>
                <AutoComplete
                  size="small"
                  style={{ width: '100%' }}
                  placeholder="字段名 (如 content / private_key)"
                  value={item.field ?? ''}
                  options={fieldKeys.map((fk) => ({ value: fk, label: fk }))}
                  onChange={(v) => updateItem(idx, { field: v })}
                />
                <Input
                  size="small"
                  addonBefore="file_env"
                  placeholder="路径写入该环境变量，如 CERT_PATH"
                  value={item.file_env ?? ''}
                  onChange={(e) => updateItem(idx, { file_env: e.target.value })}
                />
                <Input
                  size="small"
                  addonBefore="mount_path"
                  placeholder="可选容器内绝对路径，如 /var/run/secrets/cert.pem"
                  value={item.mount_path ?? ''}
                  onChange={(e) => updateItem(idx, { mount_path: e.target.value })}
                />
              </Space>
            )}
          </div>
        );
      })}
      <Button
        size="small"
        type="dashed"
        icon={<PlusOutlined />}
        onClick={() => onChange?.([...items, { credential: '', env_prefix: '' }])}
      >
        添加挂载凭证
      </Button>
    </Space>
  );
};

/** 单字段控件 */
const FieldControl: React.FC<{
  field: FormFieldDef;
  value?: any;
  onChange?: (value: any) => void;
  userOptions?: UserOption[];
  credentials?: Credential[];
  deployClusters?: ContainerCluster[];
  registries?: ArtifactRegistry[];
  helmVersions?: ToolchainHelmVersionOption[];
  hostGroups?: SshHostGroup[];
  sshHosts?: SshHost[];
}> = ({
  field,
  value,
  onChange,
  userOptions,
  credentials = [],
  deployClusters = [],
  registries = [],
  helmVersions = [],
  hostGroups = [],
  sshHosts = [],
}) => {
  switch (field.control) {
    case 'number':
      return (
        <InputNumber
          style={{ width: '100%' }}
          min={0}
          placeholder={field.placeholder}
          value={value ?? field.defaultValue}
          onChange={onChange}
        />
      );
    case 'switch':
      return <Switch checked={!!value} onChange={onChange} />;
    case 'select':
      return (
        <Select
          style={{ width: '100%' }}
          placeholder={field.placeholder}
          value={value ?? field.defaultValue}
          onChange={onChange}
          options={field.options?.map(o => ({ value: o, label: o }))}
        />
      );
    case 'tags': {
      const tagOptions =
        field.name === 'approvers' && userOptions
          ? userOptions.map((u) => ({
              value: u.username,
              label: u.display_name ? `${u.username} (${u.display_name})` : u.username,
            }))
          : field.assetKind === 'ssh_hosts'
            ? sshHosts.map((h) => ({
                value: h.name,
                label: `${h.name} (${h.username}@${h.address})`,
              }))
            : undefined;
      return (
        <Select
          mode="tags"
          style={{ width: '100%' }}
          placeholder={field.placeholder || '输入后回车'}
          value={value || []}
          onChange={onChange}
          tokenSeparators={[',']}
          options={tagOptions}
        />
      );
    }
    case 'textarea':
      return (
        <TextArea
          rows={3}
          placeholder={field.placeholder}
          value={value}
          onChange={(e) => onChange?.(e.target.value)}
        />
      );
    case 'keyvalue': {
      const entries: [string, string][] = value ? Object.entries(value) : [];
      return (
        <div>
          {entries.map(([k, v], i) => (
            <Space key={i} style={{ marginBottom: 4, width: '100%' }}>
              <Input
                size="small"
                placeholder="Key"
                value={k}
                style={{ width: 120 }}
                onChange={(e) => {
                  const newVal = { ...(value || {}) };
                  delete newVal[k];
                  newVal[e.target.value] = v;
                  onChange?.(newVal);
                }}
              />
              <Input
                size="small"
                placeholder="Value"
                value={v}
                style={{ width: field.allowCredRef ? 150 : 180 }}
                onChange={(e) => onChange?.({ ...(value || {}), [k]: e.target.value })}
              />
              {field.allowCredRef && credentials.length > 0 && (
                <CredRefPicker
                  credentials={credentials}
                  buttonText="凭证"
                  onPick={(expr) => onChange?.({ ...(value || {}), [k]: expr })}
                />
              )}
              <Button
                size="small"
                icon={<DeleteOutlined />}
                danger
                onClick={() => {
                  const newVal = { ...(value || {}) };
                  delete newVal[k];
                  onChange?.(newVal);
                }}
              />
            </Space>
          ))}
          <Button size="small" type="dashed" icon={<PlusOutlined />} onClick={() => {
            onChange?.({ ...(value || {}), '': '' });
          }}>
            添加
          </Button>
        </div>
      );
    }
    case 'imageOverrides': {
      const items: { container: string; image: string }[] = value || [];
      return (
        <div>
          {items.map((item, i) => (
            <Space key={i} style={{ marginBottom: 4, width: '100%' }}>
              <Input
                size="small"
                placeholder="容器名"
                value={item.container}
                style={{ width: 140 }}
                onChange={(e) => {
                  const newVal = [...items];
                  newVal[i] = { ...newVal[i], container: e.target.value };
                  onChange?.(newVal);
                }}
              />
              <Input
                size="small"
                placeholder="镜像地址"
                value={item.image}
                style={{ width: 240 }}
                onChange={(e) => {
                  const newVal = [...items];
                  newVal[i] = { ...newVal[i], image: e.target.value };
                  onChange?.(newVal);
                }}
              />
              <Button size="small" icon={<DeleteOutlined />} danger onClick={() => {
                onChange?.(items.filter((_, j) => j !== i));
              }} />
            </Space>
          ))}
          <Button size="small" type="dashed" icon={<PlusOutlined />} onClick={() => {
            onChange?.([...items, { container: '', image: '' }]);
          }}>
            添加镜像覆盖
          </Button>
        </div>
      );
    }
    case 'resourceDef': {
      const res = value || {};
      const patch = (key: string, raw: string) => {
        const next = { ...res };
        const trimmed = raw.trim();
        if (trimmed) next[key] = trimmed;
        else delete next[key];
        onChange?.(Object.keys(next).length > 0 ? next : undefined);
      };
      return (
        <Space direction="vertical" size={6} style={{ width: '100%' }}>
          <Space wrap>
            <Input
              size="small"
              placeholder="如 2 / 1500m"
              value={res.cpu ?? ''}
              onChange={(e) => patch('cpu', e.target.value)}
              addonBefore="CPU Limit"
              style={{ width: 175 }}
            />
            <Input
              size="small"
              placeholder="如 4Gi / 512Mi"
              value={res.memory ?? ''}
              onChange={(e) => patch('memory', e.target.value)}
              addonBefore="内存 Limit"
              style={{ width: 185 }}
            />
          </Space>
          <Space wrap>
            <Input
              size="small"
              placeholder="可选，如 500m"
              value={res.requests_cpu ?? ''}
              onChange={(e) => patch('requests_cpu', e.target.value)}
              addonBefore="CPU Req"
              style={{ width: 175 }}
            />
            <Input
              size="small"
              placeholder="可选，如 1Gi"
              value={res.requests_memory ?? ''}
              onChange={(e) => patch('requests_memory', e.target.value)}
              addonBefore="内存 Req"
              style={{ width: 185 }}
            />
          </Space>
        </Space>
      );
    }
    case 'shellCredentials':
      return (
        <ShellCredentialsControl
          value={value}
          onChange={onChange}
          credentials={credentials}
        />
      );
    default: // 'input'
      if (field.assetKind) {
        let assetOpts: { value: string; label: string }[] = [];
        if (field.assetKind === 'deploy_cluster') {
          assetOpts = deployClusters.map((c) => ({
            value: c.name,
            label: `${c.name} (${c.kind} · ${c.env_tag})`,
          }));
        } else if (field.assetKind === 'oci_registry') {
          assetOpts = registries
            .filter((r) => r.kind === 'oci')
            .map((r) => ({ value: r.name, label: `${r.name} (${r.endpoint})` }));
        } else if (field.assetKind === 'helm_repo') {
          assetOpts = registries.map((r) => ({
            value: r.name,
            label: `${r.name} [${r.kind}] (${r.endpoint})`,
          }));
        } else if (field.assetKind === 'helm_version') {
          assetOpts = helmVersions.map((hv) => ({
            value: hv.version,
            label: `${hv.version} (${hv.image})`,
          }));
        } else if (field.assetKind === 'host_group') {
          assetOpts = hostGroups.map((g) => ({
            value: g.name,
            label: `${g.name} (${g.members.length} 台 · ${g.env_tag})`,
          }));
        }
        return (
          <AutoComplete
            allowClear
            placeholder={field.placeholder}
            value={value}
            onChange={(v) => onChange?.(v)}
            options={assetOpts}
          />
        );
      }
      if (field.credCapability) {
        const capCreds = credentials.filter(
          (c) => (c.capabilities?.includes(field.credCapability!) ?? false) || c.cred_type === field.credCapability
        );
        return (
          <AutoComplete
            allowClear
            placeholder={field.placeholder}
            value={value}
            onChange={(v) => onChange?.(v)}
            options={capCreds.map((c) => ({
              value: c.name,
              label: `${c.name} (${c.type_label || c.cred_type})${c.scope === 'project' ? ` · ${c.project_name || '项目'}` : ''}`,
            }))}
          />
        );
      }
      if (field.allowCredRef && credentials.length > 0) {
        return (
          <Space.Compact style={{ width: '100%' }}>
            <Input
              placeholder={field.placeholder}
              value={value}
              onChange={(e) => onChange?.(e.target.value)}
            />
            <CredRefPicker credentials={credentials} onPick={(expr) => onChange?.(expr)} />
          </Space.Compact>
        );
      }
      return (
        <Input
          placeholder={field.placeholder}
          value={value}
          onChange={(e) => onChange?.(e.target.value)}
        />
      );
  }
};

/** Step 配置 Drawer */
const StepConfigPanel: React.FC<StepConfigPanelProps> = ({ open, step, index, onSave, onClose }) => {
  const config = step ? getStepTypeMeta(step.type) : null;
  const substructs = config?.substructs || [];
  const [form] = Form.useForm();
  const { data: userOptions } = useQuery({
    queryKey: ['user-options'],
    queryFn: getUserOptions,
    enabled: open && step?.type === 'manual_approval',
    retry: false,
  });
  const { data: credsData } = useQuery({
    queryKey: ['credentials-all'],
    queryFn: () => getCredentials(1, 100),
    enabled: open,
    retry: false,
  });
  const credentials = credsData?.items ?? [];

  const { data: deployClusters = [] } = useQuery({
    queryKey: ['clusters-deploy-target'],
    queryFn: () => getClusters({ role: 'deploy_target' }),
    enabled: open,
    retry: false,
  });
  const { data: registries = [] } = useQuery({
    queryKey: ['registries-all'],
    queryFn: () => getRegistries(),
    enabled: open,
    retry: false,
  });
  const { data: helmVersions = [] } = useQuery({
    queryKey: ['toolchain-helm-versions'],
    queryFn: getToolchainHelmVersions,
    enabled: open,
    retry: false,
  });
  const { data: hostGroups = [] } = useQuery({
    queryKey: ['host-groups-all'],
    queryFn: () => getHostGroups(),
    enabled: open && step?.type === 'ssh_deploy',
    retry: false,
  });
  const { data: sshHosts = [] } = useQuery({
    queryKey: ['hosts-all'],
    queryFn: () => getHosts(),
    enabled: open && step?.type === 'ssh_deploy',
    retry: false,
  });

  // Build form values from step data
  useEffect(() => {
    if (!step || !config) return;
    form.resetFields();
    const values: Record<string, any> = {};
    for (const f of config.fields) {
      if (f.control === 'substruct') {
        const subConfig = substructs.find(s => s.key === f.substruct);
        const subObj = (step as any)[f.name];
        if (subConfig && subObj && typeof subObj === 'object' && !Array.isArray(subObj)) {
          for (const sf of subConfig.fields) {
            const sv = subObj[sf.name];
            values[`${f.substruct}_${sf.name}`] = sv !== undefined ? sv : sf.defaultValue;
          }
        }
      } else {
        const val = (step as any)[f.name];
        values[f.name] = val !== undefined ? val : f.defaultValue;
      }
    }
    // Common fields
    values['_when'] = (step as any).when;
    values['_continue_on_error'] = (step as any).continue_on_error ?? false;
    values['_workspace'] = (step as any).workspace ?? false;
    values['_parallel_group'] = (step as any).parallel_group;
    values['_retries'] = (step as any).retries ?? 0;
    values['_retry_delay_secs'] = (step as any).retry_delay_secs;
    form.setFieldsValue(values);
  }, [step, config, substructs, form]);

  if (!step || !config || index === null) return null;

  const handleSave = async () => {
    try {
      await form.validateFields();
      // 必须使用 getFieldsValue(true) 读取含未展开 Collapse 面板在内的全量表单字段，
      // 避免 validateFields() 仅返回已挂载字段而静默清空 workspace/when/substruct。
      const values = form.getFieldsValue(true);
      const updated: Record<string, any> = { ...step };

      for (const f of config.fields) {
        if (f.control === 'substruct') {
          // 保留数组型子步骤（如 for_each.steps），避免被占位字段覆盖
          if (Array.isArray((step as any)[f.name])) {
            continue;
          }
          // substruct fields are stored as nested objects
          const subConfig = substructs.find(s => s.key === f.substruct);
          if (subConfig) {
            const subVal: Record<string, any> = {};
            for (const sf of subConfig.fields) {
              const v = values[`${f.substruct}_${sf.name}`];
              if (v !== undefined && v !== null && v !== '') subVal[sf.name] = v;
            }
            if (Object.keys(subVal).length > 0) {
              updated[f.name] = subVal;
            } else {
              delete updated[f.name];
            }
          }
        } else if (f.control === 'resourceDef') {
          const v = values[f.name];
          if (v && typeof v === 'object') {
            const cleaned: Record<string, string> = {};
            for (const k of ['cpu', 'memory', 'requests_cpu', 'requests_memory']) {
              const raw = v[k];
              if (raw !== undefined && raw !== null && String(raw).trim() !== '') {
                cleaned[k] = String(raw).trim();
              }
            }
            if (Object.keys(cleaned).length > 0) updated[f.name] = cleaned;
            else delete updated[f.name];
          } else {
            delete updated[f.name];
          }
        } else {
          const v = values[f.name];
          const isBlankOptionalInput =
            !f.required &&
            f.control === 'input' &&
            f.defaultValue === undefined &&
            typeof v === 'string' &&
            v.trim() === '';
          if (v !== undefined && v !== null && !isBlankOptionalInput) {
            if (f.control === 'shellCredentials' && Array.isArray(v)) {
              const cleaned = v
                .filter((item: ShellCredentialBinding) => item?.credential?.trim())
                .map((item: ShellCredentialBinding) => ({
                  ...item,
                  credential: item.credential.trim(),
                }));
              if (cleaned.length > 0) updated[f.name] = cleaned;
              else delete updated[f.name];
            } else {
              updated[f.name] = v;
            }
          } else if (f.defaultValue !== undefined) {
            updated[f.name] = f.defaultValue;
          } else {
            delete updated[f.name];
          }
        }
      }

      // Common fields
      if (values['_when']) updated['when'] = values['_when'];
      else delete updated['when'];
      if (values['_continue_on_error']) updated['continue_on_error'] = true;
      else delete updated['continue_on_error'];
      if (values['_workspace']) updated['workspace'] = true;
      else delete updated['workspace'];
      if (values['_parallel_group']) updated['parallel_group'] = values['_parallel_group'];
      else delete updated['parallel_group'];
      if (typeof values['_retries'] === 'number' && values['_retries'] > 0) {
        updated['retries'] = Math.min(5, Math.floor(values['_retries']));
      } else {
        delete updated['retries'];
      }
      if (typeof values['_retry_delay_secs'] === 'number' && values['_retry_delay_secs'] > 0) {
        updated['retry_delay_secs'] = Math.min(300, Math.floor(values['_retry_delay_secs']));
      } else {
        delete updated['retry_delay_secs'];
      }

      // Clean image_overrides empty entries
      if (updated.image_overrides) {
        updated.image_overrides = updated.image_overrides.filter(
          (o: any) => o.container || o.image
        );
        if (updated.image_overrides.length === 0) delete updated.image_overrides;
      }

      onSave(index, updated as StepDef);
      message.success('步骤已更新');
      onClose();
    } catch {
      // validation failed - antd shows inline messages
    }
  };

  const canParallel = step.type !== 'manual_approval';

  return (
    <Drawer
      title={
        <Space>
          <span style={{ color: config.color }}>{config.icon}</span>
          <span>{config.title}</span>
          <Text code style={{ fontSize: 12 }}>{config.type}</Text>
        </Space>
      }
      open={open}
      onClose={onClose}
      width={500}
      extra={
        <Space>
          <Button onClick={onClose}>取消</Button>
          <Button type="primary" onClick={handleSave}>保存</Button>
        </Space>
      }
    >
      <Form form={form} layout="vertical" size="small">
        {/* 步骤名称 */}
        {config.fields.find(f => f.name === 'name') && (
          <Form.Item
            name="name"
            label="步骤名称"
            rules={[{ required: true, message: '请输入步骤名称' }]}
          >
            <Input placeholder={config.fields.find(f => f.name === 'name')?.placeholder} />
          </Form.Item>
        )}

        <Collapse
          size="small"
          items={[{
            key: 'common',
            forceRender: true,
            label: (
              <span style={{ fontSize: 13, color: palette.textSecondary }}>
                公共字段
                {((step as any).workspace || (step as any).when || (step as any).continue_on_error || (step as any).parallel_group || (step as any).retries > 0) && (
                  <span style={{ marginLeft: 8, fontSize: 11, color: palette.primary }}>
                    {[
                      (step as any).workspace ? 'workspace' : null,
                      (step as any).when ? 'when' : null,
                      (step as any).continue_on_error ? 'continue_on_error' : null,
                      (step as any).parallel_group ? `parallel:${(step as any).parallel_group}` : null,
                      (step as any).retries > 0 ? `retries:${(step as any).retries}` : null,
                    ].filter(Boolean).join(' · ')}
                  </span>
                )}
              </span>
            ),
            children: (
              <div>
                <Form.Item name="_when" label="when (条件执行)">
                  <Input placeholder='${VAR} == "value"' />
                </Form.Item>
                <Form.Item name="_continue_on_error" label="continue_on_error" valuePropName="checked">
                  <Switch />
                </Form.Item>
                <Form.Item name="_workspace" label="workspace (共享工作目录)" valuePropName="checked">
                  <Switch />
                </Form.Item>
                {canParallel && (
                  <Form.Item name="_parallel_group" label="parallel_group (并行组)">
                    <Input placeholder="相同分组名的相邻步骤并行执行" />
                  </Form.Item>
                )}
                <Form.Item name="_retries" label="retries (失败重试次数, 0-5)">
                  <InputNumber style={{ width: '100%' }} min={0} max={5} placeholder="0（不重试）" />
                </Form.Item>
                <Form.Item name="_retry_delay_secs" label="retry_delay_secs (重试间隔秒, 1-300)">
                  <InputNumber style={{ width: '100%' }} min={1} max={300} placeholder="默认 5 秒" />
                </Form.Item>
              </div>
            ),
          }]}
          style={{ marginBottom: 16 }}
        />

        {/* 专有字段 */}
        {config.fields.filter(f => f.name !== 'name').map(f => {
          if (f.control === 'substruct') {
            const subConfig = substructs.find(s => s.key === f.substruct);
            if (!subConfig) return null;
            return (
              <Collapse
                key={f.name}
                size="small"
                style={{ marginBottom: 8 }}
                items={[{
                  key: f.name,
                  forceRender: true,
                  label: <span style={{ fontSize: 13 }}>{f.label}</span>,
                  children: (
                    <div>
                      {subConfig.fields.map(sf => (
                        <Form.Item key={sf.name} name={`${f.substruct}_${sf.name}`} label={sf.label} required={sf.required}>
                          <FieldControl
                            field={sf}
                            userOptions={userOptions}
                            credentials={credentials}
                            deployClusters={deployClusters}
                            registries={registries}
                            helmVersions={helmVersions}
                            hostGroups={hostGroups}
                            sshHosts={sshHosts}
                          />
                        </Form.Item>
                      ))}
                    </div>
                  ),
                }]}
              />
            );
          }

          return (
            <Form.Item key={f.name} name={f.name} label={f.label} required={f.required} tooltip={f.tooltip}>
              <FieldControl
                field={f}
                userOptions={userOptions}
                credentials={credentials}
                deployClusters={deployClusters}
                registries={registries}
                helmVersions={helmVersions}
                hostGroups={hostGroups}
                sshHosts={sshHosts}
              />
            </Form.Item>
          );
        })}
      </Form>
    </Drawer>
  );
};

export default StepConfigPanel;
