import type { ThemeConfig } from 'antd';
import type { CSSProperties } from 'react';

/**
 * SunMao 全局设计系统 —— Apple 毛玻璃（Frosted Glass）风格
 * -------------------------------------------------------------
 * 设计语言参考 Apple visionOS / macOS：
 *  - 柔和多彩的渐变背景
 *  - 半透明磨砂玻璃面板（backdrop-filter blur + 微弱白色描边）
 *  - 大圆角、柔和弥散阴影、Apple 系统蓝主色、SF Pro 字体
 *
 * 这里是整个前端唯一的设计源头（single source of truth）。
 * 通过 antd 的 ConfigProvider 注入到所有组件；同时以 CSS 变量
 * 的形式（见 styles/global.css）暴露给非 antd 的原生元素使用。
 */

// 品牌与语义色板 --------------------------------------------------
export const palette = {
  primary: '#0071e3', // Apple 系统蓝
  primaryHover: '#0a84ff',
  primaryActive: '#0060c0',

  success: '#34c759', // Apple green
  warning: '#ff9f0a', // Apple orange
  error: '#ff3b30', // Apple red
  info: '#0071e3',

  // 中性色（Apple 近黑 / 灰阶）
  textBase: '#1d1d1f',
  textSecondary: '#6e6e73',
  textTertiary: '#a1a1a6',
  border: 'rgba(0, 0, 0, 0.08)',

  // 玻璃层背景 —— 半透明，配合 backdrop blur 呈现磨砂质感
  bgLayout: 'transparent', // 背景交由 global.css 的渐变负责
  bgContainer: 'rgba(255, 255, 255, 0.72)',
  bgElevated: 'rgba(255, 255, 255, 0.86)',

  // 玻璃面板专用
  glassBg: 'rgba(255, 255, 255, 0.6)',
  glassBgStrong: 'rgba(255, 255, 255, 0.78)',
  glassBorder: 'rgba(255, 255, 255, 0.55)',
} as const;

/**
 * Apple 语义色阶（tinted label）
 * -------------------------------------------------------------
 * 参考 iOS/macOS 的彩色标签：淡色半透明底 + 深饱和文字，
 * 无硬边框、圆角胶囊。用于状态 / 动作 / 类型等标签。
 * text 取略深的可读变体，保证浅底上对比度充足。
 */
export type ToneName =
  | 'blue'
  | 'green'
  | 'red'
  | 'orange'
  | 'yellow'
  | 'purple'
  | 'teal'
  | 'gray';

export const semantic: Record<ToneName, { color: string; bg: string; dot: string }> = {
  blue: { color: '#0060c0', bg: 'rgba(0, 113, 227, 0.12)', dot: '#0071e3' },
  green: { color: '#248a3d', bg: 'rgba(52, 199, 89, 0.15)', dot: '#34c759' },
  red: { color: '#d70015', bg: 'rgba(255, 59, 48, 0.13)', dot: '#ff3b30' },
  orange: { color: '#c93400', bg: 'rgba(255, 149, 0, 0.15)', dot: '#ff9500' },
  yellow: { color: '#a86500', bg: 'rgba(255, 204, 0, 0.20)', dot: '#ffcc00' },
  purple: { color: '#8944ab', bg: 'rgba(175, 82, 222, 0.14)', dot: '#af52de' },
  teal: { color: '#0a7e8c', bg: 'rgba(48, 176, 199, 0.15)', dot: '#30b0c7' },
  gray: { color: '#6e6e73', bg: 'rgba(120, 120, 128, 0.14)', dot: '#8e8e93' },
};

/** 生成 Apple tinted 标签的内联样式 */
export const tintStyle = (tone: ToneName): CSSProperties => ({
  color: semantic[tone].color,
  background: semantic[tone].bg,
  border: 'none',
  borderRadius: 999,
  fontWeight: 500,
  padding: '2px 10px',
  margin: 0,
});

