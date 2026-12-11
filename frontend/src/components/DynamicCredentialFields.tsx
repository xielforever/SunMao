import React, { useMemo, useState } from 'react';
import {
  AutoComplete,
  Button,
  Form,
  Input,
  Modal,
  Select,
  Space,
  Switch,
  Tag,
  Typography,
  Upload,
  message,
} from 'antd';
import { DeleteOutlined, FileAddOutlined, PlusOutlined, UploadOutlined } from '@ant-design/icons';
import type { CredentialFieldDef } from '../types';

export interface KvRow {
  key: string;
  value: string;
  secret: boolean;
}

/**
 * 解析 `.env` 文本，跳过 `#` 注释与空行，去掉外层成对引号，
 * 并基于常见敏感后缀自动推断默认敏感开关。
 */
export function parseDotEnvText(raw: string): KvRow[] {
  const rows: KvRow[] = [];
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const withoutExport = trimmed.startsWith('export ') ? trimmed.slice(7).trim() : trimmed;
    const eq = withoutExport.indexOf('=');
    if (eq <= 0) continue;
    const key = withoutExport.slice(0, eq).trim();
    let val = withoutExport.slice(eq + 1).trim();
    if (
      (val.startsWith('"') && val.endsWith('"') && val.length >= 2) ||
      (val.startsWith("'") && val.endsWith("'") && val.length >= 2)
    ) {
      val = val.slice(1, -1);
    }
    const lower = key.toLowerCase();
    const looksPlain =
      lower.endsWith('_host') ||
      lower.endsWith('_port') ||
      lower.endsWith('_url') ||
      lower.endsWith('_endpoint') ||
      lower.endsWith('_region') ||
      lower.endsWith('_bucket') ||
      lower === 'env' ||
      lower === 'node_env' ||
      lower === 'tz';
    rows.push({
      key,
      value: val,
      secret: !looksPlain,
    });
  }
  return rows;
}

export function isFieldVisible(
  field: CredentialFieldDef,
  values: Record<string, unknown>
): boolean {
  if (!field.visible_when) return true;
  const cur = values?.[field.visible_when.field];
  const curStr = cur === undefined || cur === null ? '' : String(cur).trim();
  return field.visible_when.values.includes(curStr);
}

interface DynamicCredentialFieldsProps {
  fields: CredentialFieldDef[];
  values: Record<string, unknown>;
  isEdit?: boolean;
  /** `secret_kv` 模式下的动态键值行 */
  kvRows?: KvRow[];
  onKvRowsChange?: (rows: KvRow[]) => void;
  /** 是否以受控回调模式展示（例如模板建造器右侧预览，不绑入 antd Form） */
  previewOnly?: boolean;
  onFieldChange?: (key: string, val: unknown) => void;
}

