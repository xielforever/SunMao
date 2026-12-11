import React from 'react';
import { useSearchParams } from 'react-router-dom';
import { useMutation } from '@tanstack/react-query';
import {
  Avatar,
  Button,
  Card,
  Descriptions,
  Form,
  Input,
  Space,
  Tabs,
  Tag,
  Typography,
  message,
} from 'antd';
import {
  KeyOutlined,
  SafetyCertificateOutlined,
  UserOutlined,
} from '@ant-design/icons';
import { changePassword } from '../api/users';
import { useAuth } from '../hooks/useAuth';
import ApiTokensPanel from '../components/ApiTokensPanel';
import { palette, tintStyle, tokens } from '../theme';

const permLabels: Record<string, string> = {
  'overall.read': '平台基础访问',
  'user.manage': '用户与权限管理',
  'audit.read': '审计日志查看',
  'project.create': '创建项目',
  'project.read_all': '查看全部项目',
  'project.manage_all': '管理全部项目',
  'credential.read': '查看全局凭据',
  'credential.manage': '管理全局凭据',
  'cluster.read': '查看容器集群',
  'cluster.manage': '管理容器集群',
  'host.read': '查看主机与主机组',
  'host.manage': '管理主机与主机组',
  'registry.read': '查看制品与镜像仓库',
  'registry.manage': '管理制品与镜像仓库',
  'git_provider.read': '查看代码托管源',
  'git_provider.manage': '管理代码托管源',
  'toolchain.read': '查看工具链基线',
  'toolchain.manage': '管理工具链基线',
  'template.read': '查看流水线模板',
  'template.manage': '管理流水线模板',
};

const VALID_TABS = new Set(['profile', 'security', 'tokens']);

