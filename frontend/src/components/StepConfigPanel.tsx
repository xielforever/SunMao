import React, { useEffect } from 'react';
import { Drawer, Form, Input, InputNumber, Switch, Select, Button, Space, message, Typography, Collapse } from 'antd';
import { DeleteOutlined, PlusOutlined } from '@ant-design/icons';
import { STEP_TYPE_CONFIG, type FormFieldDef } from '../utils/stepConfig';
import { palette } from '../theme';
import type { StepDef } from '../types';

const { TextArea } = Input;
const { Text } = Typography;

interface StepConfigPanelProps {
  open: boolean;
  step: StepDef | null;
  index: number | null;
  onSave: (index: number, step: StepDef) => void;
  onClose: () => void;
}

/** 单字段控件 */
const FieldControl: React.FC<{
  field: FormFieldDef;
  value?: any;
  onChange?: (value: any) => void;
}> = ({ field, value, onChange }) => {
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
    case 'tags':
      return (
        <Select
          mode="tags"
          style={{ width: '100%' }}
          placeholder={field.placeholder || '输入后回车'}
          value={value || []}
          onChange={onChange}
          tokenSeparators={[',']}
        />
      );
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
                style={{ width: 180 }}
                onChange={(e) => onChange?.({ ...(value || {}), [k]: e.target.value })}
              />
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
      return (
        <Space>
          <InputNumber
            size="small"
            placeholder="CPU"
            min={0.1}
            step={0.5}
            value={res.cpu}
            onChange={(v) => onChange?.({ ...res, cpu: v })}
            addonBefore="CPU"
            style={{ width: 120 }}
          />
          <InputNumber
            size="small"
            placeholder="2Gi"
            min={0}
            value={res.memory}
            onChange={(v) => onChange?.({ ...res, memory: v })}
            addonBefore="内存"
            style={{ width: 140 }}
          />
        </Space>
      );
    }
    default: // 'input'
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
  const config = step ? STEP_TYPE_CONFIG[step.type] : null;
  const substructs = config?.substructs || [];
  const [form] = Form.useForm();

  // Build form values from step data
  useEffect(() => {
    if (!step || !config) return;
    const values: Record<string, any> = {};
    for (const f of config.fields) {
      const val = (step as any)[f.name];
      values[f.name] = val !== undefined ? val : f.defaultValue;
    }
    // Common fields
    values['_when'] = (step as any).when;
    values['_continue_on_error'] = (step as any).continue_on_error ?? false;
    values['_workspace'] = (step as any).workspace ?? false;
    values['_parallel_group'] = (step as any).parallel_group;
    form.setFieldsValue(values);
  }, [step, config, form]);

  if (!step || !config || index === null) return null;

  const handleSave = async () => {
    try {
      const values = await form.validateFields();
      const updated: Record<string, any> = { ...step };

      for (const f of config.fields) {
        if (f.control === 'substruct') {
          // substruct fields are stored as nested objects
          const subConfig = substructs.find(s => s.key === f.substruct);
          if (subConfig) {
            const subVal: Record<string, any> = {};
            for (const sf of subConfig.fields) {
              const v = values[`${f.substruct}_${sf.name}`];
              if (v !== undefined) subVal[sf.name] = v;
            }
            if (Object.keys(subVal).length > 0) {
              updated[f.name] = subVal;
            } else {
              delete updated[f.name];
            }
          }
        } else {
          const v = values[f.name];
          if (v !== undefined && v !== null) {
            updated[f.name] = v;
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
            label: <span style={{ fontSize: 13, color: palette.textSecondary }}>公共字段</span>,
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
                  label: <span style={{ fontSize: 13 }}>{f.label}</span>,
                  children: (
                    <div>
                      {subConfig.fields.map(sf => (
                        <Form.Item key={sf.name} name={`${f.substruct}_${sf.name}`} label={sf.label} required={sf.required}>
                          <FieldControl field={sf} />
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
              <FieldControl field={f} />
            </Form.Item>
          );
        })}
      </Form>
    </Drawer>
  );
};

export default StepConfigPanel;