const DynamicCredentialFields: React.FC<DynamicCredentialFieldsProps> = ({
  fields,
  values,
  isEdit = false,
  kvRows = [],
  onKvRowsChange,
  previewOnly = false,
  onFieldChange,
}) => {
  const [envModalOpen, setEnvModalOpen] = useState(false);
  const [envText, setEnvText] = useState('');
  const formInstance = Form.useFormInstance();

  const isKvMode = useMemo(
    () => fields.length === 1 && fields[0].input_type === 'kv',
    [fields]
  );

  const handleImportEnv = () => {
    const parsed = parseDotEnvText(envText);
    if (parsed.length === 0) {
      message.warning('未识别到有效的 KEY=VALUE 行');
      return;
    }
    const merged = [...kvRows];
    for (const item of parsed) {
      const idx = merged.findIndex((r) => r.key === item.key);
      if (idx >= 0) merged[idx] = item;
      else merged.push(item);
    }
    onKvRowsChange?.(merged);
    setEnvText('');
    setEnvModalOpen(false);
    message.success(`已导入 ${parsed.length} 条键值`);
  };

  if (isKvMode) {
    const help = fields[0]?.help;
    return (
      <div>
        <div
          style={{
            display: 'flex',
            justifyContent: 'space-between',
            alignItems: 'center',
            marginBottom: 8,
            flexWrap: 'wrap',
            gap: 8,
          }}
        >
          <Typography.Text type="secondary" style={{ fontSize: 12 }}>
            {help || '支持任意环境变量名，每行可独立切换是否加密与日志脱敏'}
          </Typography.Text>
          <Button
            size="small"
            icon={<FileAddOutlined />}
            onClick={() => setEnvModalOpen(true)}
            disabled={previewOnly}
          >
            从 .env 粘贴导入
          </Button>
        </div>
        <Space direction="vertical" size={6} style={{ width: '100%' }}>
          {kvRows.map((row, idx) => (
            <div
              key={idx}
              style={{
                display: 'grid',
                gridTemplateColumns: '1fr 1.2fr auto auto',
                gap: 6,
                alignItems: 'center',
              }}
            >
              <Input
                size="small"
                className="sm-mono"
                placeholder="KEY_NAME"
                value={row.key}
                disabled={previewOnly}
                onChange={(e) => {
                  const next = [...kvRows];
                  next[idx] = { ...next[idx], key: e.target.value };
                  onKvRowsChange?.(next);
                }}
              />
              {row.secret ? (
                <Input.Password
                  size="small"
                  className="sm-mono"
                  placeholder={isEdit ? '留空保持原密文' : '敏感值'}
                  value={row.value}
                  disabled={previewOnly}
                  onChange={(e) => {
                    const next = [...kvRows];
                    next[idx] = { ...next[idx], value: e.target.value };
                    onKvRowsChange?.(next);
                  }}
                />
              ) : (
                <Input
                  size="small"
                  className="sm-mono"
                  placeholder="明文值"
                  value={row.value}
                  disabled={previewOnly}
                  onChange={(e) => {
                    const next = [...kvRows];
                    next[idx] = { ...next[idx], value: e.target.value };
                    onKvRowsChange?.(next);
                  }}
                />
              )}
              <Switch
                size="small"
                checked={row.secret}
                checkedChildren="密"
                unCheckedChildren="明"
                disabled={previewOnly}
                onChange={(checked) => {
                  const next = [...kvRows];
                  next[idx] = { ...next[idx], secret: checked };
                  onKvRowsChange?.(next);
                }}
              />
              <Button
                size="small"
                danger
                icon={<DeleteOutlined />}
                disabled={previewOnly || kvRows.length <= 1}
                onClick={() => onKvRowsChange?.(kvRows.filter((_, j) => j !== idx))}
              />
            </div>
          ))}
        </Space>
        <Button
          type="dashed"
          size="small"
          icon={<PlusOutlined />}
          style={{ marginTop: 8 }}
          disabled={previewOnly}
          onClick={() => onKvRowsChange?.([...kvRows, { key: '', value: '', secret: true }])}
        >
          添加键值对
        </Button>

        <Modal
          title="从 .env 粘贴批量导入"
          open={envModalOpen}
          onCancel={() => setEnvModalOpen(false)}
          onOk={handleImportEnv}
          okText="解析并合并"
        >
          <Typography.Paragraph type="secondary" style={{ fontSize: 12, marginBottom: 8 }}>
            支持标准 <code className="sm-mono">KEY=VALUE</code>、注释行与引号包裹；带{' '}
            <code className="sm-mono">_HOST/_URL/_ENDPOINT/_REGION</code> 后缀自动识别为明文，其余默认加密。
          </Typography.Paragraph>
          <Input.TextArea
            rows={8}
            className="sm-mono"
            placeholder={'OSS_ENDPOINT=https://oss-cn-hangzhou.aliyuncs.com\nOSS_ACCESS_KEY_SECRET="your-secret"'}
            value={envText}
            onChange={(e) => setEnvText(e.target.value)}
          />
        </Modal>
      </div>
    );
  }

  return (
    <>
      {fields.map((field) => {
        if (!isFieldVisible(field, values)) return null;
        const fieldName = ['data', field.key];
        const secretEditHint =
          isEdit && field.secret ? '留空则保留原加密密钥不变' : field.placeholder;

        // 针对 registry.auth_mode === 'basic' 的动态必填提示
        const required = Boolean(field.required) && !(isEdit && field.secret);
        const rules = required
          ? [{ required: true, message: `请输入${field.label}` }]
          : undefined;

        const labelNode = (
          <Space size={6}>
            <span>{field.label}</span>
            <code className="sm-mono" style={{ fontSize: 11, opacity: 0.65 }}>
              {field.key}
            </code>
            {field.secret && (
              <Tag bordered={false} color="orange" style={{ fontSize: 10, lineHeight: '16px', margin: 0 }}>
                加密
              </Tag>
            )}
          </Space>
        );

        const renderControl = () => {
          switch (field.input_type) {
            case 'password':
              return (
                <Input.Password
                  placeholder={secretEditHint}
                  disabled={previewOnly}
                  onChange={
                    previewOnly
                      ? (e) => onFieldChange?.(field.key, e.target.value)
                      : undefined
                  }
                />
              );
            case 'textarea':
              return (
                <Input.TextArea
                  rows={4}
                  className="sm-mono"
                  placeholder={secretEditHint}
                  disabled={previewOnly}
                  onChange={
                    previewOnly
                      ? (e) => onFieldChange?.(field.key, e.target.value)
                      : undefined
                  }
                />
              );
            case 'file':
              return (
                <div>
                  {!previewOnly && (
                    <Upload
                      accept=".pem,.crt,.key,.yaml,.yml,.json,.txt,.pub"
                      showUploadList={false}
                      beforeUpload={(file) => {
                        const reader = new FileReader();
                        reader.onload = () => {
                          const text = typeof reader.result === 'string' ? reader.result : '';
                          formInstance?.setFieldValue(fieldName, text);
                          if (field.filename_field) {
                            const curFn = formInstance?.getFieldValue(['data', field.filename_field]);
                            if (!curFn || curFn === 'secret.txt') {
                              formInstance?.setFieldValue(['data', field.filename_field], file.name);
                            }
                          }
                          message.success(`已读取文件 ${file.name}`);
                        };
                        reader.readAsText(file);
                        return false;
                      }}
                    >
                      <Button size="small" icon={<UploadOutlined />} style={{ marginBottom: 6 }}>
                        选择本地文件读取内容
                      </Button>
                    </Upload>
                  )}
                  <Input.TextArea
                    rows={5}
                    className="sm-mono"
                    placeholder={secretEditHint}
                    disabled={previewOnly}
                  />
                </div>
              );
            case 'select':
              return (
                <Select
                  placeholder={field.placeholder}
                  disabled={previewOnly}
                  options={(field.options ?? []).map((o) => ({
                    value: o.value,
                    label: o.label,
                  }))}
                  onChange={
                    previewOnly ? (v) => onFieldChange?.(field.key, v) : undefined
                  }
                />
              );
            case 'boolean':
              return <Switch checkedChildren="是" unCheckedChildren="否" disabled={previewOnly} />;
            default:
              return field.options && field.options.length > 0 ? (
                <AutoComplete
                  options={field.options.map((o) => ({ value: o.value, label: o.label }))}
                  placeholder={field.placeholder}
                  disabled={previewOnly}
                />
              ) : (
                <Input
                  placeholder={field.placeholder}
                  disabled={previewOnly}
                  onChange={
                    previewOnly
                      ? (e) => onFieldChange?.(field.key, e.target.value)
                      : undefined
                  }
                />
              );
          }
        };

        if (previewOnly) {
          return (
            <div key={field.key} style={{ marginBottom: 12 }}>
              <div style={{ marginBottom: 4, fontSize: 13 }}>{labelNode}</div>
              {renderControl()}
              {field.help && (
                <div style={{ fontSize: 12, opacity: 0.65, marginTop: 2 }}>{field.help}</div>
              )}
            </div>
          );
        }

        return (
          <Form.Item
            key={field.key}
            name={fieldName}
            label={labelNode}
            rules={rules}
            extra={field.help}
            valuePropName={field.input_type === 'boolean' ? 'checked' : 'value'}
            initialValue={
              isEdit
                ? undefined
                : field.default !== undefined
                  ? field.default
                  : field.input_type === 'boolean'
                    ? false
                    : undefined
            }
          >
            {renderControl()}
          </Form.Item>
        );
      })}
    </>
  );
};

export default DynamicCredentialFields;
