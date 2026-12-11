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
  Tooltip,
  type MenuProps,
} from 'antd';
import {
  ProjectOutlined,
  RocketOutlined,
  BookOutlined,
  DashboardOutlined,
  CheckCircleOutlined,
  FileTextOutlined,
  AuditOutlined,
  UserOutlined,
  LogoutOutlined,
  MenuOutlined,
  MenuFoldOutlined,
  MenuUnfoldOutlined,
  ClusterOutlined,
  CloudServerOutlined,
  TeamOutlined,
  KeyOutlined,
  SafetyCertificateOutlined,
  BranchesOutlined,
  DesktopOutlined,
  ToolOutlined,
} from '@ant-design/icons';
import { useNavigate, useLocation, Outlet, Link } from 'react-router-dom';
import { useQuery } from '@tanstack/react-query';
import { useAuth } from '../hooks/useAuth';
import { getApprovals } from '../api/approvals';
import { useProject, usePipeline, useBuild } from '../hooks/useResource';
import { palette, tokens } from '../theme';

const { Header, Sider, Content } = AntLayout;
const SIDER_COLLAPSED_KEY = 'sunmao_sider_collapsed';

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
  settings: '凭据管理',
  credentials: '凭据管理',
  registries: '制品仓库',
  clusters: '容器集群',
  hosts: '主机资产',
  'git-providers': '代码托管源',
  toolchain: '工具链基线',
  users: '用户与权限',
  audit: '审计日志',
  approvals: '审批中心',
  templates: '模板',
  account: '个人中心',
  help: '语法帮助',
};

type NavItem = NonNullable<MenuProps['items']>[number];