// 深色终端日志面板（LogViewer 专用） --------------------------------------
/**
 * 构建日志查看器的终端风格配色。
 * 刻意与浅色毛玻璃界面形成反差，用来标识"系统输出"区域；
 * 色值取自 Apple dark mode 系统色，仅供 LogViewer 引用，不参与浅色主题。
 */
export const logTheme = {
  bg: '#1c1c1e', // 终端面板主背景（Apple 深色近黑）
  surface: '#23262e', // 步骤折叠块背景
  surfaceError: '#2a1a1c', // 失败步骤折叠块背景
  pillBg: 'rgba(255, 255, 255, 0.08)', // 终端微胶囊半透明底色
  hoverBg: 'rgba(255, 255, 255, 0.05)', // 终端行 / 折叠头悬停态
  backdropFullscreen: 'rgba(18, 19, 24, 0.96)', // 全屏遮罩背景
  border: 'rgba(255, 255, 255, 0.08)', // 终端与步骤卡片描边
  borderSubtle: 'rgba(255, 255, 255, 0.05)', // 步内操作条细分割线
  borderError: 'rgba(255, 105, 97, 0.55)', // 失败步骤高亮描边
  shadowInset: 'inset 0 1px 3px rgba(0, 0, 0, 0.4)', // 终端内凹阴影
  text: '#e5e5ea', // 终端正文文字
  textStrong: '#f5f5f7', // 步骤标题高对比度白字
  textSecondary: '#a1a1a6', // 次级说明（类型胶囊 / 行数耗时 / 全屏顶栏文字）
  textMuted: '#8e8e93', // 弱化信息（已跳过 / 相对时间戳 / 空态）
  lineNumber: '#6e6e73', // 行号列颜色
  accent: '#64d2ff', // 终端强调蓝（复制操作 / 迭代徽标 / 选中行号）
  accentBg: 'rgba(10, 132, 255, 0.2)', // 迭代徽标及锚点底色
  accentBorder: '#0a84ff', // 锚点锁定左侧色条
  success: '#30d158', // 步骤 / 构建成功（dark mode green）
  warning: '#ffd60a', // 警告日志文字（dark mode yellow）
  error: '#ff6961', // 步骤 / 构建失败（dark mode red）
  highlight: '#ffd60a', // 搜索关键词高亮底色（dark mode yellow）
  highlightActive: '#ff9f0a', // 当前激活搜索命中底色（dark mode orange）
  highlightBg: 'rgba(255, 214, 10, 0.15)', // 当前搜索命中行底色（highlight 的淡色变体）
} as const;

// 设计基础度量 --------------------------------------------------
export const tokens = {
  // 场景化字体分层（scenario-based typography）
  // UI/正文：Inter + Noto Sans SC
  fontFamily:
    "'Inter Variable', 'Inter', 'Noto Sans SC', -apple-system, BlinkMacSystemFont, 'SF Pro Display', 'Segoe UI', 'PingFang SC', 'Hiragino Sans GB', 'Microsoft YaHei', 'Helvetica Neue', Arial, sans-serif",
  // 品牌字标：Sora 几何无衬线（仅拉丁，中文回退 Noto）
  fontFamilyBrand:
    "'Sora Variable', 'Inter Variable', 'Noto Sans SC', -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif",
  // 标题/展示：Manrope（仅拉丁，中文回退 Noto）
  fontFamilyHeading:
    "'Manrope Variable', 'Inter Variable', 'Noto Sans SC', -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif",
  // 等宽：编号 / SHA / 时长 / 日志（与 global.css --sm-font-mono 完全一致）
  fontFamilyMono:
    "'JetBrains Mono Variable', 'SF Mono', 'Roboto Mono', 'Noto Sans SC', ui-monospace, Menlo, Consolas, monospace",
  fontSize: {
    xs: 12,
    sm: 13,
    base: 14,
    lg: 16,
    xl: 22,
  },
  radiusXs: 6,
  radiusSm: 10,
  radius: 14,
  radiusLg: 20,
  // 磨砂玻璃模糊强度
  blur: 'blur(20px) saturate(180%)',
  blurStrong: 'blur(30px) saturate(180%)',
  // 柔和弥散阴影
  shadowSm: '0 1px 3px rgba(0, 0, 0, 0.05)',
  shadowMd: '0 8px 24px rgba(0, 0, 0, 0.08)',
  shadowLg: '0 20px 48px rgba(0, 0, 0, 0.14)',
  // 间距刻度
  space: { xs: 4, sm: 8, md: 16, lg: 24, xl: 32 },
} as const;

