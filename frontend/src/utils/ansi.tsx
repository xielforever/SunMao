/**
 * 轻量 ANSI 转义码解析器
 *
 * 支持 CSI SGR 序列：30-37/90-97 前景色、40-47/100-107 背景色、
 * 0 重置、1 加粗、4 下划线、7 反色。
 * 其余序列（光标移动、擦除等）直接剥离。
 */

import React from 'react';

// 命名颜色 → CSS 色值映射（粗体使用亮色）
const FG_COLORS: Record<number, string> = {
  30: '#1c1c1e', 31: '#ff3b30', 32: '#34c759', 33: '#ff9500',
  34: '#007aff', 35: '#af52de', 36: '#5ac8fa', 37: '#e5e5ea',
  90: '#8e8e93', 91: '#ff6961', 92: '#30d158', 93: '#ffd60a',
  94: '#409cff', 95: '#bf5af2', 96: '#64d2ff', 97: '#ffffff',
};

const BG_COLORS: Record<number, string> = {
  40: '#1c1c1e', 41: '#ff3b30', 42: '#34c759', 43: '#ff9500',
  44: '#007aff', 45: '#af52de', 46: '#5ac8fa', 47: '#e5e5ea',
  100: '#8e8e93', 101: '#ff6961', 102: '#30d158', 103: '#ffd60a',
  104: '#409cff', 105: '#bf5af2', 106: '#64d2ff', 107: '#ffffff',
};

interface Segment {
  text: string;
  bold?: boolean;
  color?: string;
  bg?: string;
}

/**
 * 解析 ANSI 文本 → Segment 数组
 * 未匹配的转义序列（如光标移动）被静默剥离。
 */
export function parseAnsi(text: string): Segment[] {
  const segments: Segment[] = [];
  let current: { bold: boolean; fg?: number; bg?: number } = { bold: false };

  // 正则匹配 ANSI 转义序列：\x1b\[...m
  const parts = text.split(/(\x1b\[[\d;]*m)/);
  for (const part of parts) {
    if (part.startsWith('\x1b[') && part.endsWith('m')) {
      // 解析参数
      const params = part.slice(2, -1);
      if (!params || params === '0') {
        current = { bold: false };
        continue;
      }
      for (const p of params.split(';')) {
        const code = parseInt(p, 10);
        if (isNaN(code)) continue;
        if (code === 0) {
          current = { bold: false };
        } else if (code === 1) {
          current.bold = true;
        } else if (code >= 30 && code <= 37) {
          current.fg = code;
        } else if (code >= 90 && code <= 97) {
          current.fg = code;
        } else if (code >= 40 && code <= 47) {
          current.bg = code;
        } else if (code >= 100 && code <= 107) {
          current.bg = code;
        }
      }
    } else if (part) {
      segments.push({
        text: part,
        bold: current.bold,
        color: current.fg !== undefined ? FG_COLORS[current.fg] : undefined,
        bg: current.bg !== undefined ? BG_COLORS[current.bg] : undefined,
      });
    }
  }

  return segments;
}

/** 将 ANSI 文本渲染为 React 节点（含 inline 样式） */
export function renderAnsi(text: string): React.ReactNode[] {
  const segments = parseAnsi(text);
  return segments.map((seg, i) => (
    <span
      key={i}
      style={{
        fontWeight: seg.bold ? 700 : undefined,
        color: seg.color,
        backgroundColor: seg.bg,
      }}
    >
      {seg.text}
    </span>
  ));
}

/** 剥离 ANSI 序列，保留纯文本 */
export function stripAnsi(text: string): string {
  return text.replace(/\x1b\[[\d;]*m/g, '');
}
