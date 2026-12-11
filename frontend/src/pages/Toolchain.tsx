import React, { useEffect } from 'react';
import {
  Alert,
  Button,
  Card,
  Descriptions,
  Form,
  Input,
  Popconfirm,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
} from 'antd';
import { ReloadOutlined, RollbackOutlined, SaveOutlined, ToolOutlined } from '@ant-design/icons';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { getToolchain, resetToolchain, updateToolchain } from '../api/toolchain';
import { useAuth } from '../hooks/useAuth';
import type { ToolchainBaseline } from '../types';

const SOURCE_COLOR: Record<string, string> = {
  db: 'blue',
  nacos: 'cyan',
  default: 'default',
};

const SOURCE_LABEL: Record<string, string> = {
  db: 'DB 热覆写',
  nacos: 'Nacos 基线',
  default: '内置默认',
};

function recordToLines(map?: Record<string, string>): string {
  if (!map) return '';
  return Object.entries(map)
    .map(([k, v]) => `${k}=${v}`)
    .join('\n');
}

function linesToRecord(text?: string): Record<string, string> {
  const out: Record<string, string> = {};
  if (!text) return out;
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const idx = trimmed.indexOf('=');
    if (idx <= 0) continue;
    const k = trimmed.slice(0, idx).trim();
    const v = trimmed.slice(idx + 1).trim();
    if (k && v) out[k] = v;
  }
  return out;
}