// antd 主题配置 --------------------------------------------------
export const antdTheme: ThemeConfig = {
  token: {
    colorPrimary: palette.primary,
    colorSuccess: palette.success,
    colorWarning: palette.warning,
    colorError: palette.error,
    colorInfo: palette.info,

    colorText: palette.textBase,
    colorTextSecondary: palette.textSecondary,
    colorTextTertiary: palette.textTertiary,
    colorBorder: palette.border,
    colorBorderSecondary: palette.border,
    colorBgLayout: palette.bgLayout,
    colorBgContainer: palette.bgContainer,
    colorBgElevated: '#ffffff',

    fontFamily: tokens.fontFamily,
    fontSize: 14,
    borderRadius: tokens.radius,
    borderRadiusLG: tokens.radiusLg,
    borderRadiusSM: tokens.radiusSm,

    boxShadow: tokens.shadowMd,
    boxShadowSecondary: tokens.shadowSm,

    controlHeight: 38,
    lineWidth: 1,
    wireframe: false,
  },
  components: {
    Layout: {
      headerBg: 'transparent',
      headerHeight: 60,
      bodyBg: 'transparent',
      siderBg: 'transparent',
    },
    Menu: {
      itemBg: 'transparent',
      subMenuItemBg: 'transparent',
      itemSelectedBg: 'rgba(0, 113, 227, 0.12)',
      itemSelectedColor: palette.primary,
      itemHoverBg: 'rgba(0, 0, 0, 0.04)',
      itemBorderRadius: tokens.radiusSm,
      itemMarginInline: 10,
      itemHeight: 42,
    },
    Button: {
      controlHeight: 38,
      fontWeight: 500,
      primaryShadow: 'none',
      defaultShadow: 'none',
      // 默认/次要按钮：真磨砂玻璃（磨砂模糊由 global.css 的 .ant-btn-default 补上）
      defaultBg: 'rgba(255, 255, 255, 0.85)',
      defaultBorderColor: 'rgba(0, 0, 0, 0.12)',
      defaultColor: palette.textBase,
      defaultHoverBg: 'rgba(255, 255, 255, 0.98)',
      defaultHoverBorderColor: 'rgba(0, 113, 227, 0.45)',
      defaultActiveBg: '#ffffff',
      borderRadius: tokens.radiusSm,
    },
    Card: {
      borderRadiusLG: tokens.radiusLg,
      boxShadowTertiary: tokens.shadowSm,
      colorBgContainer: palette.glassBgStrong,
    },
    Table: {
      headerBg: 'rgba(255, 255, 255, 0.5)',
      headerColor: palette.textSecondary,
      borderColor: palette.border,
      rowHoverBg: 'rgba(0, 113, 227, 0.06)',
      cellPaddingBlock: 14,
      colorBgContainer: 'transparent',
    },
    Input: {
      controlHeight: 38,
      activeShadow: '0 0 0 3px rgba(0, 113, 227, 0.15)',
      colorBgContainer: 'rgba(255, 255, 255, 0.6)',
      borderRadius: tokens.radiusSm,
    },
    Select: {
      controlHeight: 38,
      borderRadius: tokens.radiusSm,
    },
    Tag: {
      borderRadiusSM: tokens.radiusSm,
    },
    Modal: {
      borderRadiusLG: tokens.radiusLg,
      contentBg: '#ffffff',
      headerBg: '#ffffff',
    },
    Tooltip: {
      colorBgSpotlight: 'rgba(29, 29, 31, 0.92)',
      colorTextLightSolid: '#ffffff',
    },
  },
};