const AppLayout: React.FC = () => {
  const navigate = useNavigate();
  const location = useLocation();
  const { username, displayName, isAuthenticated, isAdmin, hasGlobalPerm, logout } = useAuth();
  const screens = Grid.useBreakpoint();
  const isMobile = screens.lg === false;
  const [navOpen, setNavOpen] = React.useState(false);
  const [collapsed, setCollapsed] = React.useState<boolean>(
    () => localStorage.getItem(SIDER_COLLAPSED_KEY) === '1'
  );

  const toggleCollapsed = () => {
    setCollapsed((prev) => {
      const next = !prev;
      localStorage.setItem(SIDER_COLLAPSED_KEY, next ? '1' : '0');
      return next;
    });
  };

  // 审批中心 Badge 计数（30s 轮询）
  const { data: approvalsData } = useQuery({
    queryKey: ['approvals-count'],
    queryFn: getApprovals,
    enabled: isAuthenticated,
    refetchInterval: 30_000,
  });
  const waitingCount = approvalsData?.length ?? 0;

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
    if (p.startsWith('/clusters')) return '/clusters';
    if (p.startsWith('/hosts')) return '/hosts';
    if (p.startsWith('/registries')) return '/registries';
    if (p.startsWith('/git-providers')) return '/git-providers';
    if (p.startsWith('/toolchain')) return '/toolchain';
    if (p.startsWith('/credentials') || p.startsWith('/settings')) return '/credentials';
    if (p.startsWith('/users')) return '/users';
    if (p.startsWith('/audit')) return '/audit';
    if (p.startsWith('/account')) return '/account';
    if (p.startsWith('/help')) return '/help/pipeline';
    return '/';
  };

  // 按业务域分组构建侧栏菜单（方案 A：单侧栏分组）
  const buildMainMenuItems = (isIconOnly: boolean): MenuProps['items'] => {
    const workspaceItems: NavItem[] = [
      { key: '/', icon: <DashboardOutlined />, label: '仪表盘' },
      { key: '/projects', icon: <ProjectOutlined />, label: '项目' },
      {
        key: '/approvals',
        icon: (
          <Badge dot={isIconOnly && waitingCount > 0} size="small" offset={[2, 0]}>
            <CheckCircleOutlined />
          </Badge>
        ),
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
    ];

    const infraItems: NavItem[] = [
      ...(hasGlobalPerm('cluster.read')
        ? [{ key: '/clusters', icon: <ClusterOutlined />, label: '容器集群' }]
        : []),
      ...(hasGlobalPerm('host.read')
        ? [{ key: '/hosts', icon: <DesktopOutlined />, label: '主机资产' }]
        : []),
      ...(hasGlobalPerm('registry.read')
        ? [{ key: '/registries', icon: <CloudServerOutlined />, label: '制品仓库' }]
        : []),
      ...(hasGlobalPerm('git_provider.read')
        ? [{ key: '/git-providers', icon: <BranchesOutlined />, label: '代码托管源' }]
        : []),
      ...(hasGlobalPerm('toolchain.read')
        ? [{ key: '/toolchain', icon: <ToolOutlined />, label: '工具链基线' }]
        : []),
      ...(hasGlobalPerm('credential.read')
        ? [{ key: '/credentials', icon: <KeyOutlined />, label: '凭据管理' }]
        : []),
    ];

    const adminItems: NavItem[] = [
      ...(isAdmin || hasGlobalPerm('user.manage')
        ? [{ key: '/users', icon: <TeamOutlined />, label: '用户与权限' }]
        : []),
      ...(isAdmin || hasGlobalPerm('audit.read')
        ? [{ key: '/audit', icon: <AuditOutlined />, label: '审计日志' }]
        : []),
    ];

    const groups: { key: string; label: string; children: NavItem[] }[] = [
      { key: 'grp-workspace', label: '研发工作台', children: workspaceItems },
      ...(infraItems.length > 0 ? [{ key: 'grp-infra', label: '基础设施', children: infraItems }] : []),
      ...(adminItems.length > 0 ? [{ key: 'grp-admin', label: '管理后台', children: adminItems }] : []),
    ];

    if (isIconOnly) {
      const flat: MenuProps['items'] = [];
      groups.forEach((g, idx) => {
        if (idx > 0) flat.push({ type: 'divider', key: `div-${g.key}` });
        flat.push(...g.children);
      });
      return flat;
    }

    return groups.map((g) => ({
      type: 'group' as const,
      key: g.key,
      label: (
        <span
          style={{
            fontSize: 11,
            fontWeight: 600,
            letterSpacing: '0.04em',
            color: palette.textTertiary,
          }}
        >
          {g.label}
        </span>
      ),
      children: g.children,
    }));
  };

  const footerMenuItems: MenuProps['items'] = [
    { key: '/account', icon: <UserOutlined />, label: '个人中心' },
    { key: '/help/pipeline', icon: <BookOutlined />, label: '语法帮助' },
  ];

  // 顶部用户下拉菜单（直达个人中心各页签）
  const userMenuItems: MenuProps['items'] = [
    {
      key: 'user',
      label: (
        <span style={{ color: palette.textSecondary }}>
          {displayName || username || '未登录'} {isAdmin ? '(管理员)' : ''}
        </span>
      ),
      disabled: true,
    },
    { type: 'divider' },
    {
      key: 'account-profile',
      icon: <UserOutlined />,
      label: '个人资料与权限',
      onClick: () => navigate('/account'),
    },
    {
      key: 'change-password',
      icon: <KeyOutlined />,
      label: '修改密码',
      onClick: () => navigate('/account?tab=security'),
    },
    {
      key: 'api-tokens',
      icon: <SafetyCertificateOutlined />,
      label: '个人访问令牌 (PAT)',
      onClick: () => navigate('/account?tab=tokens'),
    },
    { type: 'divider' },
    {
      key: 'logout',
      icon: <LogoutOutlined />,
      label: '退出登录',
      onClick: () => logout(),
    },
  ];

  const selectedKey = getSelectedKey();

  const renderNavContent = (isIconOnly: boolean, onAfterClick?: () => void) => (
    <div style={{ display: 'flex', flexDirection: 'column', height: '100%' }}>
      <div
        onClick={() => {
          navigate('/');
          onAfterClick?.();
        }}
        style={{
          height: 58,
          display: 'flex',
          alignItems: 'center',
          justifyContent: isIconOnly ? 'center' : 'flex-start',
          padding: isIconOnly ? '0 12px' : '0 20px',
          color: palette.textBase,
          cursor: 'pointer',
          flex: 'none',
        }}
      >
        <RocketOutlined style={{ fontSize: 18, marginRight: isIconOnly ? 0 : 10, color: palette.primary }} />
        {!isIconOnly && (
          <span className="sm-brand" style={{ fontSize: 20 }}>
            SunMao
          </span>
        )}
      </div>
      {!isIconOnly && (
        <div
          style={{
            padding: '0 20px 10px',
            color: palette.textTertiary,
            fontSize: 12,
            flex: 'none',
          }}
        >
          持续集成 / 持续交付
        </div>
      )}

      <div style={{ flex: 1, overflowY: 'auto', overflowX: 'hidden', padding: '4px 0' }}>
        <Menu
          mode="inline"
          inlineCollapsed={isIconOnly}
          selectedKeys={[selectedKey]}
          items={buildMainMenuItems(isIconOnly)}
          onClick={({ key }) => {
            navigate(key);
            onAfterClick?.();
          }}
          style={{ borderInlineEnd: 'none', background: 'transparent' }}
        />
      </div>

      <div
        style={{
          flex: 'none',
          borderTop: `1px solid ${palette.glassBorder}`,
          padding: '6px 0 8px',
        }}
      >
        <Menu
          mode="inline"
          inlineCollapsed={isIconOnly}
          selectedKeys={[selectedKey]}
          items={footerMenuItems}
          onClick={({ key }) => {
            navigate(key);
            onAfterClick?.();
          }}
          style={{ borderInlineEnd: 'none', background: 'transparent' }}
        />
        {!isMobile && (
          <div
            style={{
              display: 'flex',
              justifyContent: isIconOnly ? 'center' : 'flex-end',
              padding: isIconOnly ? '4px 0 0' : '4px 14px 0',
            }}
          >
            <Tooltip title={isIconOnly ? '展开侧栏' : '收起侧栏'} placement="right">
              <Button
                type="text"
                size="small"
                aria-label={isIconOnly ? '展开侧栏' : '收起侧栏'}
                icon={isIconOnly ? <MenuUnfoldOutlined /> : <MenuFoldOutlined />}
                onClick={toggleCollapsed}
                style={{ color: palette.textSecondary }}
              >
                {!isIconOnly && '收起'}
              </Button>
            </Tooltip>
          </div>
        )}
      </div>
    </div>
  );

  const outerSpace = isMobile ? tokens.space.sm : tokens.space.md;

  return (
    <AntLayout
      style={{
        height: '100vh',
        overflow: 'hidden',
        padding: outerSpace,
        gap: outerSpace,
      }}
    >
      {!isMobile && (
        <Sider
          collapsible
          collapsed={collapsed}
          collapsedWidth={68}
          width={236}
          trigger={null}
          style={{
            ...glass,
            borderRadius: tokens.radiusLg,
            boxShadow: tokens.shadowSm,
            overflow: 'hidden',
            height: '100%',
          }}
        >
          {renderNavContent(collapsed)}
        </Sider>
      )}
      {isMobile && (
        <Drawer
          placement="left"
          open={navOpen}
          onClose={() => setNavOpen(false)}
          width={248}
          closable={false}
          styles={{ body: { padding: 0, height: '100%' } }}
        >
          {renderNavContent(false, () => setNavOpen(false))}
        </Drawer>
      )}
      <AntLayout style={{ gap: outerSpace, background: 'transparent', minWidth: 0, minHeight: 0, flex: 1, overflow: 'hidden' }}>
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
            flex: 'none',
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
            <Breadcrumb className="sm-header-breadcrumb" items={breadcrumbItems} />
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
                <span
                  style={{
                    fontSize: 13,
                    maxWidth: isMobile ? 88 : 140,
                    overflow: 'hidden',
                    textOverflow: 'ellipsis',
                    whiteSpace: 'nowrap',
                    display: 'inline-block',
                    verticalAlign: 'bottom',
                  }}
                >
                  {displayName || username || '未登录'}
                </span>
              </Space>
            </Button>
          </Dropdown>
        </Header>
        <Content
          style={{
            ...glass,
            background: palette.glassBgStrong,
            padding: 0,
            borderRadius: tokens.radiusLg,
            boxShadow: tokens.shadowSm,
            overflow: 'hidden',
            flex: 1,
            minHeight: 0,
            display: 'flex',
            flexDirection: 'column',
          }}
        >
          <div
            style={{
              flex: 1,
              minHeight: 0,
              overflow: 'auto',
              display: 'flex',
              flexDirection: 'column',
              padding: isMobile ? tokens.space.md : tokens.space.lg,
            }}
          >
            <Outlet />
          </div>
        </Content>
      </AntLayout>
    </AntLayout>
  );
};

export default AppLayout;
