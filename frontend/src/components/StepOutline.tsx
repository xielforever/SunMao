import React from 'react';
import {
  DndContext, DragEndEvent, PointerSensor, useSensor, useSensors,
  closestCenter,
} from '@dnd-kit/core';
import {
  SortableContext, verticalListSortingStrategy, useSortable,
} from '@dnd-kit/sortable';
import { CSS } from '@dnd-kit/utilities';
import { Button, Space, Tooltip, Tag } from 'antd';
import { PlusOutlined, DeleteOutlined, CopyOutlined, EditOutlined, MenuOutlined } from '@ant-design/icons';
import { STEP_TYPE_CONFIG, getStepSummary } from '../utils/stepConfig';
import type { StepDef } from '../types';
import { palette, tokens } from '../theme';

interface StepOutlineProps {
  steps: StepDef[];
  selectedIndex: number | null;
  onSelect: (index: number) => void;
  onReorder: (from: number, to: number) => void;
  onAdd: () => void;
  onEdit: (index: number) => void;
  onDelete: (index: number) => void;
  onDuplicate: (index: number) => void;
}

/** 单张步骤卡片（可拖拽） */
const StepCard: React.FC<{
  step: StepDef;
  index: number;
  selected: boolean;
  onSelect: () => void;
  onEdit: () => void;
  onDelete: () => void;
  onDuplicate: () => void;
}> = ({ step, index, selected, onSelect, onEdit, onDelete, onDuplicate }) => {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: `step-${index}` });

  const config = STEP_TYPE_CONFIG[step.type];
  const accentColor = config?.color || palette.textSecondary;
  const summary = getStepSummary(step);

  const style: React.CSSProperties = {
    transform: CSS.Transform.toString(transform),
    transition: isDragging ? transition : 'all 0.2s ease',
    opacity: isDragging ? 0.5 : 1,
    padding: '10px 12px',
    marginBottom: 6,
    borderRadius: tokens.radius,
    background: selected
      ? `${accentColor}0d`
      : palette.glassBg,
    border: `1px solid ${selected ? accentColor + '66' : palette.glassBorder}`,
    cursor: 'pointer',
    display: 'flex',
    alignItems: 'center',
    gap: 10,
    position: 'relative',
    userSelect: 'none',
    overflow: 'hidden',
    boxShadow: selected ? `0 1px 4px ${accentColor}22` : 'none',
  };

  return (
    <div
      ref={setNodeRef}
      style={style}
      onClick={onSelect}
      className="step-card"
      onMouseEnter={(e) => {
        if (!selected) {
          e.currentTarget.style.background = palette.glassBgStrong;
          e.currentTarget.style.borderColor = accentColor + '44';
        }
      }}
      onMouseLeave={(e) => {
        if (!selected) {
          e.currentTarget.style.background = palette.glassBg;
          e.currentTarget.style.borderColor = palette.glassBorder;
        }
      }}
    >
      {/* 左侧色条 */}
      <div
        style={{
          position: 'absolute',
          left: 0,
          top: 4,
          bottom: 4,
          width: 3,
          borderRadius: 2,
          background: `linear-gradient(180deg, ${accentColor}, ${accentColor}88)`,
        }}
      />

      {/* 拖拽把手 */}
      <span {...attributes} {...listeners} style={{ cursor: 'grab', color: palette.textTertiary, fontSize: 15, display: 'flex', flexShrink: 0, zIndex: 1 }}>
        <MenuOutlined />
      </span>

      {/* 类型图标 — 带底圆 */}
      <span style={{
        width: 28, height: 28, borderRadius: '50%',
        display: 'flex', alignItems: 'center', justifyContent: 'center',
        background: `${accentColor}14`, color: accentColor, fontSize: 14, flexShrink: 0, zIndex: 1,
      }}>
        {config?.icon || '?'}
      </span>

      {/* 步骤名 + 摘要 */}
      <div style={{ flex: 1, minWidth: 0, zIndex: 1 }}>
        <div style={{ fontSize: 13, fontWeight: 600, color: palette.textBase, lineHeight: 1.3 }}>
          {step.name || 'unnamed'}
        </div>
        <div style={{ fontSize: 11, color: palette.textTertiary, lineHeight: 1.3, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
          {summary}
        </div>
      </div>

      {/* 并行组标记 */}
      {'parallel_group' in step && step.parallel_group && (
        <Tag color="blue" style={{ fontSize: 10, lineHeight: '16px', padding: '0 4px', margin: 0, zIndex: 1 }}>
          {step.parallel_group}
        </Tag>
      )}

      {/* 操作按钮（hover 时显示） */}
      <Space size={2} className="step-actions" style={{ display: 'none', zIndex: 1 }}>
        <Tooltip title="编辑">
          <Button type="text" size="small" icon={<EditOutlined />} onClick={(e) => { e.stopPropagation(); onEdit(); }} />
        </Tooltip>
        <Tooltip title="复制">
          <Button type="text" size="small" icon={<CopyOutlined />} onClick={(e) => { e.stopPropagation(); onDuplicate(); }} />
        </Tooltip>
        <Tooltip title="删除">
          <Button type="text" size="small" danger icon={<DeleteOutlined />} onClick={(e) => { e.stopPropagation(); onDelete(); }} />
        </Tooltip>
      </Space>
    </div>
  );
};

/** 步骤大纲面板 */
const StepOutline: React.FC<StepOutlineProps> = ({
  steps, selectedIndex, onSelect, onReorder, onAdd, onEdit, onDelete, onDuplicate,
}) => {
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } })
  );

  const handleDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over || active.id === over.id) return;
    const from = parseInt(String(active.id).replace('step-', ''), 10);
    const to = parseInt(String(over.id).replace('step-', ''), 10);
    if (!isNaN(from) && !isNaN(to)) {
      onReorder(from, to);
    }
  };

  const ids = steps.map((_, i) => `step-${i}`);

  return (
    <div style={{ display: 'flex', flexDirection: 'column', height: '100%' }}>
      <div style={{ fontSize: 13, fontWeight: 600, color: palette.textSecondary, marginBottom: 8, padding: '0 4px' }}>
        步骤 ({steps.length})
      </div>

      <div style={{ flex: 1, overflow: 'auto', paddingRight: 4 }}>
        <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={handleDragEnd}>
          <SortableContext items={ids} strategy={verticalListSortingStrategy}>
            {steps.map((step, i) => (
              <StepCard
                key={`step-${i}`}
                step={step}
                index={i}
                selected={selectedIndex === i}
                onSelect={() => onSelect(i)}
                onEdit={() => onEdit(i)}
                onDelete={() => onDelete(i)}
                onDuplicate={() => onDuplicate(i)}
              />
            ))}
          </SortableContext>
        </DndContext>
      </div>

      <Button
        type="dashed"
        icon={<PlusOutlined />}
        onClick={onAdd}
        block
        style={{ marginTop: 8 }}
      >
        添加步骤
      </Button>
    </div>
  );
};

export default StepOutline;
