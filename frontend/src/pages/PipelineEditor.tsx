import React, { useState, useEffect } from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Button, Input, Space, message, Card, Drawer, Select, Modal, Form } from 'antd';
import { SaveOutlined, ArrowLeftOutlined, BookOutlined, FileTextOutlined, CloudUploadOutlined } from '@ant-design/icons';
import * as yaml from 'js-yaml';
import { getPipeline, createPipeline, updatePipeline } from '../api/pipelines';
import { getTemplates, createTemplate } from '../api/templates';
import YamlEditor from '../components/YamlEditor';
import PipelineHelpContent from '../components/PipelineHelpContent';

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

  const [name, setName] = useState('');
  const [yamlContent, setYamlContent] = useState(DEFAULT_YAML);
  const [helpOpen, setHelpOpen] = useState(false);
  const [templateModalOpen, setTemplateModalOpen] = useState(false);
  const [saveTemplateModalOpen, setSaveTemplateModalOpen] = useState(false);
  const [templateForm] = Form.useForm();

  const { data: pipeline } = useQuery({
    queryKey: ['pipeline', pipelineId],
    queryFn: () => getPipeline(pipelineId!),
    enabled: !isNew && !!pipelineId,
  });

  const { data: templates } = useQuery({
    queryKey: ['templates'],
    queryFn: getTemplates,
    enabled: isNew,
  });

  useEffect(() => {
    if (pipeline) {
      setName(pipeline.name);
      setYamlContent(yaml.dump(pipeline.definition, { lineWidth: 120, noRefs: true }));
    }
  }, [pipeline]);

  const saveMut = useMutation({
    mutationFn: async () => {
      try {
        yaml.load(yamlContent);
      } catch (e: unknown) {
        throw new Error(`YAML 解析错误: ${(e as Error).message}`);
      }
      if (isNew) {
        return createPipeline(projectId!, { name, definition_yaml: yamlContent });
      }
      return updatePipeline(pipelineId!, { name, definition_yaml: yamlContent });
    },
    onSuccess: () => {
      message.success('保存成功');
      queryClient.invalidateQueries({ queryKey: ['pipelines'] });
      if (projectId) navigate(`/projects/${projectId}`);
    },
    onError: (e: Error) => message.error(e.message),
  });

  const saveTemplateMut = useMutation({
    mutationFn: (values: { name: string; description?: string; category?: string }) => {
      const definition = yaml.load(yamlContent) as Record<string, unknown>;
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
    setYamlContent(yaml.dump(tpl.definition, { lineWidth: 120, noRefs: true }));
    setName(tpl.name);
    setTemplateModalOpen(false);
    message.success(`已应用模板: ${tpl.name}`);
  };

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 16 }}>
        <Space>
          <Button icon={<ArrowLeftOutlined />} onClick={() => navigate(-1)}>
            返回
          </Button>
          <h2 className="sm-page-title" style={{ margin: 0 }}>{isNew ? '新建管道' : `编辑管道: ${pipeline?.name || ''}`}</h2>
        </Space>
        <Space>
          {isNew && (
            <Button icon={<FileTextOutlined />} onClick={() => setTemplateModalOpen(true)}>
              从模板创建
            </Button>
          )}
          <Button icon={<BookOutlined />} onClick={() => setHelpOpen(true)}>
            语法帮助
          </Button>
          <Button icon={<CloudUploadOutlined />} onClick={() => { templateForm.resetFields(); setSaveTemplateModalOpen(true); }}>
            存为模板
          </Button>
          <Button
            type="primary"
            icon={<SaveOutlined />}
            onClick={() => saveMut.mutate()}
            loading={saveMut.isPending}
          >
            保存
          </Button>
        </Space>
      </div>

      <Card size="small" style={{ marginBottom: 16 }}>
        <Space direction="vertical" style={{ width: '100%' }}>
          <div>
            <label style={{ fontWeight: 500 }}>管道名称</label>
            <Input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="my-pipeline"
              style={{ marginTop: 4 }}
            />
          </div>
        </Space>
      </Card>

      <Card title="Pipeline 定义 (YAML)" size="small">
        <YamlEditor value={yamlContent} onChange={setYamlContent} height={500} />
      </Card>

      <Drawer
        title="Pipeline 语法帮助"
        placement="right"
        width={720}
        open={helpOpen}
        onClose={() => setHelpOpen(false)}
      >
        <PipelineHelpContent />
      </Drawer>

      {/* 从模板创建 Modal */}
      <Modal
        title="从模板创建"
        open={templateModalOpen}
        onCancel={() => setTemplateModalOpen(false)}
        footer={null}
        width={600}
      >
        <Select
          style={{ width: '100%' }}
          placeholder="选择一个模板..."
          showSearch
          optionFilterProp="label"
          onChange={applyTemplate}
          options={(templates ?? []).map(t => ({
            value: t.id,
            label: `${t.name} (${t.category})`,
          }))}
        />
        <div style={{ marginTop: 16 }}>
          <p style={{ color: '#8e8e93', fontSize: 13 }}>
            选择一个模板后，编辑器中会填入模板内容，您可以根据需要修改。
          </p>
        </div>
      </Modal>

      {/* 存为模板 Modal */}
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
            <Select
              options={[
                { value: 'general', label: '通用' },
                { value: 'build', label: '构建' },
                { value: 'deploy', label: '部署' },
                { value: 'notification', label: '通知' },
              ]}
            />
          </Form.Item>
          <Form.Item name="description" label="描述">
            <Input.TextArea rows={2} placeholder="模板描述" />
          </Form.Item>
        </Form>
      </Modal>
    </div>
  );
};

export default PipelineEditor;
