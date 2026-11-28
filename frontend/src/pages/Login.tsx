import React, { useState } from 'react';
import { useNavigate, useLocation } from 'react-router-dom';
import { Form, Input, Button, Card, message, Typography } from 'antd';
import { UserOutlined, LockOutlined, RocketOutlined } from '@ant-design/icons';
import client from '../api/client';
import { useAuthContext } from '../contexts/AuthContext';
import { palette, tokens } from '../theme';

interface LoginForm {
  username: string;
  password: string;
}

const Login: React.FC = () => {
  const navigate = useNavigate();
  const location = useLocation();
  const { setSession } = useAuthContext();
  const [loading, setLoading] = useState(false);

  // 登录后回到原始页面
  const from = (location.state as { from?: string })?.from || '/';

  const onFinish = async (values: LoginForm) => {
    setLoading(true);
    try {
      const { data } = await client.post('/auth/login', values);
      setSession(data.token, data.username);
      message.success('登录成功');
      navigate(from, { replace: true });
    } catch (e: unknown) {
      const err = e as Error;
      message.error(err.message || '登录失败');
    } finally {
      setLoading(false);
    }
  };

  return (
    <div
      style={{
        display: 'flex',
        justifyContent: 'center',
        alignItems: 'center',
        minHeight: '100vh',
      }}
    >
      <Card
        style={{
          width: 400,
          background: palette.glassBgStrong,
          backdropFilter: tokens.blurStrong,
          WebkitBackdropFilter: tokens.blurStrong,
          border: `1px solid ${palette.glassBorder}`,
          boxShadow: tokens.shadowLg,
          borderRadius: tokens.radiusLg,
        }}
      >
        <div style={{ textAlign: 'center', marginBottom: tokens.space.lg }}>
          <div
            style={{
              width: 52,
              height: 52,
              margin: '0 auto 12px',
              borderRadius: tokens.radius,
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              background: palette.primary,
              color: '#fff',
              fontSize: 26,
            }}
          >
            <RocketOutlined />
          </div>
          <h2 className="sm-page-title" style={{ marginBottom: 4 }}>
            <span className="sm-brand">SunMao</span> CI/CD
          </h2>
          <Typography.Text type="secondary">
            构建管理平台
          </Typography.Text>
        </div>
        <Form name="login" onFinish={onFinish} size="large">
          <Form.Item
            name="username"
            rules={[{ required: true, message: '请输入用户名' }]}
          >
            <Input prefix={<UserOutlined />} placeholder="用户名" />
          </Form.Item>
          <Form.Item
            name="password"
            rules={[{ required: true, message: '请输入密码' }]}
          >
            <Input.Password prefix={<LockOutlined />} placeholder="密码" />
          </Form.Item>
          <Form.Item>
            <Button type="primary" htmlType="submit" loading={loading} block>
              登录
            </Button>
          </Form.Item>
        </Form>
      </Card>
    </div>
  );
};

export default Login;
