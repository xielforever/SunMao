import React from 'react';
import { Button, Tooltip, Typography } from 'antd';
import { STEP_TYPE_CONFIG } from '../utils/stepConfig';
import { palette, tokens } from '../theme';

const { Text } = Typography;

interface StepPaletteProps {
  collapsed: boolean;
  onToggle: () => void;
  onAddType: (type: string) => void;
  stepCount: number;
}

const StepPalette: React.FC<StepPaletteProps> = ({ collapsed, onToggle, onAddType, stepCount }) => {
  const types = Object.values(STEP_TYPE_CONFIG);

  if (collapsed) {
    return (
      <div style={{
        width: 44, flexShrink: 0,
        display: 'flex', flexDirection: 'column', alignItems: 'center',
        background: palette.glassBg, borderRadius: tokens.radius,
        border: `1px solid ${palette.glassBorder}`,
        padding: '8px 0', gap: 2,
      }}>
        <Tooltip title="展开步骤面板">
          <Button
            type="text"
            size="small"
            onClick={onToggle}
            style={{ color: palette.textSecondary, writingMode: 'vertical-rl', fontSize: 11, letterSpacing: '0.1em', padding: '6px 2px', height: 'auto' }}
          >
            步骤 {stepCount}
          </Button>
        </Tooltip>
        {types.slice(0, 5).map(t => (
          <Tooltip key={t.type} title={`${t.title} (${t.type})`}>
            <Button
              type="text"
              size="small"
              onClick={() => onAddType(t.type)}
              style={{ color: t.color, fontSize: 16, width: 32, height: 32, padding: 0 }}
            >
              {t.icon}
            </Button>
          </Tooltip>
        ))}
      </div>
    );
  }

  return (
    <div style={{
      width: 180, flexShrink: 0,
      display: 'flex', flexDirection: 'column',
      background: palette.glassBg, borderRadius: tokens.radius,
      border: `1px solid ${palette.glassBorder}`,
      padding: '10px 0',
    }}>
      {/* 头部 */}
      <div style={{
        display: 'flex', justifyContent: 'space-between', alignItems: 'center',
        padding: '0 12px 8px', borderBottom: `1px solid ${palette.border}`,
      }}>
        <Text style={{ fontSize: 12, fontWeight: 600, color: palette.textSecondary }}>
          步骤类型
        </Text>
        <Button type="text" size="small" onClick={onToggle} style={{ color: palette.textTertiary, fontSize: 11, padding: 0, height: 'auto' }}>
          收起
        </Button>
      </div>

      {/* 步骤数 */}
      <div style={{ padding: '6px 12px', fontSize: 11, color: palette.textTertiary }}>
        当前 {stepCount} 个步骤
      </div>

      {/* 类型列表 */}
      <div style={{ flex: 1, overflow: 'auto', padding: '2px 0' }}>
        {types.map(t => (
          <div
            key={t.type}
            onClick={() => onAddType(t.type)}
            style={{
              display: 'flex', alignItems: 'center', gap: 8,
              padding: '7px 12px', cursor: 'pointer',
              transition: 'background 0.15s',
              borderRadius: 0,
            }}
            onMouseEnter={(e) => { e.currentTarget.style.background = 'rgba(0,0,0,0.04)'; }}
            onMouseLeave={(e) => { e.currentTarget.style.background = 'transparent'; }}
          >
            <span style={{ color: t.color, fontSize: 15, display: 'flex', width: 20, justifyContent: 'center' }}>
              {t.icon}
            </span>
            <span style={{ fontSize: 13, color: palette.textBase, lineHeight: 1.3 }}>
              {t.title}
            </span>
          </div>
        ))}
      </div>

      {/* 底部提示 */}
      <div style={{
        padding: '8px 12px 0', borderTop: `1px solid ${palette.border}`,
        fontSize: 11, color: palette.textTertiary, textAlign: 'center',
      }}>
        点击添加到末尾
      </div>
    </div>
  );
};

export default StepPalette;
