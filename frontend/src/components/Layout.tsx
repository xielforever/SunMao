import React from 'react';
import { Layout as AntLayout, Menu, Badge, Dropdown, Breadcrumb, Avatar, Space } from 'antd';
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
} from '@ant-design/icons';
import { useNavigate, useLocation, Outlet, Link } from 'react-router-dom';
import { useQuery } from '@tanstack/react-query';
import { useAuth } from '../hooks/useAuth';
import { getApprovals } from '../api/approvals';
import { useProject, usePipeline } from '../hooks/useResource';
import { palette, tokens } from '../theme';

const { Header, Sider, Content } = AntLayout;

// 磨砂玻璃基础样式
const glass: React.CSSProperties = {
  background: palette.glassBg,
  backdropFilter: tokens.blur,
  WebkitBackdropFilter: tokens.blur,
  border: `1px solid ${palette.glassBorder}`,
};

const menuItems = [
  { key: '/', icon: <DashboardOutlined />, label: '仪表盘' },
  { key: '/projects', icon: <ProjectOutlined />, label: '项目' },
  { key: '/approvals', icon: <CheckCircleOutlined />, label: '审批中心' },
  { key: '/templates', icon: <FileTextOutlined />, label: '模板' },
  { key: '/settings', icon: <SettingOutlined />, label: '凭证管理' },
  { key: '/audit', icon: <AuditOutlined />, label: '审计日志' },
  { key: '/help/pipeline', icon: <BookOutlined />, label: '语法帮助' },
];

/** 路径段 → 显示名映射，用于面包屑 */
const segmentLabels: Record<string, string> = {
  projects: '项目',
  pipelines: '管道',
  builds: '构建',
  new: '新建',
  edit: '编辑',
  settings: '凭证管理',
  audit: '审计日志',
  approvals: '审批中心',
  templates: '模板',
  help: '语法帮助',
};

