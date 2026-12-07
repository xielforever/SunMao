import React from 'react';
import {
  Layout as AntLayout,
  Menu,
  Badge,
  Dropdown,
  Breadcrumb,
  Avatar,
  Space,
  Grid,
  Drawer,
  Button,
  Modal,
  Form,
  Input,
  message,
} from 'antd';
import {
  ProjectOutlined,
  SettingOutlined,
  RocketOutlined,
  BookOutlined,
  DashboardOutlined,
  CheckCircleOutlined,
  FileTextOutlined,
  AuditOutlined,
  UserOutlined,
  LogoutOutlined,
  MenuOutlined,
  ClusterOutlined,
  TeamOutlined,
  KeyOutlined,
  SafetyCertificateOutlined,
} from '@ant-design/icons';
import { useNavigate, useLocation, Outlet, Link } from 'react-router-dom';
import { useMutation, useQuery } from '@tanstack/react-query';
import { useAuth } from '../hooks/useAuth';
import { changePassword } from '../api/users';
import { getApprovals } from '../api/approvals';
import { useProject, usePipeline, useBuild } from '../hooks/useResource';
import { palette, tokens } from '../theme';

const { Header, Sider, Content } = AntLayout;

// 磨砂玻璃基础样式
const glass: React.CSSProperties = {
  background: palette.glassBg,
  backdropFilter: tokens.blur,
  WebkitBackdropFilter: tokens.blur,
  border: `1px solid ${palette.glassBorder}`,
};

/** 路径段 → 显示名映射，用于面包屑 */
const segmentLabels: Record<string, string> = {
  projects: '项目',
  pipelines: '管道',
  builds: '构建',
  new: '新建',
  edit: '编辑',
  settings: '凭证管理',
  environments: '执行环境',
  users: '用户管理',
  audit: '审计日志',
  approvals: '审批中心',
  templates: '模板',
  help: '语法帮助',
};

