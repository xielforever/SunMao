import React, { useState, useEffect, useCallback } from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Button, Input, Space, message, Card, Drawer, Tabs, Alert, Form, Select, Modal, Typography, Switch, AutoComplete, Tag, Table } from 'antd';
import {
  SaveOutlined, ArrowLeftOutlined, BookOutlined, FileTextOutlined,
  CloudUploadOutlined, EyeOutlined, CodeOutlined, PlusOutlined, DeleteOutlined,
  SafetyCertificateOutlined,
} from '@ant-design/icons';
import * as yaml from 'js-yaml';
import { getPipeline, createPipeline, updatePipeline, validatePipelineYaml } from '../api/pipelines';
import { getTemplates, createTemplate } from '../api/templates';
import { getExecutionEnvironments } from '../api/environments';
import { usePipelineEditor } from '../hooks/usePipelineEditor';
import YamlEditor from '../components/YamlEditor';
import PipelineCanvas from '../components/PipelineCanvas';
import StepPalette from '../components/StepPalette';
import StepConfigPanel from '../components/StepConfigPanel';
import AddStepModal from '../components/AddStepModal';
import PipelineHelpContent from '../components/PipelineHelpContent';
import { getStepTypeMeta, createDefaultStep } from '../utils/stepConfig';
import type { PipelineImageAnalysisItem, PipelineValidateResult, StepDef } from '../types';
import { palette, tintStyle, tokens, type ToneName } from '../theme';

const { Text } = Typography;

const DEFAULT_YAML = `name: my-pipeline
description: ""

env:
  SWR_REGISTRY: swr.cn-east-2.myhuaweicloud.com
  SWR_ORG: dx_x2era

steps:
  - type: kaniko_build
    name: build
    dockerfile: Dockerfile
    context: .
    destination: \${SWR_REGISTRY}/\${SWR_ORG}/my-app:latest
    credential: swr-auth
    timeout_secs: 600
`;

