import React, { useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import {
  Table, Button, Space, Modal, Form, Input, message, Popconfirm, Tag, AutoComplete, Card, Tabs, Typography, Drawer,
} from 'antd';
import { PlusOutlined, DeleteOutlined, EyeOutlined, EditOutlined, FileAddOutlined, HistoryOutlined, RollbackOutlined } from '@ant-design/icons';
import { getTemplates, createTemplate, deleteTemplate } from '../api/templates';
import {
  getHelmCharts, createHelmChart, updateHelmChart, deleteHelmChart,
  getHelmChartVersions, publishHelmChartVersion, rollbackHelmChartVersion,
} from '../api/helmCharts';
import type { Template, HelmChartTemplate, HelmChartVersion } from '../types';
import dayjs from 'dayjs';
import Editor from '@monaco-editor/react';
import * as yaml from 'js-yaml';
import { tintStyle, palette, tokens, type ToneName } from '../theme';

const CATEGORY_OPTIONS = ['general', 'build', 'deploy', 'helm', 'notification', 'ssh-deploy', 'wait'];

const categoryTones: Record<string, ToneName> = {
  general: 'gray',
  build: 'orange',
  deploy: 'green',
  helm: 'teal',
  notification: 'purple',
  'ssh-deploy': 'red',
  wait: 'yellow',
};

const STARTER_HELM_FILES: Record<string, string> = {
  'Chart.yaml': `apiVersion: v2
name: demo-service
description: SunMao 平台托管的示例 Helm Chart 模板
type: application
version: 0.1.0
appVersion: "1.0.0"
`,
  'values.yaml': `replicaCount: 1
image:
  repository: ghcr.io/example/demo-service
  tag: latest
  pullPolicy: IfNotPresent
imagePullSecrets:
  - name: registry-pull-secret
service:
  port: 8080
`,
  'templates/deployment.yaml': `apiVersion: apps/v1
kind: Deployment
metadata:
  name: {{ .Release.Name }}
  labels:
    app: {{ .Release.Name }}
spec:
  replicas: {{ .Values.replicaCount }}
  selector:
    matchLabels:
      app: {{ .Release.Name }}
  template:
    metadata:
      labels:
        app: {{ .Release.Name }}
    spec:
      {{- with .Values.imagePullSecrets }}
      imagePullSecrets:
        {{- toYaml . | nindent 8 }}
      {{- end }}
      containers:
        - name: app
          image: "{{ .Values.image.repository }}:{{ .Values.image.tag }}"
          imagePullPolicy: {{ .Values.image.pullPolicy }}
          ports:
            - containerPort: {{ .Values.service.port }}
`,
};

const Templates: React.FC = () => {
  const queryClient = useQueryClient();
  const [activeTab, setActiveTab] = useState<'pipeline' | 'helm'>('pipeline');

  // ─── Pipeline 模板状态 ───────────────────────────────────────
  const [form] = Form.useForm();
  const [modalOpen, setModalOpen] = useState(false);
  const [previewId, setPreviewId] = useState<string | null>(null);
  const [yamlText, setYamlText] = useState('');

  // ─── 平台 Helm Chart 模板状态 ────────────────────────────────
  const [chartForm] = Form.useForm();
  const [chartModalOpen, setChartModalOpen] = useState(false);
  const [editingChart, setEditingChart] = useState<HelmChartTemplate | null>(null);
  const [previewChart, setPreviewChart] = useState<HelmChartTemplate | null>(null);
  const [chartFiles, setChartFiles] = useState<Record<string, string>>({});
  const [activeFilePath, setActiveFilePath] = useState<string>('Chart.yaml');
  const [newFilePath, setNewFilePath] = useState('');
  const [versionChart, setVersionChart] = useState<HelmChartTemplate | null>(null);
  const [publishVerModal, setPublishVerModal] = useState(false);
  const [versionForm] = Form.useForm();
  const [snapshotVersion, setSnapshotVersion] = useState<HelmChartVersion | null>(null);

  const { data: templates, isLoading } = useQuery({
    queryKey: ['templates'],
    queryFn: getTemplates,
  });

  const { data: helmCharts, isLoading: chartsLoading } = useQuery({
    queryKey: ['helm-charts'],
    queryFn: getHelmCharts,
  });

  const createMut = useMutation({
    mutationFn: createTemplate,
    onSuccess: () => {
      message.success('模板已创建');
      setModalOpen(false);
      form.resetFields();
      setYamlText('');
      queryClient.invalidateQueries({ queryKey: ['templates'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteMut = useMutation({
    mutationFn: deleteTemplate,
    onSuccess: () => {
      message.success('模板已删除');
      queryClient.invalidateQueries({ queryKey: ['templates'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const createChartMut = useMutation({
    mutationFn: createHelmChart,
    onSuccess: () => {
      message.success('Helm Chart 模板已创建');
      setChartModalOpen(false);
      queryClient.invalidateQueries({ queryKey: ['helm-charts'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateChartMut = useMutation({
    mutationFn: ({ id, data }: { id: string; data: { version?: string; description?: string; files?: Record<string, string> } }) =>
      updateHelmChart(id, data),
    onSuccess: () => {
      message.success('Helm Chart 模板已更新');
      setChartModalOpen(false);
      queryClient.invalidateQueries({ queryKey: ['helm-charts'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const deleteChartMut = useMutation({
    mutationFn: deleteHelmChart,
    onSuccess: () => {
      message.success('Helm Chart 模板已删除');
      queryClient.invalidateQueries({ queryKey: ['helm-charts'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const { data: chartVersions, isLoading: versionsLoading } = useQuery({
    queryKey: ['helm-chart-versions', versionChart?.id],
    queryFn: () => getHelmChartVersions(versionChart!.id),
    enabled: !!versionChart,
  });

  const publishVerMut = useMutation({
    mutationFn: ({ id, data }: { id: string; data: { version: string; files: Record<string, string>; changelog?: string; activate?: boolean } }) =>
      publishHelmChartVersion(id, data),
    onSuccess: () => {
      message.success('已发布新版本快照');
      setPublishVerModal(false);
      versionForm.resetFields();
      queryClient.invalidateQueries({ queryKey: ['helm-chart-versions', versionChart?.id] });
      queryClient.invalidateQueries({ queryKey: ['helm-charts'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const rollbackMut = useMutation({
    mutationFn: ({ id, version }: { id: string; version: string }) =>
      rollbackHelmChartVersion(id, version),
    onSuccess: (updated) => {
      message.success(`已将「${updated.name}」激活版本回退至 ${updated.version}`);
      queryClient.invalidateQueries({ queryKey: ['helm-chart-versions', versionChart?.id] });
      queryClient.invalidateQueries({ queryKey: ['helm-charts'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const handleCreate = async () => {
    const values = await form.validateFields();
    let definition: Record<string, unknown>;
    try {
      definition = yaml.load(yamlText) as Record<string, unknown>;
    } catch (e: any) {
      message.error(`YAML 格式错误: ${e.message}`);
      return;
    }
    createMut.mutate({
      name: values.name,
      description: values.description || '',
      definition,
      category: values.category || 'general',
    });
  };

  const openNewChartModal = () => {
    setEditingChart(null);
    chartForm.resetFields();
    chartForm.setFieldsValue({ version: '0.1.0', description: '' });
    const initial = { ...STARTER_HELM_FILES };
    setChartFiles(initial);
    setActiveFilePath('Chart.yaml');
    setNewFilePath('');
    setChartModalOpen(true);
  };

  const openEditChartModal = (chart: HelmChartTemplate) => {
    setEditingChart(chart);
    chartForm.setFieldsValue({
      name: chart.name,
      version: chart.version,
      description: chart.description,
    });
    const cloned = { ...chart.files };
    setChartFiles(cloned);
    setActiveFilePath(Object.keys(cloned)[0] || 'Chart.yaml');
    setNewFilePath('');
    setChartModalOpen(true);
  };

  const handleAddChartFile = () => {
    const cleaned = newFilePath.trim().replace(/^\/+/, '');
    if (!cleaned) return;
    if (cleaned.includes('..') || cleaned.includes('\\')) {
      message.error('文件路径不合法，禁止包含 .. 或反斜杠');
      return;
    }
    if (chartFiles[cleaned] !== undefined) {
      setActiveFilePath(cleaned);
      setNewFilePath('');
      return;
    }
    setChartFiles((prev) => ({ ...prev, [cleaned]: '' }));
    setActiveFilePath(cleaned);
    setNewFilePath('');
  };

  const handleRemoveChartFile = (path: string) => {
    if (path === 'Chart.yaml') {
      message.warning('Chart.yaml 为必需文件，不可删除');
      return;
    }
    const next = { ...chartFiles };
    delete next[path];
    setChartFiles(next);
    if (activeFilePath === path) {
      setActiveFilePath(Object.keys(next)[0] || 'Chart.yaml');
    }
  };

  const handleSaveChart = async () => {
    const values = await chartForm.validateFields();
    if (!chartFiles['Chart.yaml']?.trim()) {
      message.error('必须提供非空的 Chart.yaml');
      return;
    }
    if (editingChart) {
      updateChartMut.mutate({
        id: editingChart.id,
        data: {
          version: values.version || '0.1.0',
          description: values.description || '',
          files: chartFiles,
        },
      });
    } else {
      createChartMut.mutate({
        name: values.name,
        version: values.version || '0.1.0',
        description: values.description || '',
        files: chartFiles,
      });
    }
  };

  const previewTemplate = templates?.find((t) => t.id === previewId);

  const columns = [
    {
      title: '名称',
      dataIndex: 'name',
      key: 'name',
      width: 170,
      render: (v: string) => (
        <Typography.Text strong ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '分类',
      dataIndex: 'category',
      key: 'category',
      width: 105,
      render: (v: string) => <Tag bordered={false} style={tintStyle(categoryTones[v] || 'gray')}>{v}</Tag>,
    },
    {
      title: '描述',
      dataIndex: 'description',
      key: 'description',
      render: (v: string) =>
        v ? (
          <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {v}
          </Typography.Text>
        ) : (
          '-'
        ),
    },
    {
      title: '创建时间',
      dataIndex: 'created_at',
      key: 'created_at',
      width: 155,
      render: (v: string) => (
        <span style={{ whiteSpace: 'nowrap' }} title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
          {dayjs(v).format('MM-DD HH:mm')}
        </span>
      ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 120,
      render: (_: unknown, record: Template) => (
        <Space size={4}>
          <Button size="small" icon={<EyeOutlined />} onClick={() => setPreviewId(record.id)}>
            预览
          </Button>
          <Popconfirm title="确认删除此模板？" onConfirm={() => deleteMut.mutate(record.id)}>
            <Button size="small" danger icon={<DeleteOutlined />} />
          </Popconfirm>
        </Space>
      ),
    },
  ];

  const chartColumns = [
    {
      title: '模板名称',
      dataIndex: 'name',
      key: 'name',
      width: 185,
      render: (v: string) => (
        <Typography.Text code ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
          {v}
        </Typography.Text>
      ),
    },
    {
      title: '版本',
      dataIndex: 'version',
      key: 'version',
      width: 96,
      render: (v: string) => <Tag bordered={false} style={tintStyle('teal')}>{v}</Tag>,
    },
    {
      title: '文件数',
      key: 'fileCount',
      width: 82,
      render: (_: unknown, record: HelmChartTemplate) => `${Object.keys(record.files || {}).length} 个`,
    },
    {
      title: '描述',
      dataIndex: 'description',
      key: 'description',
      render: (v: string) =>
        v ? (
          <Typography.Text ellipsis={{ tooltip: true }} style={{ maxWidth: '100%' }}>
            {v}
          </Typography.Text>
        ) : (
          '-'
        ),
    },
    {
      title: '更新时间',
      dataIndex: 'updated_at',
      key: 'updated_at',
      width: 155,
      render: (v: string) => (
        <span style={{ whiteSpace: 'nowrap' }} title={dayjs(v).format('YYYY-MM-DD HH:mm:ss')}>
          {dayjs(v).format('MM-DD HH:mm')}
        </span>
      ),
    },
    {
      title: '操作',
      key: 'actions',
      width: 260,
      render: (_: unknown, record: HelmChartTemplate) => (
        <Space size={4}>
          <Button size="small" icon={<EyeOutlined />} onClick={() => setPreviewChart(record)}>
            预览
          </Button>
          <Button size="small" icon={<HistoryOutlined />} onClick={() => setVersionChart(record)}>
            版本
          </Button>
          <Button size="small" icon={<EditOutlined />} onClick={() => openEditChartModal(record)}>
            编辑
          </Button>
          <Popconfirm title="确认删除此 Helm Chart 模板？" onConfirm={() => deleteChartMut.mutate(record.id)}>
            <Button size="small" danger icon={<DeleteOutlined />} />
          </Popconfirm>
        </Space>
      ),
    },
  ];

  const fileList = Object.keys(chartFiles).sort((a, b) => {
    if (a === 'Chart.yaml') return -1;
    if (b === 'Chart.yaml') return 1;
    if (a === 'values.yaml') return -1;
    if (b === 'values.yaml') return 1;
    return a.localeCompare(b);
  });

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 12, flexWrap: 'wrap', marginBottom: tokens.space.md }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>模板管理</h2>
        {activeTab === 'pipeline' ? (
          <Button type="primary" icon={<PlusOutlined />} onClick={() => { form.resetFields(); setYamlText(''); setModalOpen(true); }}>
            新建 Pipeline 模板
          </Button>
        ) : (
          <Button type="primary" icon={<PlusOutlined />} onClick={openNewChartModal}>
            新建 Helm Chart 模板
          </Button>
        )}
      </div>

      <Card className="sm-glass" size="small">
        <Tabs
          activeKey={activeTab}
          onChange={(k) => setActiveTab(k as 'pipeline' | 'helm')}
          items={[
            {
              key: 'pipeline',
              label: `Pipeline 模板 (${templates?.length ?? 0})`,
              children: (
                <Table
                  rowKey="id"
                  tableLayout="fixed"
                  size="small"
                  columns={columns}
                  dataSource={templates}
                  loading={isLoading}
                  pagination={{
                    pageSize: 15,
                    showSizeChanger: true,
                    hideOnSinglePage: true,
                    showTotal: (t) => `共 ${t} 个模板`,
                  }}
                />
              ),
            },
            {
              key: 'helm',
              label: `Helm Chart 模板 (${helmCharts?.length ?? 0})`,
              children: (
                <div>
                  <Typography.Paragraph type="secondary" style={{ marginBottom: 12 }}>
                    在此维护平台托管的 Helm Chart 多文件模板，在 Pipeline 的 <Typography.Text code>helm_deploy</Typography.Text> 步骤中通过{' '}
                    <Typography.Text code>chart_template: &lt;名称&gt;</Typography.Text> 或 <Typography.Text code>chart: platform://&lt;名称&gt;</Typography.Text> 直接引用。
                  </Typography.Paragraph>
                  <Table
                    rowKey="id"
                    tableLayout="fixed"
                    size="small"
                    columns={chartColumns}
                    dataSource={helmCharts}
                    loading={chartsLoading}
                    pagination={{
                      pageSize: 15,
                      showSizeChanger: true,
                      hideOnSinglePage: true,
                      showTotal: (t) => `共 ${t} 个 Chart 模板`,
                    }}
                  />
                </div>
              ),
            },
          ]}
        />
      </Card>

      {/* 新建 Pipeline 模板 Modal */}
      <Modal
        title="新建 Pipeline 模板"
        open={modalOpen}
        onOk={handleCreate}
        onCancel={() => setModalOpen(false)}
        confirmLoading={createMut.isPending}
        okText="创建"
        cancelText="取消"
        width={720}
        destroyOnClose
      >
        <Form form={form} layout="vertical">
          <Form.Item name="name" label="模板名称" rules={[{ required: true, message: '请输入名称' }]}>
            <Input placeholder="my-template" />
          </Form.Item>
          <Form.Item name="category" label="分类">
            <AutoComplete
              options={CATEGORY_OPTIONS.map((c) => ({ value: c }))}
              placeholder="general"
              allowClear
            />
          </Form.Item>
          <Form.Item name="description" label="描述">
            <Input.TextArea rows={2} placeholder="模板描述" />
          </Form.Item>
          <Form.Item label="Definition (YAML)" required>
            <div style={{ border: `1px solid ${palette.glassBorder}`, borderRadius: tokens.radiusSm, overflow: 'hidden' }}>
              <Editor
                height="300px"
                language="yaml"
                theme="vs-dark"
                value={yamlText}
                onChange={(v) => setYamlText(v || '')}
                options={{ minimap: { enabled: false }, lineNumbers: 'on', wordWrap: 'on' }}
              />
            </div>
          </Form.Item>
        </Form>
      </Modal>

      {/* 预览 Pipeline 模板 Modal */}
      <Modal
        title={previewTemplate?.name || '模板预览'}
        open={!!previewId}
        onCancel={() => setPreviewId(null)}
        footer={null}
        width="80%"
      >
        {previewTemplate && (
          <Editor
            height="500px"
            language="yaml"
            theme="vs-dark"
            value={yaml.dump(previewTemplate.definition as any)}
            options={{ readOnly: true, minimap: { enabled: false }, lineNumbers: 'on', wordWrap: 'on' }}
          />
        )}
      </Modal>

      {/* 新建 / 编辑平台 Helm Chart 模板 Modal */}
      <Modal
        title={editingChart ? `编辑 Helm Chart 模板：${editingChart.name}` : '新建平台 Helm Chart 模板'}
        open={chartModalOpen}
        onOk={handleSaveChart}
        onCancel={() => setChartModalOpen(false)}
        confirmLoading={createChartMut.isPending || updateChartMut.isPending}
        okText={editingChart ? '保存' : '创建'}
        cancelText="取消"
        width={900}
        destroyOnClose
      >
        <Form form={chartForm} layout="vertical">
          <Space style={{ width: '100%' }} size="middle" wrap>
            <Form.Item
              name="name"
              label="Chart 模板名称"
              rules={[{ required: true, message: '请输入名称（字母/数字/-/_/.）' }]}
              style={{ width: 260 }}
            >
              <Input placeholder="web-service" disabled={!!editingChart} />
            </Form.Item>
            <Form.Item name="version" label="版本号" style={{ width: 160 }}>
              <Input placeholder="0.1.0" />
            </Form.Item>
            <Form.Item name="description" label="描述" style={{ width: 380 }}>
              <Input placeholder="适用于常规无状态服务发布" />
            </Form.Item>
          </Space>

          <div style={{ display: 'flex', gap: 12, marginTop: 4 }}>
            <div style={{ width: 240, display: 'flex', flexDirection: 'column', gap: 8 }}>
              <Space.Compact style={{ width: '100%' }}>
                <Input
                  size="small"
                  placeholder="templates/service.yaml"
                  value={newFilePath}
                  onChange={(e) => setNewFilePath(e.target.value)}
                  onPressEnter={handleAddChartFile}
                />
                <Button size="small" icon={<FileAddOutlined />} onClick={handleAddChartFile} />
              </Space.Compact>
              <div
                style={{
                  border: `1px solid ${palette.glassBorder}`,
                  borderRadius: tokens.radiusSm,
                  padding: 6,
                  maxHeight: 340,
                  overflowY: 'auto',
                }}
              >
                {fileList.map((filePath) => {
                  const selected = filePath === activeFilePath;
                  return (
                    <div
                      key={filePath}
                      onClick={() => setActiveFilePath(filePath)}
                      style={{
                        display: 'flex',
                        justifyContent: 'space-between',
                        alignItems: 'center',
                        padding: '6px 8px',
                        borderRadius: 6,
                        cursor: 'pointer',
                        background: selected ? 'rgba(0, 122, 255, 0.14)' : 'transparent',
                        marginBottom: 2,
                      }}
                    >
                      <span style={{ fontSize: 12, wordBreak: 'break-all' }}>{filePath}</span>
                      {filePath !== 'Chart.yaml' && (
                        <Button
                          size="small"
                          type="text"
                          danger
                          icon={<DeleteOutlined />}
                          onClick={(e) => {
                            e.stopPropagation();
                            handleRemoveChartFile(filePath);
                          }}
                        />
                      )}
                    </div>
                  );
                })}
              </div>
            </div>

            <div style={{ flex: 1 }}>
              <div style={{ marginBottom: 6, fontSize: 12, color: palette.textSecondary }}>
                当前文件：<Typography.Text code>{activeFilePath}</Typography.Text>
              </div>
              <div style={{ border: `1px solid ${palette.glassBorder}`, borderRadius: tokens.radiusSm, overflow: 'hidden' }}>
                <Editor
                  height="360px"
                  language="yaml"
                  theme="vs-dark"
                  value={chartFiles[activeFilePath] ?? ''}
                  onChange={(v) =>
                    setChartFiles((prev) => ({ ...prev, [activeFilePath]: v || '' }))
                  }
                  options={{ minimap: { enabled: false }, lineNumbers: 'on', wordWrap: 'on' }}
                />
              </div>
            </div>
          </div>
        </Form>
      </Modal>

      {/* 预览 Helm Chart 模板 Modal */}
      <Modal
        title={previewChart ? `Helm Chart 预览：${previewChart.name} (${previewChart.version})` : 'Chart 预览'}
        open={!!previewChart}
        onCancel={() => setPreviewChart(null)}
        footer={null}
        width="80%"
      >
        {previewChart && (
          <Tabs
            items={Object.entries(previewChart.files).map(([filePath, content]) => ({
              key: filePath,
              label: filePath,
              children: (
                <Editor
                  height="460px"
                  language="yaml"
                  theme="vs-dark"
                  value={content}
                  options={{ readOnly: true, minimap: { enabled: false }, lineNumbers: 'on', wordWrap: 'on' }}
                />
              ),
            }))}
          />
        )}
      </Modal>

      <Drawer
        title={versionChart ? `Chart 版本历史：${versionChart.name}` : 'Chart 版本历史'}
        open={!!versionChart}
        width={760}
        onClose={() => setVersionChart(null)}
        extra={
          versionChart && (
            <Button
              type="primary"
              size="small"
              icon={<PlusOutlined />}
              onClick={() => {
                versionForm.resetFields();
                setPublishVerModal(true);
              }}
            >
              基于当前文件发布新版本
            </Button>
          )
        }
      >
        <Table
          size="small"
          loading={versionsLoading}
          rowKey="id"
          pagination={false}
          dataSource={chartVersions || []}
          columns={[
            {
              title: '版本',
              dataIndex: 'version',
              key: 'version',
              width: 140,
              render: (v: string, r: HelmChartVersion) => (
                <Space>
                  <Typography.Text code>{v}</Typography.Text>
                  {r.is_active && <Tag color="green">当前激活</Tag>}
                </Space>
              ),
            },
            { title: '变更说明', dataIndex: 'changelog', key: 'changelog' },
            { title: '发布人', dataIndex: 'created_by', key: 'created_by', width: 100 },
            {
              title: '发布时间',
              dataIndex: 'created_at',
              key: 'created_at',
              width: 140,
              render: (v: string) => dayjs(v).format('MM-DD HH:mm'),
            },
            {
              title: '操作',
              key: 'actions',
              width: 160,
              render: (_: unknown, r: HelmChartVersion) => (
                <Space>
                  <Button size="small" icon={<EyeOutlined />} onClick={() => setSnapshotVersion(r)}>
                    文件
                  </Button>
                  {!r.is_active && versionChart && (
                    <Popconfirm
                      title={`确定将激活版本回退至 ${r.version}？`}
                      onConfirm={() => rollbackMut.mutate({ id: versionChart.id, version: r.version })}
                    >
                      <Button size="small" icon={<RollbackOutlined />} loading={rollbackMut.isPending}>
                        回退
                      </Button>
                    </Popconfirm>
                  )}
                </Space>
              ),
            },
          ]}
        />
      </Drawer>

      <Modal
        title={versionChart ? `发布新版本：${versionChart.name}` : '发布新版本'}
        open={publishVerModal}
        onCancel={() => setPublishVerModal(false)}
        onOk={() =>
          versionForm.validateFields().then((v) => {
            if (!versionChart) return;
            publishVerMut.mutate({
              id: versionChart.id,
              data: {
                version: v.version,
                changelog: v.changelog || '',
                files: versionChart.files,
                activate: true,
              },
            });
          })
        }
        confirmLoading={publishVerMut.isPending}
      >
        <Form form={versionForm} layout="vertical">
          <Form.Item name="version" label="新版本号" rules={[{ required: true }]}>
            <Input placeholder="0.2.0" />
          </Form.Item>
          <Form.Item name="changelog" label="版本变更说明">
            <Input.TextArea rows={3} />
          </Form.Item>
        </Form>
      </Modal>

      <Modal
        title={snapshotVersion ? `快照文件 (${snapshotVersion.version})` : '快照文件'}
        open={!!snapshotVersion}
        onCancel={() => setSnapshotVersion(null)}
        footer={null}
        width="75%"
      >
        {snapshotVersion && (
          <Tabs
            items={Object.entries(snapshotVersion.files).map(([filePath, content]) => ({
              key: filePath,
              label: filePath,
              children: (
                <Editor
                  height="420px"
                  language="yaml"
                  theme="vs-dark"
                  value={content}
                  options={{ readOnly: true, minimap: { enabled: false }, lineNumbers: 'on', wordWrap: 'on' }}
                />
              ),
            }))}
          />
        )}
      </Modal>
    </div>
  );
};

export default Templates;
