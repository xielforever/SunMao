import React, { useEffect, useState } from 'react';
import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Modal, Form, Input, Select, Button, message } from 'antd';
import { ApiOutlined } from '@ant-design/icons';
import { createProject, updateProject } from '../api/projects';
import { getCredentials, testCredential } from '../api/credentials';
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

  const { data: creds } = useQuery({
    queryKey: ['credentials-git'],
    queryFn: () => getCredentials(1, 100, { capability: 'git_clone' }),
    enabled: open,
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
      updateMut.mutate({ id: project.id, payload: values });
    } else {
      createMut.mutate(values);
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
        <Form.Item name="repo_url" label="仓库地址" rules={[{ required: true }]}>
          <Input placeholder="https://github.com/owner/repo.git、https://gitee.com/owner/repo.git 或 GitLab 仓库地址" />
        </Form.Item>
        <Form.Item name="default_branch" label="默认分支" initialValue="master">
          <Input />
        </Form.Item>
        <Form.Item name="credential_id" label="关联凭证">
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