const PipelineEditor: React.FC = () => {
  const { pipelineId, projectId } = useParams<{ pipelineId: string; projectId: string }>();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const isNew = !pipelineId || pipelineId === 'new';

  // Tab: 'builder' | 'yaml'
  const [tab, setTab] = useState<string>('builder');
  const [helpOpen, setHelpOpen] = useState(false);
  const [preflightOpen, setPreflightOpen] = useState(false);
  const [preflightLoading, setPreflightLoading] = useState(false);
  const [preflightResult, setPreflightResult] = useState<PipelineValidateResult | null>(null);
  const [preflightError, setPreflightError] = useState<string | null>(null);
  const [templateModalOpen, setTemplateModalOpen] = useState(false);
  const [saveTemplateModalOpen, setSaveTemplateModalOpen] = useState(false);
  const [templateForm] = Form.useForm();

  // Step outline state
  const [selectedStepIdx, setSelectedStepIdx] = useState<number | null>(null);
  const [configPanelOpen, setConfigPanelOpen] = useState(false);
  const [addStepModalOpen, setAddStepModalOpen] = useState(false);
  const [addStepPosition, setAddStepPosition] = useState<number | null>(null);
  const [pendingAddType, setPendingAddType] = useState<string | null>(null);
  const [paletteCollapsed, setPaletteCollapsed] = useState(false);

  // Params & env editing state
  const [paramsEditing, setParamsEditing] = useState(false);
  const [paramForm] = Form.useForm();
  const [envEditing, setEnvEditing] = useState(false);
  const [envForm] = Form.useForm();

  const { data: pipeline } = useQuery({
    queryKey: ['pipeline', pipelineId],
    queryFn: () => getPipeline(pipelineId!),
    enabled: !isNew && !!pipelineId,
  });

  const initialYaml = isNew ? DEFAULT_YAML : (pipeline ? yaml.dump(pipeline.definition, { lineWidth: 120, noRefs: true }) : '');

  const editor = usePipelineEditor(isNew ? DEFAULT_YAML : undefined);

  // Load from API when pipeline loaded
  useEffect(() => {
    if (pipeline && initialYaml) {
      editor.loadFromObject(pipeline.definition);
    }
  }, [pipeline]);

  // YAML content for Monaco (kept in sync)
  const [yamlContent, setYamlContent] = useState(initialYaml);

  // Sync YAML → pipelineDef when switching to builder tab
  const switchToBuilder = useCallback(() => {
    try {
      const parsed = yaml.load(yamlContent) as any;
      if (parsed && typeof parsed === 'object') {
        editor.loadFromObject(parsed);
        setTab('builder');
      }
    } catch (e: any) {
      message.error(`YAML 解析错误: ${e.message}`);
    }
  }, [yamlContent]);

  // Sync pipelineDef → YAML when switching to yaml tab
  const switchToYaml = useCallback(() => {
    const y = editor.toYaml();
    if (y) {
      setYamlContent(y);
    }
    setTab('yaml');
  }, [editor]);

  // Save mutation
  const saveMut = useMutation({
    mutationFn: async () => {
      const content = tab === 'yaml' ? yamlContent : editor.toYaml();
      try {
        yaml.load(content);
      } catch (e: unknown) {
        throw new Error(`YAML 解析错误: ${(e as Error).message}`);
      }
      // 提交保存前先做一次服务端静态校验（DSL 表达式 / for_each 展开 / 凭据归属）
      try {
        await validatePipelineYaml(content, projectId);
      } catch (e: unknown) {
        const msg = (e as Error & { response?: { data?: { message?: string } } })?.response?.data?.message
          ?? (e as Error).message;
        throw new Error(`Pipeline 校验失败: ${msg}`);
      }
      if (isNew) {
        return createPipeline(projectId!, { name: editor.pipelineDef?.name || 'unnamed', definition_yaml: content });
      }
      return updatePipeline(pipelineId!, { name: editor.pipelineDef?.name || 'unnamed', definition_yaml: content });
    },
    onSuccess: () => {
      message.success('保存成功');
      queryClient.invalidateQueries({ queryKey: ['pipelines'] });
      if (projectId) navigate(`/projects/${projectId}`);
    },
    onError: (e: Error) => message.error(e.message),
  });

  // Templates
  const { data: templates } = useQuery({
    queryKey: ['templates'],
    queryFn: getTemplates,
    enabled: isNew,
  });

  const { data: registeredEnvs } = useQuery({
    queryKey: ['execution-environments'],
    queryFn: getExecutionEnvironments,
    retry: false,
  });

  const envOptions = [
    {
      label: '内置档位',
      options: [
        { value: 'kubernetes', label: 'kubernetes（当前 K8s 集群）' },
        { value: 'local_docker', label: 'local_docker（本机 Docker）' },
        { value: 'host', label: 'host（宿主机直跑）' },
      ],
    },
    ...(registeredEnvs && registeredEnvs.length > 0
      ? [
          {
            label: '已登记执行环境',
            options: registeredEnvs
              .filter((e) => e.enabled !== false)
              .map((e) => ({
                value: e.name,
                label: (
                  <Space size={6}>
                    <span>{e.name}</span>
                    <Tag style={{ margin: 0, fontSize: 11 }}>
                      {e.kind === 'kubernetes'
                        ? 'K8s'
                        : e.kind === 'remote_docker'
                          ? `远程Docker(${e.auth_mode || 'none'})`
                          : '本地Docker'}
                    </Tag>
                    {e.last_test_ok === true && <Tag color="green" style={{ margin: 0, fontSize: 11 }}>连通</Tag>}
                    {e.last_test_ok === false && <Tag color="red" style={{ margin: 0, fontSize: 11 }}>异常</Tag>}
                  </Space>
                ),
              })),
          },
        ]
      : []),
  ];

  const saveTemplateMut = useMutation({
    mutationFn: (values: { name: string; description?: string; category?: string }) => {
      const content = tab === 'yaml' ? yamlContent : editor.toYaml();
      const definition = yaml.load(content) as Record<string, unknown>;
      return createTemplate({
        name: values.name,
        description: values.description || '',
        definition,
        category: values.category || 'general',
      });
    },
    onSuccess: () => {
      message.success('模板已保存');
      setSaveTemplateModalOpen(false);
      templateForm.resetFields();
      queryClient.invalidateQueries({ queryKey: ['templates'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const applyTemplate = (templateId: string) => {
    const tpl = templates?.find(t => t.id === templateId);
    if (!tpl) return;
    const newYaml = yaml.dump(tpl.definition, { lineWidth: 120, noRefs: true });
    setYamlContent(newYaml);
    editor.loadFromObject(tpl.definition);
    setTemplateModalOpen(false);
    message.success(`已应用模板: ${tpl.name}`);
  };

  // Step handlers
  /** 从 AddStepModal 选择类型后 */
  const handleAddStep = (type: string) => {
    setPendingAddType(type);
    setAddStepModalOpen(false);
    const pos = addStepPosition ?? editor.pipelineDef?.steps.length ?? 0;
    setSelectedStepIdx(pos);
    setConfigPanelOpen(true);
  };

  /** 从 StepPalette 直接添加到末尾 */
  const handleAddFromPalette = (type: string) => {
    // 先添加一个默认步骤，再打开配置面板编辑
    const defaults = getStepTypeMeta(type)?.default;
    const newStep: StepDef = { type, ...defaults } as StepDef;
    if ('name' in newStep && defaults) {
      newStep.name = defaults.name || type;
    }
    editor.addStep(newStep);
    const idx = (editor.pipelineDef?.steps.length ?? 1) - 1;
    setSelectedStepIdx(idx);
    setConfigPanelOpen(true);
  };

  /** 在步骤之间插入 */
  const handleAddBetween = (position: number) => {
    setAddStepPosition(position);
    setAddStepModalOpen(true);
  };

  /** 添加到最后 */
  const handleAddEnd = () => {
    setAddStepPosition(null);
    setAddStepModalOpen(true);
  };

  const handleStepSave = (index: number, step: StepDef) => {
    if (pendingAddType) {
      editor.addStep(step, index);
      setPendingAddType(null);
      setAddStepPosition(null);
    } else {
      editor.updateStep(index, step);
    }
    setConfigPanelOpen(false);
    setSelectedStepIdx(null);
  };

  const handleDeleteStep = (index: number) => {
    editor.removeStep(index);
    if (selectedStepIdx === index) {
      setSelectedStepIdx(null);
    } else if (selectedStepIdx && selectedStepIdx > index) {
      setSelectedStepIdx(selectedStepIdx - 1);
    }
  };

  // Params editing
  const openParamsEditor = () => {
    paramForm.setFieldsValue({ params: editor.pipelineDef?.params || [] });
    setParamsEditing(true);
  };

  const saveParams = () => {
    const values = paramForm.getFieldsValue();
    if (values.params) {
      values.params.forEach((p: any) => {
        if (p && p.type !== 'choice') {
          delete p.options;
        }
      });
      // @ts-ignore
      editor.updateMeta('params', values.params.length > 0 ? values.params : undefined);
    } else {
      editor.updateMeta('params', undefined);
    }
    setParamsEditing(false);
  };

  // Env editing
  const openEnvEditor = () => {
    envForm.setFieldsValue({ entries: Object.entries(editor.pipelineDef?.env || {}) });
    setEnvEditing(true);
  };

  const saveEnv = () => {
    const values = envForm.getFieldsValue();
    const env: Record<string, string> = {};
    (values.entries || []).forEach(([k, v]: [string, string]) => {
      if (k && k.trim()) env[k.trim()] = v ?? '';
    });
    editor.updateMeta('env', Object.keys(env).length > 0 ? env : undefined);
    setEnvEditing(false);
  };

  const canSave = editor.pipelineDef && editor.pipelineDef.name && editor.pipelineDef.steps.length > 0;

  const handleImagePreflight = async () => {
    const content = tab === 'yaml' ? yamlContent : editor.toYaml();
    try {
      yaml.load(content);
    } catch (e: unknown) {
      message.error(`YAML 解析错误: ${(e as Error).message}`);
      return;
    }
    setPreflightOpen(true);
    setPreflightLoading(true);
    setPreflightError(null);
    try {
      const res = await validatePipelineYaml(content, projectId);
      setPreflightResult(res);
    } catch (e: unknown) {
      const msg = (e as Error & { response?: { data?: { message?: string } } })?.response?.data?.message
        ?? (e as Error).message;
      setPreflightResult(null);
      setPreflightError(msg);
    } finally {
      setPreflightLoading(false);
    }
  };

  const preflightStatusMeta: Record<string, { label: string; tone: ToneName }> = {
    READY: { label: '已就绪 (本地)', tone: 'green' },
    OK: { label: '校验通过', tone: 'green' },
    PULLABLE: { label: '可拉取', tone: 'blue' },
    WARN: { label: '风险提示', tone: 'orange' },
    ACTION_REQUIRED: { label: '待处理', tone: 'red' },
    BLOCKED: { label: '策略拦截', tone: 'red' },
    SKIPPED: { label: '已跳过', tone: 'gray' },
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', flex: '1 1 0px', minHeight: 0, overflow: 'hidden' }}>
      {/* Header */}
      <div style={{ display: 'flex', flexWrap: 'wrap', justifyContent: 'space-between', alignItems: 'center', gap: 12, marginBottom: tokens.space.md, flexShrink: 0 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0, flex: '1 1 220px' }}>
          <Button icon={<ArrowLeftOutlined />} onClick={() => navigate(-1)} style={{ flex: 'none' }}>返回</Button>
          <h2 className="sm-page-title" style={{ margin: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} title={isNew ? '新建管道' : pipeline?.name || ''}>
            {isNew ? '新建管道' : `编辑: ${pipeline?.name || ''}`}
          </h2>
        </div>
        <Space wrap>
          <Button icon={<FileTextOutlined />} onClick={() => setTemplateModalOpen(true)} disabled={!isNew}>
            从模板创建
          </Button>
          <Button icon={<BookOutlined />} onClick={() => setHelpOpen(true)}>语法帮助</Button>
          <Button
            icon={<SafetyCertificateOutlined />}
            onClick={handleImagePreflight}
            loading={preflightLoading}
            disabled={!canSave}
          >
            镜像预检
          </Button>
          <Button icon={<CloudUploadOutlined />} onClick={() => { templateForm.resetFields(); setSaveTemplateModalOpen(true); }}>
            存为模板
          </Button>
          <Button type="primary" icon={<SaveOutlined />} onClick={() => saveMut.mutate()} loading={saveMut.isPending} disabled={!canSave}>
            保存
          </Button>
        </Space>
      </div>

      {/* Pipeline name */}
      {editor.pipelineDef && (
        <div style={{ marginBottom: 8, flexShrink: 0, display: 'flex', flexWrap: 'wrap', gap: 8 }}>
          <Input
            placeholder="管道名称"
            size="small"
            style={{ maxWidth: 360 }}
            value={editor.pipelineDef.name}
            onChange={(e) => editor.updateMeta('name', e.target.value)}
          />
          <AutoComplete
            allowClear
            size="small"
            style={{ width: 460, maxWidth: '100%' }}
            placeholder="执行环境：留空跟随 SunMao 部署环境，或选择/输入环境名"
            options={envOptions}
            value={editor.pipelineDef.environment || ''}
            filterOption={(input, option) =>
              Boolean(
                option &&
                  'value' in option &&
                  String(option.value ?? '').toLowerCase().includes(input.toLowerCase()),
              )
            }
            onChange={(val) => editor.updateMeta('environment', val?.trim() ? val : undefined)}
          />
          <Input
            allowClear
            size="small"
            style={{ width: 340, maxWidth: '100%' }}
            placeholder="默认镜像 default_image（可选，支持 ${VAR}，供 shell 继承）"
            value={editor.pipelineDef.default_image || ''}
            onChange={(e) => editor.updateMeta('default_image', e.target.value.trim() ? e.target.value : undefined)}
          />
        </div>
      )}

      {/* Parse error alert */}
      {editor.parseError && tab === 'builder' && (
        <Alert type="error" message={editor.parseError} style={{ marginBottom: 8, flexShrink: 0 }} closable />
      )}

      {/* Tab bar */}
      <div style={{ marginBottom: 8, flexShrink: 0 }}>
        <Tabs
          activeKey={tab}
          onChange={(key) => key === 'builder' ? switchToBuilder() : switchToYaml()}
          size="small"
          items={[
            { key: 'builder', label: <span><EyeOutlined /> 编排</span> },
            { key: 'yaml', label: <span><CodeOutlined /> YAML</span> },
          ]}
        />
      </div>

      {/* Main content area */}
      {tab === 'builder' && editor.pipelineDef ? (
        <div style={{ display: 'flex', flex: 1, gap: 12, overflow: 'hidden' }}>
          {/* Left: Step Palette */}
          <StepPalette
            collapsed={paletteCollapsed}
            onToggle={() => setPaletteCollapsed(!paletteCollapsed)}
            onAddType={handleAddFromPalette}
            stepCount={editor.pipelineDef.steps.length}
          />

          {/* Canvas: Visual step flow */}
          <div style={{
            flex: 1, overflow: 'auto', borderRadius: tokens.radius,
            background: palette.glassBg, border: `1px solid ${palette.glassBorder}`,
            padding: '16px 10px',
          }}>
            {/* Params & Env quick edit */}
            <div style={{ marginBottom: 12, display: 'flex', gap: 8, justifyContent: 'center' }}>
              <Button size="small" type="default" onClick={openParamsEditor} style={{ fontSize: 12 }}>
                构建参数 {editor.pipelineDef.params?.length ? `(${editor.pipelineDef.params.length})` : ''}
              </Button>
              <Button size="small" type="default" onClick={openEnvEditor} style={{ fontSize: 12 }}>
                环境变量 {editor.pipelineDef.env ? `(${Object.keys(editor.pipelineDef.env).length})` : ''}
              </Button>
            </div>

            <PipelineCanvas
              steps={editor.pipelineDef.steps}
              selectedIndex={selectedStepIdx}
              onSelect={(i) => { setSelectedStepIdx(i); setConfigPanelOpen(true); setPendingAddType(null); }}
              onReorder={editor.reorderSteps}
              onAddBetween={handleAddBetween}
              onAddEnd={handleAddEnd}
              onEdit={(i) => { setSelectedStepIdx(i); setConfigPanelOpen(true); setPendingAddType(null); }}
              onDelete={handleDeleteStep}
              onDuplicate={editor.duplicateStep}
            />
          </div>
        </div>
      ) : (
        /* YAML Tab: Full Monaco editor */
        <div
          style={{
            flex: 1,
            minHeight: 400,
            display: 'flex',
            flexDirection: 'column',
            overflow: 'hidden',
            borderRadius: tokens.radius,
            border: `1px solid ${palette.glassBorder}`,
          }}
        >
          <YamlEditor
            value={yamlContent}
            onChange={(v) => setYamlContent(v || '')}
            height="100%"
          />
        </div>
      )}

      {/* Step Config Drawer */}
      <StepConfigPanel
        open={configPanelOpen}
        step={
          pendingAddType
            ? (createDefaultStep(pendingAddType) as StepDef)
            : selectedStepIdx !== null && editor.pipelineDef
              ? editor.pipelineDef.steps[selectedStepIdx]
              : null
        }
        index={selectedStepIdx}
        onSave={handleStepSave}
        onClose={() => { setConfigPanelOpen(false); setPendingAddType(null); }}
      />

      {/* Add Step Modal */}
      <AddStepModal
        open={addStepModalOpen}
        onClose={() => setAddStepModalOpen(false)}
        onSelect={handleAddStep}
      />

      {/* Help Drawer */}
      <Drawer title="Pipeline 语法帮助" placement="right" width={720} open={helpOpen} onClose={() => setHelpOpen(false)}>
        <PipelineHelpContent />
      </Drawer>

      {/* Image Preflight Drawer */}
      <Drawer
        title="镜像与环境预检（动静分离分析）"
        placement="right"
        width={820}
        open={preflightOpen}
        onClose={() => setPreflightOpen(false)}
        extra={
          <Button size="small" onClick={handleImagePreflight} loading={preflightLoading}>
            重新预检
          </Button>
        }
      >
        {preflightError && (
          <Alert type="error" message={preflightError} showIcon style={{ marginBottom: 12 }} />
        )}
        {preflightResult && (
          <Space direction="vertical" size="middle" style={{ width: '100%' }}>
            <Space wrap size={8}>
              <Tag bordered={false} style={tintStyle('green')}>
                YAML 合法 · 展开步骤 {preflightResult.expanded_step_count} 个
              </Tag>
              {preflightResult.environment ? (
                <>
                  <Tag bordered={false} style={tintStyle('blue')}>
                    目标环境：{preflightResult.environment.name} ({preflightResult.environment.kind})
                  </Tag>
                  <Tag bordered={false} style={tintStyle('purple')}>
                    鉴权：{preflightResult.environment.image_auth_policy} · 拉取：{preflightResult.environment.pull_policy}
                  </Tag>
                  {preflightResult.environment.target_platform && (
                    <Tag bordered={false} style={tintStyle('teal')}>
                      架构：{preflightResult.environment.target_platform}
                    </Tag>
                  )}
                </>
              ) : (
                <Tag bordered={false} style={tintStyle('gray')}>
                  目标环境：跟随平台默认档位
                </Tag>
              )}
            </Space>

            {preflightResult.warnings && preflightResult.warnings.length > 0 && (
              <Alert
                type="warning"
                showIcon
                message={`发现 ${preflightResult.warnings.length} 项环境或镜像风险提示`}
                description={
                  <ul style={{ margin: '4px 0 0 18px', padding: 0 }}>
                    {preflightResult.warnings.map((w) => (
                      <li key={w}>{w}</li>
                    ))}
                  </ul>
                }
              />
            )}

            <Table<PipelineImageAnalysisItem>
              size="small"
              rowKey={(r, idx) => `${r.step_name}-${r.role}-${r.original_image}-${idx}`}
              pagination={false}
              dataSource={preflightResult.image_analysis ?? []}
              locale={{ emptyText: '当前流水线未提取到容器镜像依赖' }}
              columns={[
                {
                  title: '步骤',
                  key: 'step',
                  width: 135,
                  render: (_, r) => (
                    <Space direction="vertical" size={0}>
                      <Text strong style={{ fontSize: 12 }}>{r.step_name}</Text>
                      <Text type="secondary" style={{ fontSize: 11 }}>{r.step_type} · {r.role}</Text>
                    </Space>
                  ),
                },
                {
                  title: '类别',
                  dataIndex: 'dependency_kind',
                  key: 'dependency_kind',
                  width: 96,
                  render: (k: string) =>
                    k === 'dynamic_artifact' ? (
                      <Tag bordered={false} style={tintStyle('purple')}>动态产物</Tag>
                    ) : (
                      <Tag bordered={false} style={tintStyle('blue')}>静态依赖</Tag>
                    ),
                },
                {
                  title: '镜像映射（原始 → 解析）',
                  key: 'image',
                  width: 245,
                  render: (_, r) => (
                    <Space direction="vertical" size={0}>
                      <Text className="sm-mono" style={{ fontSize: 12 }}>{r.resolved_image}</Text>
                      {r.resolved_image !== r.original_image && (
                        <Text type="secondary" className="sm-mono" style={{ fontSize: 11 }}>
                          原引用：{r.original_image}
                        </Text>
                      )}
                      <Text type="secondary" style={{ fontSize: 11 }}>{r.detail}</Text>
                    </Space>
                  ),
                },
                {
                  title: '命中凭证',
                  key: 'cred',
                  width: 115,
                  render: (_, r) =>
                    r.credential_name ? (
                      <Tag bordered={false} style={tintStyle('teal')}>{r.credential_name}</Tag>
                    ) : (
                      <Text type="secondary" style={{ fontSize: 12 }}>
                        {r.auth_source || 'none'}
                      </Text>
                    ),
                },
                {
                  title: '就绪态',
                  dataIndex: 'status',
                  key: 'status',
                  width: 110,
                  render: (st: string) => {
                    const meta = preflightStatusMeta[st] || { label: st, tone: 'gray' as ToneName };
                    return (
                      <Tag bordered={false} style={tintStyle(meta.tone)}>
                        {meta.label}
                      </Tag>
                    );
                  },
                },
              ]}
            />
          </Space>
        )}
      </Drawer>

      {/* From Template Modal */}
      <Modal title="从模板创建" open={templateModalOpen} onCancel={() => setTemplateModalOpen(false)} footer={null} width={600}>
        <Select
          style={{ width: '100%' }}
          placeholder="选择一个模板..."
          showSearch
          optionFilterProp="label"
          onChange={applyTemplate}
          options={(templates ?? []).map(t => ({ value: t.id, label: `${t.name} (${t.category})` }))}
        />
        <div style={{ marginTop: 12 }}>
          <Text type="secondary" style={{ fontSize: 13 }}>
            选择模板后将覆盖当前编辑器的内容。
          </Text>
        </div>
      </Modal>

      {/* Save as Template Modal */}
      <Modal
        title="存为模板"
        open={saveTemplateModalOpen}
        onCancel={() => setSaveTemplateModalOpen(false)}
        onOk={() => templateForm.submit()}
        confirmLoading={saveTemplateMut.isPending}
      >
        <Form form={templateForm} layout="vertical" onFinish={saveTemplateMut.mutate}>
          <Form.Item name="name" label="模板名称" rules={[{ required: true, message: '请输入模板名称' }]}>
            <Input placeholder="my-template" />
          </Form.Item>
          <Form.Item name="category" label="分类" initialValue="general">
            <Select options={[
              { value: 'general', label: '通用' },
              { value: 'build', label: '构建' },
              { value: 'deploy', label: '部署' },
              { value: 'notification', label: '通知' },
            ]} />
          </Form.Item>
          <Form.Item name="description" label="描述">
            <Input.TextArea rows={2} placeholder="模板描述" />
          </Form.Item>
        </Form>
      </Modal>

      {/* Params Editor Modal */}
      <Modal title="构建参数" open={paramsEditing} onCancel={() => setParamsEditing(false)} onOk={saveParams} width={640}>
        <Form form={paramForm} layout="vertical" initialValues={{ params: [] }}>
          <Form.List name="params">
            {(fields, { add, remove }) => (
              <div>
                {fields.map(({ key, name, ...rest }) => (
                  <Card key={key} size="small" style={{ marginBottom: 8 }}>
                    <Space direction="vertical" style={{ width: '100%' }}>
                      <Space style={{ width: '100%' }}>
                        <Form.Item {...rest} name={[name, 'name']} rules={[{ required: true }]} style={{ marginBottom: 0, width: 140 }}>
                          <Input placeholder="参数名" size="small" />
                        </Form.Item>
                        <Form.Item {...rest} name={[name, 'type']} initialValue="string" style={{ marginBottom: 0, width: 100 }}>
                          <Select size="small" options={[
                            { value: 'string', label: 'string' },
                            { value: 'bool', label: 'bool' },
                            { value: 'choice', label: 'choice' },
                          ]} />
                        </Form.Item>
                        <Form.Item {...rest} name={[name, 'default']} style={{ marginBottom: 0, width: 120 }}>
                          <Input placeholder="默认值" size="small" />
                        </Form.Item>
                        <Form.Item {...rest} name={[name, 'required']} style={{ marginBottom: 0 }} valuePropName="checked">
                          <Switch size="small" checkedChildren="必填" unCheckedChildren="可选" />
                        </Form.Item>
                        <Button size="small" icon={<DeleteOutlined />} danger onClick={() => remove(name)} />
                      </Space>
                      <Form.Item {...rest} name={[name, 'description']} style={{ marginBottom: 0 }}>
                        <Input placeholder="参数说明" size="small" />
                      </Form.Item>
                      <Form.Item
                        noStyle
                        shouldUpdate={(prev, cur) => prev?.params?.[name]?.type !== cur?.params?.[name]?.type}
                      >
                        {({ getFieldValue }) =>
                          getFieldValue(['params', name, 'type']) === 'choice' ? (
                            <Form.Item {...rest} name={[name, 'options']} style={{ marginBottom: 0 }}>
                              <Select mode="tags" size="small" placeholder="choice 选项（逗号分隔）" tokenSeparators={[',']} />
                            </Form.Item>
                          ) : null
                        }
                      </Form.Item>
                    </Space>
                  </Card>
                ))}
                <Button type="dashed" onClick={() => add()} icon={<PlusOutlined />} block>
                  添加参数
                </Button>
              </div>
            )}
          </Form.List>
        </Form>
      </Modal>

      {/* Env Editor Modal */}
      <Modal title="环境变量" open={envEditing} onCancel={() => setEnvEditing(false)} onOk={saveEnv} width={760}>
        <Form form={envForm} layout="vertical" initialValues={{ entries: [] }}>
          <Form.List name="entries">
            {(fields, { add, remove }) => (
              <div>
                {fields.map(({ key, name, ...rest }) => (
                  <div
                    key={key}
                    style={{ display: 'flex', gap: 8, alignItems: 'center', marginBottom: 8 }}
                  >
                    <Form.Item
                      {...rest}
                      name={[name, 0]}
                      rules={[{ required: true }]}
                      style={{ marginBottom: 0, flex: '0 0 35%' }}
                    >
                      <Input placeholder="KEY" size="small" className="sm-mono" />
                    </Form.Item>
                    <Form.Item
                      {...rest}
                      name={[name, 1]}
                      style={{ marginBottom: 0, flex: 1, minWidth: 0 }}
                    >
                      <Input placeholder="value" size="small" className="sm-mono" />
                    </Form.Item>
                    <Button
                      size="small"
                      icon={<DeleteOutlined />}
                      danger
                      style={{ flex: 'none' }}
                      onClick={() => remove(name)}
                    />
                  </div>
                ))}
                <Button type="dashed" onClick={() => add() as any} icon={<PlusOutlined />} block>
                  添加变量
                </Button>
              </div>
            )}
          </Form.List>
        </Form>
      </Modal>
    </div>
  );
};

export default PipelineEditor;
