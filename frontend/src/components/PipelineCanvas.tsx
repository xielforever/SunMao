import React from 'react';
import { Button, Tooltip, Tag, Space } from 'antd';
import { PlusOutlined, DeleteOutlined, CopyOutlined, EditOutlined } from '@ant-design/icons';
import {
  DndContext, DragEndEvent, PointerSensor, useSensor, useSensors,
  closestCenter,
} from '@dnd-kit/core';
import {
  SortableContext, verticalListSortingStrategy, useSortable,
} from '@dnd-kit/sortable';
import { CSS } from '@dnd-kit/utilities';
import { getStepTypeMeta, getStepSummary } from '../utils/stepConfig';
import type { StepDef } from '../types';
import { palette, tintStyle, tokens } from '../theme';

interface PipelineCanvasProps {
  steps: StepDef[];
  selectedIndex: number | null;
  onSelect: (index: number) => void;
  onReorder: (from: number, to: number) => void;
  onAddBetween: (index: number) => void;
  onAddEnd: () => void;
  onEdit: (index: number) => void;
  onDelete: (index: number) => void;
  onDuplicate: (index: number) => void;
}

/** 步骤节点卡片 */
const StepNode: React.FC<{
  step: StepDef;
  index: number;
  selected: boolean;
  onSelect: () => void;
  onEdit: () => void;
  onDelete: () => void;
  onDuplicate: () => void;
  onAddBetween: () => void;
}> = ({ step, index, selected, onSelect, onEdit, onDelete, onDuplicate, onAddBetween }) => {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: `canvas-step-${index}` });

  const config = getStepTypeMeta(step.type);
  const accentColor = config?.color || palette.textSecondary;
  const summary = getStepSummary(step);

  const nodeStyle: React.CSSProperties = {
    transform: CSS.Transform.toString(transform),
    transition: isDragging ? transition : 'all 0.2s ease',
    opacity: isDragging ? 0.5 : 1,
    background: selected ? `${accentColor}0d` : palette.glassBg,
    border: `1px solid ${selected ? accentColor + '66' : palette.glassBorder}`,
    boxShadow: selected ? `0 2px 8px ${accentColor}22` : tokens.shadowSm,
    borderRadius: tokens.radius,
    padding: '14px 18px',
    cursor: 'pointer',
    position: 'relative',
    overflow: 'hidden',
    userSelect: 'none',
    width: '100%',
    maxWidth: 480,
    backdropFilter: tokens.blur,
    WebkitBackdropFilter: tokens.blur,
  };

  const hasParallel = 'parallel_group' in step && step.parallel_group;
  const hasWhen = 'when' in step && Boolean(step.when);
  const hasWorkspace = 'workspace' in step && Boolean(step.workspace);

  const summarizeSubsteps = (items?: StepDef[]) => {
    const list = items ?? [];
    if (list.length === 0) return '无';
    const names = list.slice(0, 4).map((s) => s.name || s.type).join(' → ');
    return list.length > 4 ? `${names} …` : names;
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'center', width: '100%' }}>
      {/* 节点卡片 */}
      <div
        ref={setNodeRef}
        style={nodeStyle}
        onClick={onSelect}
        className="step-node"
        onMouseEnter={(e) => {
          if (!selected) {
            e.currentTarget.style.background = palette.glassBgStrong;
            e.currentTarget.style.borderColor = accentColor + '44';
            e.currentTarget.style.boxShadow = `0 2px 12px ${accentColor}18`;
          }
        }}
        onMouseLeave={(e) => {
          if (!selected) {
            e.currentTarget.style.background = palette.glassBg;
            e.currentTarget.style.borderColor = palette.glassBorder;
            e.currentTarget.style.boxShadow = tokens.shadowSm;
          }
        }}
      >
        {/* 左侧色条 */}
        <div style={{
          position: 'absolute', left: 0, top: 6, bottom: 6, width: 3.5,
          borderRadius: 2,
          background: `linear-gradient(180deg, ${accentColor}, ${accentColor}88)`,
        }} />

        {/* 首行：拖拽把手 + 图标 + 名称 + 操作 */}
        <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
          {/* 拖拽把手 */}
          <span {...attributes} {...listeners}
            style={{ cursor: 'grab', color: palette.textTertiary, fontSize: 14, display: 'flex', flexShrink: 0 }}
          >
            <svg width="14" height="20" viewBox="0 0 14 20" fill="none">
              <circle cx="4" cy="4" r="1.5" fill="currentColor"/>
              <circle cx="10" cy="4" r="1.5" fill="currentColor"/>
              <circle cx="4" cy="10" r="1.5" fill="currentColor"/>
              <circle cx="10" cy="10" r="1.5" fill="currentColor"/>
              <circle cx="4" cy="16" r="1.5" fill="currentColor"/>
              <circle cx="10" cy="16" r="1.5" fill="currentColor"/>
            </svg>
          </span>

          {/* 图标圆形容器 */}
          <div style={{
            width: 34, height: 34, borderRadius: '50%',
            display: 'flex', alignItems: 'center', justifyContent: 'center',
            background: `${accentColor}14`, color: accentColor, fontSize: 17, flexShrink: 0,
          }}>
            {config?.icon || '?'}
          </div>

          {/* 名称 + 类型 */}
          <div style={{ flex: 1, minWidth: 0 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0, fontSize: 14, fontWeight: 600, color: palette.textBase, lineHeight: 1.3 }}>
              <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', minWidth: 0 }} title={step.name || 'unnamed'}>
                {step.name || 'unnamed'}
              </span>
              <Tag
                bordered={false}
                style={{
                  flex: 'none', margin: 0,
                  fontSize: 10, lineHeight: '18px', padding: '0 6px',
                  color: accentColor, background: `${accentColor}0d`,
                  border: 'none', borderRadius: 4,
                }}
              >
                {step.type}
              </Tag>
            </div>
            <div style={{ fontSize: 12, color: palette.textSecondary, lineHeight: 1.3, marginTop: 1, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {config?.summary || ''}
            </div>
          </div>

          {/* hover 操作 */}
          <Space size={2} className="step-actions" style={{ display: 'none', flexShrink: 0 }}>
            <Tooltip title="编辑"><Button type="text" size="small" icon={<EditOutlined />}
              onClick={(e) => { e.stopPropagation(); onEdit(); }} /></Tooltip>
            <Tooltip title="复制"><Button type="text" size="small" icon={<CopyOutlined />}
              onClick={(e) => { e.stopPropagation(); onDuplicate(); }} /></Tooltip>
            <Tooltip title="删除"><Button type="text" size="small" danger icon={<DeleteOutlined />}
              onClick={(e) => { e.stopPropagation(); onDelete(); }} /></Tooltip>
          </Space>
        </div>

        {/* 关键字段摘要 */}
        <div style={{
          marginTop: 8, marginLeft: 44,
          fontSize: 12, color: palette.textTertiary,
          fontFamily: tokens.fontFamilyMono,
          lineHeight: 1.4,
          overflow: 'hidden',
          textOverflow: 'ellipsis',
          whiteSpace: 'nowrap',
        }}>
          {summary}
        </div>

        {/* 控制流子步骤摘要（if / while / for_each） */}
        {step.type === 'if' && (
          <div style={{ marginTop: 6, marginLeft: 44, fontSize: 11, color: palette.textSecondary, lineHeight: 1.5 }}>
            <div>then ({step.then_steps?.length ?? 0}): {summarizeSubsteps(step.then_steps)}</div>
            <div>else ({step.else_steps?.length ?? 0}): {summarizeSubsteps(step.else_steps)}</div>
          </div>
        )}
        {(step.type === 'while' || step.type === 'for_each') && (
          <div style={{ marginTop: 6, marginLeft: 44, fontSize: 11, color: palette.textSecondary, lineHeight: 1.5 }}>
            循环体 ({step.steps?.length ?? 0}): {summarizeSubsteps(step.steps)}
          </div>
        )}

        {/* 属性标签：共享工作区 / when 条件 / 并行组 */}
        {(hasWorkspace || hasWhen || hasParallel) && (
          <div style={{ marginTop: 6, marginLeft: 44, display: 'flex', flexWrap: 'wrap', gap: 4 }}>
            {hasWorkspace && (
              <Tag bordered={false} style={{ ...tintStyle('teal'), fontSize: 10, lineHeight: '16px', padding: '0 6px', margin: 0 }}>
                共享工作区
              </Tag>
            )}
            {hasWhen && (
              <Tooltip title={String(step.when)}>
                <Tag bordered={false} style={{ ...tintStyle('purple'), fontSize: 10, lineHeight: '16px', padding: '0 6px', margin: 0, maxWidth: 360, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  when: {String(step.when)}
                </Tag>
              </Tooltip>
            )}
            {hasParallel && (
              <Tag bordered={false} style={{ ...tintStyle('blue'), fontSize: 10, lineHeight: '16px', padding: '0 6px', margin: 0 }}>
                ⚡ {step.parallel_group}
              </Tag>
            )}
          </div>
        )}
      </div>

      {/* 连接箭头 + 插入按钮（最后一个步骤后面不显示箭头，但显示添加按钮） */}
      <div style={{
        display: 'flex', flexDirection: 'column', alignItems: 'center',
        height: 56, justifyContent: 'center', color: palette.textTertiary,
      }}>
        {/* 箭头线 */}
        <svg width="2" height="22" style={{ display: 'block' }}>
          <line x1="1" y1="0" x2="1" y2="22" stroke={palette.textTertiary} strokeWidth="1.5" strokeDasharray="4 3" opacity="0.5" />
          <polygon points="-4,18 1,24 6,18" fill={palette.textTertiary} opacity="0.4" />
        </svg>

        {/* 插入按钮 */}
        <Tooltip title="在此处插入步骤">
          <Button
            type="default"
            shape="circle"
            icon={<PlusOutlined />}
            size="small"
            onClick={(e) => { e.stopPropagation(); onAddBetween(); }}
            style={{
              minWidth: 24, width: 24, height: 24,
              background: palette.glassBgStrong,
              border: `1px solid ${palette.glassBorder}`,
              color: palette.textSecondary,
              boxShadow: tokens.shadowSm,
              display: 'flex', alignItems: 'center', justifyContent: 'center',
              zIndex: 2,
            }}
            className="step-add-btn"
          />
        </Tooltip>
      </div>
    </div>
  );
};

/** Pipeline 画布 */
const PipelineCanvas: React.FC<PipelineCanvasProps> = ({
  steps, selectedIndex, onSelect, onReorder,
  onAddBetween, onAddEnd, onEdit, onDelete, onDuplicate,
}) => {
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } })
  );

  const handleDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over || active.id === over.id) return;
    const from = parseInt(String(active.id).replace('canvas-step-', ''), 10);
    const to = parseInt(String(over.id).replace('canvas-step-', ''), 10);
    if (!isNaN(from) && !isNaN(to)) {
      onReorder(from, to);
    }
  };

  const ids = steps.map((_, i) => `canvas-step-${i}`);

  if (steps.length === 0) {
    return (
      <div style={{
        display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'center',
        height: '100%', minHeight: 300, color: palette.textTertiary, gap: 16,
      }}>
        <svg width="48" height="48" viewBox="0 0 24 24" fill="none" stroke={palette.textTertiary} strokeWidth="1.5" opacity="0.4">
          <path d="M9 5H7a2 2 0 00-2 2v12a2 2 0 002 2h10a2 2 0 002-2V7a2 2 0 00-2-2h-2M9 5a2 2 0 002 2h2a2 2 0 002-2M9 5a2 2 0 012-2h2a2 2 0 012 2" />
          <path d="M12 12v4m0 0l-2-2m2 2l2-2" />
        </svg>
        <div style={{ fontSize: 14, textAlign: 'center' }}>
          暂无步骤<br />
          点击下方按钮添加第一个步骤
        </div>
        <Button type="primary" icon={<PlusOutlined />} onClick={onAddEnd}>
          添加步骤
        </Button>
      </div>
    );
  }

  return (
    <div style={{
      display: 'flex', flexDirection: 'column', alignItems: 'center',
      padding: '20px 0', minHeight: '100%',
    }}>
      <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={handleDragEnd}>
        <SortableContext items={ids} strategy={verticalListSortingStrategy}>
          {steps.map((step, i) => (
            <div key={`canvas-step-${i}`} style={{ width: '100%', maxWidth: 520, display: 'flex', flexDirection: 'column', alignItems: 'center' }}>
              <StepNode
                step={step}
                index={i}
                selected={selectedIndex === i}
                onSelect={() => onSelect(i)}
                onEdit={() => onEdit(i)}
                onDelete={() => onDelete(i)}
                onDuplicate={() => onDuplicate(i)}
                onAddBetween={() => onAddBetween(i + 1)}
              />
            </div>
          ))}
        </SortableContext>
      </DndContext>

      {/* 底部添加按钮 */}
      <Button
        type="dashed"
        icon={<PlusOutlined />}
        onClick={onAddEnd}
        style={{
          marginTop: 8, width: 200,
          borderRadius: tokens.radius,
          border: `1.5px dashed ${palette.textTertiary}66`,
          color: palette.textSecondary,
        }}
      >
        添加步骤
      </Button>
    </div>
  );
};

export default PipelineCanvas;