const Account: React.FC = () => {
  const [searchParams, setSearchParams] = useSearchParams();
  const rawTab = searchParams.get('tab') || 'profile';
  const activeTab = VALID_TABS.has(rawTab) ? rawTab : 'profile';
  const { username, displayName, isAdmin, globalPermissions, currentUser, setSession } = useAuth();
  const [pwdForm] = Form.useForm();

  const pwdMut = useMutation({
    mutationFn: changePassword,
    onSuccess: (res) => {
      setSession(res.token, res.username);
      message.success('密码修改成功');
      pwdForm.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  const switchTab = (key: string) => {
    setSearchParams(key === 'profile' ? {} : { tab: key });
  };

  return (
    <div>
      <div style={{ marginBottom: tokens.space.md }}>
        <h2 className="sm-page-title" style={{ margin: 0 }}>
          个人中心
        </h2>
        <Typography.Text type="secondary" style={{ fontSize: 13 }}>
          查看账号角色与全局权限、修改登录密码及管理个人访问令牌（PAT）
        </Typography.Text>
      </div>

      <Tabs
        activeKey={activeTab}
        onChange={switchTab}
        items={[
          {
            key: 'profile',
            label: (
              <Space size={6}>
                <UserOutlined />
                <span>个人资料与权限</span>
              </Space>
            ),
            children: (
              <Space direction="vertical" size="middle" style={{ width: '100%' }}>
                <Card className="sm-glass" size="small">
                  <Space size={16} align="center" wrap style={{ marginBottom: 16 }}>
                    <Avatar
                      size={52}
                      icon={<UserOutlined />}
                      style={{ background: palette.primary, flex: 'none' }}
                    />
                    <div>
                      <Space size={8} align="center">
                        <Typography.Title level={4} style={{ margin: 0 }}>
                          {displayName || username || '当前用户'}
                        </Typography.Title>
                        <Tag bordered={false} style={tintStyle(isAdmin ? 'purple' : 'blue')}>
                          {isAdmin ? '系统管理员' : '普通用户'}
                        </Tag>
                      </Space>
                      <div style={{ color: palette.textSecondary, fontSize: 13, marginTop: 2 }}>
                        用户名：<span className="sm-mono">{username || '-'}</span>
                      </div>
                    </div>
                  </Space>

                  <Descriptions column={{ xs: 1, sm: 2 }} size="small" bordered>
                    <Descriptions.Item label="显示名称">{displayName || '-'}</Descriptions.Item>
                    <Descriptions.Item label="登录账号">
                      <span className="sm-mono">{username || '-'}</span>
                    </Descriptions.Item>
                    <Descriptions.Item label="邮箱">{currentUser?.email || '未设置'}</Descriptions.Item>
                    <Descriptions.Item label="身份角色">
                      {isAdmin ? '系统管理员（拥有全部平台管理权限）' : '普通用户（按全局及项目权限矩阵授权）'}
                    </Descriptions.Item>
                  </Descriptions>

                  <Space style={{ marginTop: 16 }} wrap>
                    <Button icon={<KeyOutlined />} onClick={() => switchTab('security')}>
                      修改密码
                    </Button>
                    <Button icon={<SafetyCertificateOutlined />} onClick={() => switchTab('tokens')}>
                      管理个人访问令牌 (PAT)
                    </Button>
                  </Space>
                </Card>

                <Card className="sm-glass" size="small" title="已授予的全局权限">
                  {globalPermissions.length > 0 ? (
                    <Space size={[8, 8]} wrap>
                      {globalPermissions.map((perm) => (
                        <Tag key={perm} bordered={false} style={tintStyle('teal')}>
                          {permLabels[perm] ? `${permLabels[perm]} (${perm})` : perm}
                        </Tag>
                      ))}
                    </Space>
                  ) : (
                    <Typography.Text type="secondary">
                      暂无额外全局权限，具体项目访问权限由各项目的权限矩阵控制。
                    </Typography.Text>
                  )}
                </Card>
              </Space>
            ),
          },
          {
            key: 'security',
            label: (
              <Space size={6}>
                <KeyOutlined />
                <span>安全与密码</span>
              </Space>
            ),
            children: (
              <Card className="sm-glass" size="small" title="修改登录密码" style={{ maxWidth: 520 }}>
                <Form
                  form={pwdForm}
                  layout="vertical"
                  onFinish={(v: { old_password: string; new_password: string }) => {
                    pwdMut.mutate({
                      old_password: v.old_password,
                      new_password: v.new_password,
                    });
                  }}
                >
                  <Form.Item
                    name="old_password"
                    label="当前密码"
                    rules={[{ required: true, message: '请输入当前密码' }]}
                  >
                    <Input.Password autoComplete="current-password" />
                  </Form.Item>
                  <Form.Item
                    name="new_password"
                    label="新密码"
                    rules={[
                      { required: true, message: '请输入新密码' },
                      { min: 6, message: '密码至少 6 位' },
                    ]}
                  >
                    <Input.Password placeholder="至少 6 位字符" autoComplete="new-password" />
                  </Form.Item>
                  <Form.Item
                    name="confirm_password"
                    label="确认新密码"
                    dependencies={['new_password']}
                    rules={[
                      { required: true, message: '请再次输入新密码' },
                      ({ getFieldValue }) => ({
                        validator(_, value) {
                          if (!value || getFieldValue('new_password') === value) {
                            return Promise.resolve();
                          }
                          return Promise.reject(new Error('两次输入的密码不一致'));
                        },
                      }),
                    ]}
                  >
                    <Input.Password autoComplete="new-password" />
                  </Form.Item>
                  <Form.Item style={{ marginBottom: 0 }}>
                    <Button type="primary" htmlType="submit" loading={pwdMut.isPending}>
                      保存新密码
                    </Button>
                  </Form.Item>
                </Form>
              </Card>
            ),
          },
          {
            key: 'tokens',
            label: (
              <Space size={6}>
                <SafetyCertificateOutlined />
                <span>个人访问令牌 (PAT)</span>
              </Space>
            ),
            children: <ApiTokensPanel />,
          },
        ]}
      />
    </div>
  );
};

export default Account;