const AppLayout: React.FC = () => {
  const navigate = useNavigate();
  const location = useLocation();
  const { username, logout } = useAuth();

  // 审批中心 Badge 计数（30s 轮询）
  const { data: approvalsData } = useQuery({
    queryKey: ['approvals-count'],
    queryFn: getApprovals,
    refetchInterval: 30_000,
  });
  const waitingCount = approvalsData?.length ?? 0;

  // 面包屑：从路径段解析
  const pathSegments = location.pathname.split('/').filter(Boolean);
  const breadcrumbItems = [
    { title: <Link to="/">首页</Link> },
    ...pathSegments.map((seg, i) => {
      const pathTo = '/' + pathSegments.slice(0, i + 1).join('/');
      const isLast = i === pathSegments.length - 1;
      // 尝试用 id 匹配资源名称
      if (isLast && seg.length === 36 && seg.includes('-')) {
        // UUID 段
        return { title: <span className="sm-mono">{seg.slice(0, 8)}</span> };
      }
      const label = segmentLabels[seg] || seg;
      return { title: isLast ? label : <Link to={pathTo}>{label}</Link> };
    }),
  ];

  // 深度面包屑：对含资源 ID 的路径插入资源名称
  const pathMatch = location.pathname.match(/^\/(?:projects\/([^/]+))/);
  const projectId = pathMatch?.[1];
  const { data: project } = useProject(projectId);

  // 也匹配 /pipelines/:id/... 路径
  const pipelinePathMatch = location.pathname.match(/\/pipelines\/([^/]+)/);
  const pipelineId = pipelinePathMatch?.[1];
  const { data: pipeline } = usePipeline(pipelineId);

  if (project && pipeline) {
    breadcrumbItems.length = 0;
    breadcrumbItems.push({ title: <Link to="/">首页</Link> });
    breadcrumbItems.push({ title: <Link to="/projects">项目</Link> });
    breadcrumbItems.push({ title: <Link to={`/projects/${project.id}`}>{project.name}</Link> });
    breadcrumbItems.push({ title: pipeline.name });
    if (location.pathname.includes('/edit')) {
      breadcrumbItems.push({ title: '编辑' });
    } else if (location.pathname.includes('/builds')) {
      breadcrumbItems.push({ title: '构建历史' });
    }
  } else if (project) {
    breadcrumbItems.length = 0;
    breadcrumbItems.push({ title: <Link to="/">首页</Link> });
    breadcrumbItems.push({ title: <Link to="/projects">项目</Link> });
    breadcrumbItems.push({ title: project.name });
    if (location.pathname.includes('/new')) {
      breadcrumbItems.push({ title: '新建管道' });
    }
  }

  // 菜单选中态：更精确匹配
  const getSelectedKey = () => {
    const p = location.pathname;
    if (p === '/' || p.startsWith('/projects')) return p.startsWith('/projects') ? '/projects' : '/';
    if (p.startsWith('/approvals')) return '/approvals';
    if (p.startsWith('/templates')) return '/templates';
    if (p.startsWith('/settings')) return '/settings';
    if (p.startsWith('/audit')) return '/audit';
    if (p.startsWith('/help')) return '/help/pipeline';
    return '/';
  };

  // 带 Badge 的菜单项
  const itemsWithBadge = menuItems.map((item) => {
    if (item.key === '/approvals') {
      return {
        ...item,
        label: (
          <Space>
            <span>{item.label}</span>
            {waitingCount > 0 && <Badge count={waitingCount} size="small" />}
          </Space>
        ),
      };
    }
    return item;
  });

  // 用户下拉菜单
  const userMenuItems = [
    {
      key: 'user',
      label: <span style={{ color: palette.textSecondary }}>{username || '未登录'}</span>,
      disabled: true,
    },
    { type: 'divider' as const },
    {
      key: 'logout',
      icon: <LogoutOutlined />,
      label: '退出登录',
      onClick: () => logout(),
    },
  ];

  return (
    <AntLayout
      style={{
        minHeight: '100vh',
        padding: tokens.space.md,
        gap: tokens.space.md,
      }}
    >
      <Sider
        width={230}
        breakpoint="lg"
        collapsedWidth={0}
        style={{
          ...glass,
          borderRadius: tokens.radiusLg,
          boxShadow: tokens.shadowSm,
          overflow: 'hidden',
        }}
      >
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
        {/* 菜单区独立滚动：矮窗口下不挤压品牌区（60 品牌区 + ~33 副标题 + 32 外层 padding） */}
        <div style={{ overflowY: 'auto', maxHeight: 'calc(100vh - 125px)' }}>
          <Menu
            mode="inline"
            selectedKeys={[getSelectedKey()]}
            items={itemsWithBadge}
            onClick={({ key }) => navigate(key)}
            style={{ borderInlineEnd: 'none', background: 'transparent' }}
          />
        </div>
      </Sider>
      <AntLayout style={{ gap: tokens.space.md, background: 'transparent' }}>
        <Header
          style={{
            ...glass,
            borderRadius: tokens.radiusLg,
            boxShadow: tokens.shadowSm,
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            padding: '0 22px',
          }}
        >
          <Breadcrumb
            items={breadcrumbItems}
            style={{
              fontSize: 14,
              color: palette.textBase,
              // 防长项目名挤压右侧用户菜单：限宽 + 单行省略
              maxWidth: '70%',
              overflow: 'hidden',
              whiteSpace: 'nowrap',
              textOverflow: 'ellipsis',
            }}
          />
          <Dropdown menu={{ items: userMenuItems }} placement="bottomRight">
            <Space style={{ cursor: 'pointer', color: palette.textSecondary }}>
              <Avatar size="small" icon={<UserOutlined />} style={{ background: palette.primary }} />
              <span style={{ fontSize: 13 }}>{username || '未登录'}</span>
            </Space>
          </Dropdown>
        </Header>
        <Content
          style={{
            ...glass,
            background: palette.glassBgStrong,
            padding: tokens.space.lg,
            borderRadius: tokens.radiusLg,
            boxShadow: tokens.shadowSm,
            overflow: 'auto',
          }}
        >
          <Outlet />
        </Content>
      </AntLayout>
    </AntLayout>
  );
};

export default AppLayout;
