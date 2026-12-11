import React, { useEffect, useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Modal, Form, Input, Select, Button, Switch, Space, message } from 'antd';
import { ApiOutlined } from '@ant-design/icons';
import { createProject, updateProject } from '../api/projects';
import { getCredentials, testCredential } from '../api/credentials';
import { getGitProviderBranches, getGitProviderRepos, getGitProviders } from '../api/gitProviders';
import type { Project } from '../types';

interface Props {
  open: boolean;
  project?: Project | null;
  onClose: () => void;
}

/** 新建 / 编辑项目弹窗（ProjectList 与 PipelineDetail 共用） */
const ProjectFormModal: React.FC<Props> = ({ open, project, onClose }) => {
  const queryClient = useQueryClient();
  const [form] = Form.useForm();
  const [testingConnection, setTestingConnection] = useState(false);
  const [repoSearch, setRepoSearch] = useState('');

  const selectedProviderId = Form.useWatch('git_provider_id', form) as string | undefined;
  const selectedRepoFullName = Form.useWatch('repo_full_name', form) as string | undefined;

  const { data: creds } = useQuery({
    queryKey: ['credentials-git'],
    queryFn: () => getCredentials(1, 100, { capability: 'git_clone' }),
    enabled: open,
  });

  const { data: gitProviders } = useQuery({
    queryKey: ['git-providers-all'],
    queryFn: () => getGitProviders(),
    enabled: open,
    retry: false,
  });

  const { data: providerRepos, isFetching: loadingRepos } = useQuery({
    queryKey: ['git-provider-repos', selectedProviderId, repoSearch],
    queryFn: () => getGitProviderRepos(selectedProviderId!, repoSearch.trim() || undefined),
    enabled: open && !!selectedProviderId,
    retry: false,
  });

  const { data: providerBranches } = useQuery({
    queryKey: ['git-provider-branches', selectedProviderId, selectedRepoFullName],
    queryFn: () => getGitProviderBranches(selectedProviderId!, selectedRepoFullName!),
    enabled: open && !!selectedProviderId && !!selectedRepoFullName,
    retry: false,
  });

  useEffect(() => {
    if (!open) return;
    if (project) {
      form.setFieldsValue({
        name: project.name,
        description: project.description,
        repo_url: project.repo_url,
        default_branch: project.default_branch,
        credential_id: project.credential_id || undefined,
        git_provider_id: project.git_provider_id || undefined,
        repo_full_name: project.repo_full_name || undefined,
        clear_webhook_secret: false,
      });
    } else {
      form.resetFields();
    }
  }, [open, project, form]);

  const createMut = useMutation({
    mutationFn: createProject,
    onSuccess: () => {
      message.success('项目创建成功');
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      form.resetFields();
      onClose();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const updateMut = useMutation({
    mutationFn: ({ id, payload }: { id: string; payload: Parameters<typeof updateProject>[1] }) =>
      updateProject(id, payload),
    onSuccess: (_data, vars) => {
      message.success('项目已更新');
      queryClient.invalidateQueries({ queryKey: ['projects'] });
      queryClient.invalidateQueries({ queryKey: ['project', vars.id] });
      form.resetFields();
      onClose();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const handleSubmit = async () => {
    const values = await form.validateFields();
    if (project) {
      updateMut.mutate({
        id: project.id,
        payload: {
          name: values.name,
          description: values.description,
          repo_url: values.repo_url,
          default_branch: values.default_branch,
          credential_id: values.credential_id || null,
          clear_credential: !values.credential_id && !!project.credential_id,
          git_provider_id: values.git_provider_id || null,
          clear_git_provider: !values.git_provider_id && !!project.git_provider_id,
          repo_full_name: values.repo_full_name || null,
          webhook_secret: values.webhook_secret || undefined,
          clear_webhook_secret: Boolean(values.clear_webhook_secret),
        },
      });
    } else {
      createMut.mutate({
        name: values.name,
        description: values.description,
        repo_url: values.repo_url,
        default_branch: values.default_branch,
        credential_id: values.credential_id || null,
        git_provider_id: values.git_provider_id || null,
        repo_full_name: values.repo_full_name || null,
        webhook_secret: values.webhook_secret || undefined,
      });
    }
  };

  return (
    <Modal
      title={project ? '编辑项目' : '新建项目'}
      open={open}
      onCancel={() => {
        form.resetFields();
        onClose();
      }}
      onOk={handleSubmit}
      confirmLoading={createMut.isPending || updateMut.isPending}
    >
      <Form form={form} layout="vertical">
        <Form.Item name="name" label="项目名称" rules={[{ required: true }]}>
          <Input placeholder="my-project" />
        </Form.Item>

        <Form.Item name="git_provider_id" label="关联代码托管源（可选）">
          <Select
            allowClear
            placeholder="选择已登记的 GitLab / GitHub / Gitee 实例"
            options={(gitProviders || []).map((gp) => ({
              value: gp.id,
              label: `${gp.name} (${gp.provider} · ${gp.base_url})`,
            }))}
            onChange={() => {
              form.setFieldValue('repo_full_name', undefined);
            }}
          />
        </Form.Item>

        {selectedProviderId && (
          <Form.Item name="repo_full_name" label="从托管源检索仓库（选中自动填充地址与默认分支）">
            <Select
              allowClear
              showSearch
              loading={loadingRepos}
              filterOption={false}
              onSearch={setRepoSearch}
              placeholder="输入关键字搜索远程仓库（owner/repo）"
              options={(providerRepos || []).map((r) => ({
                value: r.full_name,
                label: `${r.full_name} (${r.default_branch})`,
              }))}
              onSelect={(fullName: string) => {
                const hit = (providerRepos || []).find((r) => r.full_name === fullName);
                if (hit) {
                  form.setFieldValue('repo_url', hit.clone_url);
                  if (hit.default_branch) {
                    form.setFieldValue('default_branch', hit.default_branch);
                  }
                }
              }}
            />
          </Form.Item>
        )}

        <Form.Item name="repo_url" label="仓库地址" rules={[{ required: true }]}>
          <Input placeholder="https://github.com/owner/repo.git、https://gitee.com/owner/repo.git 或 GitLab 仓库地址" />
        </Form.Item>

        <Form.Item name="default_branch" label="默认分支" initialValue="master">
          {providerBranches && providerBranches.length > 0 ? (
            <Select
              showSearch
              options={providerBranches.map((b) => ({ value: b.name, label: b.name }))}
            />
          ) : (
            <Input />
          )}
        </Form.Item>

        <Form.Item name="credential_id" label="关联克隆凭证（留空则优先继承代码托管源凭证）">
          <Select
            allowClear
            placeholder="选择关联的 Git 凭证（可选）"
            options={(creds?.items ?? []).map((c) => {
              const typeName = c.type_label || c.cred_type;
              return {
                value: c.id,
                label: c.account_url ? `${c.name} (${typeName}) - ${c.account_url}` : `${c.name} (${typeName})`,
              };
            })}
          />
        </Form.Item>

        <Form.Item
          name="webhook_secret"
          label="项目级独立 Webhook 密钥（可选）"
          extra={project?.has_webhook_secret ? '已配置独立密钥；优先级：项目 > 代码源 > Nacos' : undefined}
        >
          <Input.Password placeholder="留空则继承所选代码托管源或 Nacos 全局密钥" />
        </Form.Item>
        {project?.has_webhook_secret && (
          <Form.Item name="clear_webhook_secret" valuePropName="checked">
            <Space>
              <Switch />
              <span>清除项目级 Webhook 密钥</span>
            </Space>
          </Form.Item>
        )}

        <Button
          icon={<ApiOutlined />}
          loading={testingConnection}
          style={{ marginBottom: 16 }}
          onClick={async () => {
            const repoUrl = form.getFieldValue('repo_url');
            const credentialId = form.getFieldValue('credential_id');
            if (!repoUrl || !String(repoUrl).trim()) {
              message.error('请填写仓库地址');
              return;
            }
            if (!credentialId) {
              message.error('请选择 Git 访问令牌凭证');
              return;
            }
            setTestingConnection(true);
            try {
              const result = await testCredential(credentialId, {
                repo_url: String(repoUrl).trim(),
              });
              if (result.ok) message.success(result.message);
              else message.error(result.message);
            } catch (e: unknown) {
              message.error(e instanceof Error ? e.message : '连接测试失败');
            } finally {
              setTestingConnection(false);
            }
          }}
        >
          测试连接
        </Button>
        <Form.Item name="description" label="描述">
          <Input.TextArea rows={2} />
        </Form.Item>
      </Form>
    </Modal>
  );
};

export default ProjectFormModal;
