import React, { useState, useEffect } from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Button, Input, Space, message, Card } from 'antd';
import { SaveOutlined, ArrowLeftOutlined } from '@ant-design/icons';
import * as yaml from 'js-yaml';
import { getPipeline, createPipeline, updatePipeline } from '../api/pipelines';
import YamlEditor from '../components/YamlEditor';

const DEFAULT_YAML = `name: my-pipeline
description: ""

env:
  SWR_REGISTRY: swr.cn-north-4.myhuaweicloud.com
  SWR_ORG: sunmao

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

  const { data: pipeline } = useQuery({
    queryKey: ['pipeline', pipelineId],
    queryFn: () => getPipeline(pipelineId!),
    enabled: !isNew && !!pipelineId,
  });

  useEffect(() => {
    if (pipeline) {
      setName(pipeline.name);
      setYamlContent(yaml.dump(pipeline.definition, { lineWidth: 120, noRefs: true }));
    }
  }, [pipeline]);

  const saveMut = useMutation({
    mutationFn: async () => {
      // Validate YAML syntax before sending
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

  return (
    <div>
      <div style={{ display: 'flex', justifyContent: 'space-between', marginBottom: 16 }}>
        <Space>
          <Button icon={<ArrowLeftOutlined />} onClick={() => navigate(-1)}>
            返回
          </Button>
          <h2 style={{ margin: 0 }}>{isNew ? '新建管道' : `编辑管道: ${pipeline?.name || ''}`}</h2>
        </Space>
        <Button
          type="primary"
          icon={<SaveOutlined />}
          onClick={() => saveMut.mutate()}
          loading={saveMut.isPending}
        >
          保存
        </Button>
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
    </div>
  );
};

export default PipelineEditor;