const Toolchain: React.FC = () => {
  const queryClient = useQueryClient();
  const { hasGlobalPerm } = useAuth();
  const canManage = hasGlobalPerm('toolchain.manage');
  const [form] = Form.useForm();

  const { data, isLoading, refetch } = useQuery({
    queryKey: ['toolchain'],
    queryFn: getToolchain,
  });

  useEffect(() => {
    if (!data) return;
    form.setFieldsValue({
      build_namespace: data.baseline.build_namespace || data.effective.build_namespace || '',
      image_pull_secret:
        data.baseline.image_pull_secret ?? data.effective.image_pull_secret ?? '',
      git_image: data.baseline.git_image || data.effective.git_image || '',
      kaniko_image: data.baseline.kaniko_image || data.effective.kaniko_image || '',
      helm_image: data.baseline.helm_image || data.effective.helm_image || '',
      default_shell_image:
        data.baseline.default_shell_image || data.effective.default_shell_image || '',
      strict_image_runtime:
        data.baseline.strict_image_runtime ?? data.effective.strict_image_runtime ?? false,
      helm_images_text: recordToLines(data.effective.helm_images),
      mirrors_text: recordToLines(data.baseline.global_registry_mirrors),
      aliases_text: recordToLines(data.baseline.global_image_aliases),
    });
  }, [data, form]);

  const saveMut = useMutation({
    mutationFn: (payload: ToolchainBaseline) => updateToolchain(payload),
    onSuccess: () => {
      message.success('工具链基线已保存并即时生效');
      queryClient.invalidateQueries({ queryKey: ['toolchain'] });
      queryClient.invalidateQueries({ queryKey: ['toolchain-helm-versions'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const resetMut = useMutation({
    mutationFn: resetToolchain,
    onSuccess: () => {
      message.success('已清空 DB 覆写，回退至 Nacos / 内置默认');
      queryClient.invalidateQueries({ queryKey: ['toolchain'] });
      queryClient.invalidateQueries({ queryKey: ['toolchain-helm-versions'] });
    },
    onError: (e: Error) => message.error(e.message),
  });

  const handleSave = async () => {
    const v = await form.validateFields();
    const payload: ToolchainBaseline = {
      build_namespace: v.build_namespace?.trim() || null,
      image_pull_secret: v.image_pull_secret?.trim() ?? '',
      git_image: v.git_image?.trim() || null,
      kaniko_image: v.kaniko_image?.trim() || null,
      helm_image: v.helm_image?.trim() || null,
      default_shell_image: v.default_shell_image?.trim() || null,
      strict_image_runtime: Boolean(v.strict_image_runtime),
      helm_images: linesToRecord(v.helm_images_text),
      global_registry_mirrors: linesToRecord(v.mirrors_text),
      global_image_aliases: linesToRecord(v.aliases_text),
    };
    saveMut.mutate(payload);
  };

  const renderSourceTag = (source?: string) => {
    const key = source || 'default';
    return <Tag color={SOURCE_COLOR[key] || 'default'}>{SOURCE_LABEL[key] || key}</Tag>;
  };

  return (
    <Space direction="vertical" size={16} style={{ width: '100%' }}>
      <Card
        title={
          <Space>
            <ToolOutlined />
            <span>平台构建工具链基线</span>
          </Space>
        }
        extra={
          <Space>
            <Button icon={<ReloadOutlined />} onClick={() => refetch()} loading={isLoading}>
              刷新
            </Button>
            {canManage && (
              <Popconfirm
                title="清空数据库热覆写并回退至 Nacos/内置默认？"
                onConfirm={() => resetMut.mutate()}
              >
                <Button icon={<RollbackOutlined />} loading={resetMut.isPending}>
                  恢复 Nacos 默认
                </Button>
              </Popconfirm>
            )}
            {canManage && (
              <Button
                type="primary"
                icon={<SaveOutlined />}
                loading={saveMut.isPending}
                onClick={handleSave}
              >
                保存基线
              </Button>
            )}
          </Space>
        }
      >
        <Alert
          type="info"
          showIcon
          style={{ marginBottom: 16 }}
          message="热更新优先级：Cluster image_profile > 数据库平台基线 (DB) > Nacos Executor 配置 > 内置默认。保存后下次构建立即生效，无需重启 Server。"
        />

        {data?.updated_by && (
          <Descriptions size="small" column={2} style={{ marginBottom: 16 }}>
            <Descriptions.Item label="最近修改人">{data.updated_by}</Descriptions.Item>
            <Descriptions.Item label="更新时间">
              {data.updated_at ? new Date(data.updated_at).toLocaleString() : '-'}
            </Descriptions.Item>
          </Descriptions>
        )}

        <Form form={form} layout="vertical" disabled={!canManage}>
          <Form.Item
            name="build_namespace"
            label={
              <Space>
                <span>K8s 构建命名空间</span>
                {renderSourceTag(data?.sources.build_namespace)}
              </Space>
            }
            extra={`Nacos 默认: ${data?.nacos_defaults.build_namespace || '-'}`}
          >
            <Input placeholder="sunmao-builds" />
          </Form.Item>

          <Form.Item
            name="image_pull_secret"
            label={
              <Space>
                <span>全局私有基础镜像 Pull Secret</span>
                {renderSourceTag(data?.sources.image_pull_secret)}
              </Space>
            }
            extra={`Nacos 默认: ${data?.nacos_defaults.image_pull_secret || '（空）'}`}
          >
            <Input placeholder="留空表示不挂载" />
          </Form.Item>

          <Form.Item
            name="git_image"
            label={
              <Space>
                <span>Git Clone Init 镜像</span>
                {renderSourceTag(data?.sources.git_image)}
              </Space>
            }
            extra={`Nacos 默认: ${data?.nacos_defaults.git_image || '-'}`}
          >
            <Input placeholder="alpine/git:2.47.2" />
          </Form.Item>

          <Form.Item
            name="kaniko_image"
            label={
              <Space>
                <span>Kaniko 构建镜像</span>
                {renderSourceTag(data?.sources.kaniko_image)}
              </Space>
            }
            extra={`Nacos 默认: ${data?.nacos_defaults.kaniko_image || '-'}`}
          >
            <Input placeholder="gcr.io/kaniko-project/executor:v1.23.2" />
          </Form.Item>

          <Form.Item
            name="helm_image"
            label={
              <Space>
                <span>默认 Helm 执行镜像</span>
                {renderSourceTag(data?.sources.helm_image)}
              </Space>
            }
            extra={`Nacos 默认: ${data?.nacos_defaults.helm_image || '-'}`}
          >
            <Input placeholder="alpine/helm:3.16.3" />
          </Form.Item>

          <Form.Item
            name="default_shell_image"
            label={
              <Space>
                <span>默认 Shell 执行镜像</span>
                {renderSourceTag(data?.sources.default_shell_image)}
              </Space>
            }
            extra={`Nacos 默认: ${data?.nacos_defaults.default_shell_image || '-'}`}
          >
            <Input placeholder="alpine:3.19" />
          </Form.Item>

          <Form.Item
            name="strict_image_runtime"
            valuePropName="checked"
            label={
              <Space>
                <span>Strict Image Runtime（Host 档严格拦截显式 shell.image）</span>
                {renderSourceTag(data?.sources.strict_image_runtime)}
              </Space>
            }
          >
            <Switch />
          </Form.Item>

          <Form.Item
            name="helm_images_text"
            label="多版本 Helm 镜像映射（每行 key=image）"
            extra="例如：3.14=registry.example.com/alpine/helm:3.14.4"
          >
            <Input.TextArea rows={4} placeholder="3.14=alpine/helm:3.14.4" />
          </Form.Item>

          <Form.Item
            name="mirrors_text"
            label="全局镜像加速/Mirror 代理规则（每行 source_host=mirror_prefix）"
            extra="例如：docker.io=harbor.corp/dockerhub-cache"
          >
            <Input.TextArea rows={3} placeholder="docker.io=harbor.corp/dockerhub-cache" />
          </Form.Item>

          <Form.Item
            name="aliases_text"
            label="全局镜像别名覆写（每行 origin=target）"
            extra="例如：alpine:3.19=harbor.corp/library/alpine:3.19"
          >
            <Input.TextArea rows={3} placeholder="alpine:3.19=harbor.corp/library/alpine:3.19" />
          </Form.Item>
        </Form>

        <Typography.Title level={5} style={{ marginTop: 16 }}>
          当前生效 Helm 多版本候选（供 Pipeline 步骤下拉选择）
        </Typography.Title>
        <Table
          size="small"
          pagination={false}
          rowKey="version"
          dataSource={data?.helm_version_options || []}
          columns={[
            { title: '版本号', dataIndex: 'version', key: 'version', width: 120 },
            { title: '执行镜像', dataIndex: 'image', key: 'image' },
            {
              title: '来源',
              dataIndex: 'source',
              key: 'source',
              width: 120,
              render: (s: string) => renderSourceTag(s),
            },
          ]}
        />
      </Card>
    </Space>
  );
};

export default Toolchain;