const AppLayout: React.FC = () => {
  const navigate = useNavigate();
  const location = useLocation();
  const { username, displayName, isAuthenticated, isAdmin, hasGlobalPerm, setSession, logout } = useAuth();
  const screens = Grid.useBreakpoint();
  const isMobile = screens.lg === false;
  const [navOpen, setNavOpen] = React.useState(false);
  const [pwdOpen, setPwdOpen] = React.useState(false);
  const [pwdForm] = Form.useForm();

  // 审批中心 Badge 计数（30s 轮询）
  const { data: approvalsData } = useQuery({
    queryKey: ['approvals-count'],
    queryFn: getApprovals,
    enabled: isAuthenticated,
    refetchInterval: 30_000,
  });
  const waitingCount = approvalsData?.length ?? 0;

  const pwdMut = useMutation({
    mutationFn: changePassword,
    onSuccess: (res) => {
      setSession(res.token, res.username);
      message.success('密码修改成功');
      setPwdOpen(false);
      pwdForm.resetFields();
    },
    onError: (e: Error) => message.error(e.message),
  });

  // 路径参数解析（避免把 /projects/:id/pipelines/new 中的 new 当作 pipelineId）
  const pathMatch = location.pathname.match(/^\/projects\/([^/]+)/);
  const pathProjectId = pathMatch?.[1];
  const pipelinePathMatch = location.pathname.match(/^\/pipelines\/([^/]+)/);
  const pipelineId = pipelinePathMatch && pipelinePathMatch[1] !== 'new' ? pipelinePathMatch[1] : undefined;
  const buildPathMatch = location.pathname.match(/^\/builds\/([^/]+)/);
  const buildId = buildPathMatch?.[1];

  // 无条件按固定顺序查询关联资源以还原完整面包屑上下文
  const { data: build } = useBuild(buildId);
  const { data: pipeline } = usePipeline(pipelineId ?? build?.pipeline_id);
  const { data: project } = useProject(pathProjectId ?? pipeline?.project_id);

  // 面包屑：先按路径段兜底解析，再在资源就绪后替换为名称链路
  const pathSegments = location.pathname.split('/').filter(Boolean);
  const breadcrumbItems: { title: React.ReactNode }[] = [
    { title: <Link to="/">首页</Link> },
    ...pathSegments.map((seg, i) => {
      const pathTo = '/' + pathSegments.slice(0, i + 1).join('/');
      const isLast = i === pathSegments.length - 1;
      if (isLast && seg.length === 36 && seg.includes('-')) {
        return { title: <span className="sm-mono">{seg.slice(0, 8)}</span> };
      }
      const label = segmentLabels[seg] || seg;
      return { title: isLast ? label : <Link to={pathTo}>{label}</Link> };
    }),
  ];

  if (project && pipeline) {
    breadcrumbItems.length = 0;
    breadcrumbItems.push({ title: <Link to="/">首页</Link> });
    breadcrumbItems.push({ title: <Link to="/projects">项目</Link> });
    breadcrumbItems.push({ title: <Link to={`/projects/${project.id}`}>{project.name}</Link> });

    const isPipelineEdit = location.pathname.startsWith('/pipelines/') && location.pathname.endsWith('/edit');
    const isPipelineBuilds = location.pathname.startsWith('/pipelines/') && location.pathname.endsWith('/builds');
    const isBuildDetail = !!buildId;

    if (isPipelineEdit) {
      breadcrumbItems.push({ title: <Link to={`/pipelines/${pipeline.id}/builds`}>{pipeline.name}</Link> });
      breadcrumbItems.push({ title: '编辑' });
    } else if (isPipelineBuilds) {
      breadcrumbItems.push({ title: pipeline.name });
      breadcrumbItems.push({ title: '构建历史' });
    } else if (isBuildDetail && build) {
      breadcrumbItems.push({ title: <Link to={`/pipelines/${pipeline.id}/builds`}>{pipeline.name}</Link> });
      breadcrumbItems.push({ title: <span className="sm-mono">#{build.number}</span> });
    } else {
      breadcrumbItems.push({ title: pipeline.name });
    }
  } else if (project) {
    breadcrumbItems.length = 0;
    breadcrumbItems.push({ title: <Link to="/">首页</Link> });
    breadcrumbItems.push({ title: <Link to="/projects">项目</Link> });
    if (location.pathname.includes('/new')) {
      breadcrumbItems.push({ title: <Link to={`/projects/${project.id}`}>{project.name}</Link> });
      breadcrumbItems.push({ title: '新建管道' });
    } else {
      breadcrumbItems.push({ title: project.name });
    }
  }

  const getSelectedKey = () => {
    const p = location.pathname;
    if (p.startsWith('/projects') || p.startsWith('/pipelines') || p.startsWith('/builds')) return '/projects';
    if (p.startsWith('/approvals')) return '/approvals';
    if (p.startsWith('/templates')) return '/templates';
    if (p.startsWith('/settings')) return '/settings';
    if (p.startsWith('/environments')) return '/environments';
    if (p.startsWith('/users')) return '/users';
    if (p.startsWith('/audit')) return '/audit';
    if (p.startsWith('/help')) return '/help/pipeline';
    return '/';
  };

  // 按权限构建侧栏独立菜单
  const menuItems = [
    { key: '/', icon: <DashboardOutlined />, label: '仪表盘' },
    { key: '/projects', icon: <ProjectOutlined />, label: '项目' },
    {
      key: '/approvals',
      icon: <CheckCircleOutlined />,
      label: (
        <Space>
          <span>审批中心</span>
          {waitingCount > 0 && <Badge count={waitingCount} size="small" />}
        </Space>
      ),
    },
    ...(hasGlobalPerm('template.read')
      ? [{ key: '/templates', icon: <FileTextOutlined />, label: '模板' }]
      : []),
    ...(hasGlobalPerm('credential.read')
      ? [{ key: '/settings', icon: <SettingOutlined />, label: '凭证管理' }]
      : []),
    ...(hasGlobalPerm('environment.read')
      ? [{ key: '/environments', icon: <ClusterOutlined />, label: '执行环境' }]
      : []),
    ...(isAdmin || hasGlobalPerm('user.manage')
      ? [{ key: '/users', icon: <TeamOutlined />, label: '用户管理' }]
      : []),
    ...(isAdmin || hasGlobalPerm('audit.read')
      ? [{ key: '/audit', icon: <AuditOutlined />, label: '审计日志' }]
      : []),
    { key: '/help/pipeline', icon: <BookOutlined />, label: '语法帮助' },
  ];

  // 用户下拉菜单
  const userMenuItems = [
    {
      key: 'user',
      label: (
        <span style={{ color: palette.textSecondary }}>
          {displayName || username || '未登录'} {isAdmin ? '(管理员)' : ''}
        </span>
      ),
      disabled: true,
    },
    { type: 'divider' as const },
    {
      key: 'change-password',
      icon: <KeyOutlined />,
      label: '修改密码',
      onClick: () => {
        pwdForm.resetFields();
        setPwdOpen(true);
      },
    },
    {
      key: 'api-tokens',
      icon: <SafetyCertificateOutlined />,
      label: '个人访问令牌 (PAT)',
      onClick: () => navigate('/settings?tab=tokens'),
    },
    {
      key: 'logout',
      icon: <LogoutOutlined />,
      label: '退出登录',
      onClick: () => logout(),
    },
  ];

  const renderNavContent = (onAfterClick?: () => void) => (
    <>
      <div
        style={{
          height: 60,
          display: 'flex',
          alignItems: 'center',
          padding: '0 22px',
          color: palette.textBase,
        }}
      >
        <RocketOutlined style={{ marginRight: 10, color: palette.primary }} />
        <span className="sm-brand" style={{ fontSize: 20 }}>
          SunMao
        </span>
      </div>
      <div
        style={{
          padding: '0 22px 14px',
          color: palette.textTertiary,
          fontSize: 12,
        }}
      >
        持续集成 / 持续交付
      </div>
      <div style={{ overflowY: 'auto', maxHeight: 'calc(100vh - 125px)' }}>
        <Menu
          mode="inline"
          selectedKeys={[getSelectedKey()]}
          items={menuItems}
          onClick={({ key }) => {
            navigate(key);
            onAfterClick?.();
          }}
          style={{ borderInlineEnd: 'none', background: 'transparent' }}
        />
      </div>
    </>
  );

  const outerSpace = isMobile ? tokens.space.sm : tokens.space.md;

  return (
    <AntLayout
      style={{
        minHeight: '100vh',
        padding: outerSpace,
        gap: outerSpace,
      }}
    >
      {!isMobile && (
        <Sider
          width={230}
          style={{
            ...glass,
            borderRadius: tokens.radiusLg,
            boxShadow: tokens.shadowSm,
            overflow: 'hidden',
          }}
        >
          {renderNavContent()}
        </Sider>
      )}
      {isMobile && (
        <Drawer
          placement="left"
          open={navOpen}
          onClose={() => setNavOpen(false)}
          width={240}
          closable={false}
          styles={{ body: { padding: 0 } }}
        >
          {renderNavContent(() => setNavOpen(false))}
        </Drawer>
      )}
      <AntLayout style={{ gap: outerSpace, background: 'transparent', minWidth: 0 }}>
        <Header
          style={{
            ...glass,
            borderRadius: tokens.radiusLg,
            boxShadow: tokens.shadowSm,
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: tokens.space.sm,
            padding: isMobile ? '0 12px' : '0 22px',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: tokens.space.xs, minWidth: 0, flex: 1 }}>
            {isMobile && (
              <Button
                type="text"
                icon={<MenuOutlined />}
                aria-label="打开导航"
                onClick={() => setNavOpen(true)}
                style={{ flex: 'none' }}
              />
            )}
            <Breadcrumb
              items={breadcrumbItems}
              style={{
                fontSize: 14,
                color: palette.textBase,
                maxWidth: isMobile ? '100%' : '70%',
                overflow: 'hidden',
                whiteSpace: 'nowrap',
                textOverflow: 'ellipsis',
              }}
            />
          </div>
          <Dropdown menu={{ items: userMenuItems }} placement="bottomRight">
            <Button
              type="text"
              style={{
                color: palette.textSecondary,
                padding: '4px 8px',
                height: 'auto',
                display: 'inline-flex',
                alignItems: 'center',
                flex: 'none',
              }}
            >
              <Space size={6}>
                <Avatar size="small" icon={<UserOutlined />} style={{ background: palette.primary }} />
                <span style={{ fontSize: 13 }}>{displayName || username || '未登录'}</span>
              </Space>
            </Button>
          </Dropdown>
        </Header>
        <Content
          style={{
            ...glass,
            background: palette.glassBgStrong,
            padding: isMobile ? tokens.space.md : tokens.space.lg,
            borderRadius: tokens.radiusLg,
            boxShadow: tokens.shadowSm,
            overflow: 'auto',
          }}
        >
          <Outlet />
        </Content>
      </AntLayout>

      <Modal
        title="修改个人密码"
        open={pwdOpen}
        onCancel={() => {
          setPwdOpen(false);
          pwdForm.resetFields();
        }}
        onOk={async () => {
          const v = await pwdForm.validateFields();
          pwdMut.mutate({ old_password: v.old_password, new_password: v.new_password });
        }}
        confirmLoading={pwdMut.isPending}
      >
        <Form form={pwdForm} layout="vertical">
          <Form.Item name="old_password" label="当前密码" rules={[{ required: true, message: '请输入当前密码' }]}>
            <Input.Password />
          </Form.Item>
          <Form.Item
            name="new_password"
            label="新密码"
            rules={[
              { required: true, message: '请输入新密码' },
              { min: 6, message: '密码至少 6 位' },
            ]}
          >
            <Input.Password placeholder="至少 6 位字符" />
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
            <Input.Password />
          </Form.Item>
        </Form>
      </Modal>
    </AntLayout>
  );
};

export default AppLayout;
