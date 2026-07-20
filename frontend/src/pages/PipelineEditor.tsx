import React, { useState, useEffect } from 'react';
import { useParams, useNavigate } from 'react-router-dom';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Button, Input, Space, message, Card } from 'antd';
import { SaveOutlined, ArrowLeftOutlined } from '@ant-design/icons';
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
  const [yaml, setYaml] = useState(DEFAULT_YAML);

  const { data: pipeline } = useQuery({
    queryKey: ['pipeline', pipelineId],
    queryFn: () => getPipeline(pipelineId!),
    enabled: !isNew && !!pipelineId,
  });

  useEffect(() => {
    if (pipeline) {
      setName(pipeline.name);
      // Convert definition JSON back to YAML-like display
      setYaml(JSON.stringify(pipeline.definition, null, 2));
    }
  }, [pipeline]);

  const saveMut = useMutation({
    mutationFn: async () => {
      let definition: unknown;
      try {
        definition = JSON.parse(yaml);
      } catch {
        throw new Error('定义格式错误：请输入有效的 JSON（后续支持 YAML）');
      }
      if (isNew) {
        return createPipeline(projectId!, { name, definition });
      }
      return updatePipeline(pipelineId!, { name, definition });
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

      <Card title="Pipeline 定义 (JSON)" size="small">
        <YamlEditor value={yaml} onChange={setYaml} height={500} />
      </Card>
    </div>
  );
};

export default PipelineEditor;
