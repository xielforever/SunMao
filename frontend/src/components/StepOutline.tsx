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

  const style: React.CSSProperties = {
    transform: CSS.Transform.toString(transform),
    transition,
    opacity: isDragging ? 0.5 : 1,
    padding: '10px 12px',
    marginBottom: 6,
    borderRadius: tokens.radius,
    background: selected ? 'rgba(0, 113, 227, 0.08)' : palette.glassBg,
    border: `1px solid ${selected ? palette.primary : palette.glassBorder}`,
    cursor: 'pointer',
    display: 'flex',
    alignItems: 'center',
    gap: 8,
    position: 'relative',
    userSelect: 'none',
  };

  const config = STEP_TYPE_CONFIG[step.type];
  const iconColor = config?.color || palette.textSecondary;
  const summary = getStepSummary(step);

  return (
    <div
      ref={setNodeRef}
      style={style}
      onClick={onSelect}
      className="step-card"
    >
      {/* 拖拽把手 */}
      <span {...attributes} {...listeners} style={{ cursor: 'grab', color: palette.textTertiary, fontSize: 16, display: 'flex' }}>
        <MenuOutlined />
      </span>

      {/* 类型图标 */}
      <span style={{ color: iconColor, fontSize: 16, display: 'flex', width: 20, justifyContent: 'center' }}>
        {config?.icon || '?'}
      </span>

      {/* 步骤名 + 摘要 */}
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontSize: 13, fontWeight: 600, color: palette.textBase, lineHeight: 1.3 }}>
          {step.name || 'unnamed'}
        </div>
        <div style={{ fontSize: 11, color: palette.textTertiary, lineHeight: 1.3, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
          {summary}
        </div>
      </div>

      {/* 并行组标记 */}
      {'parallel_group' in step && step.parallel_group && (
        <Tag color="blue" style={{ fontSize: 10, lineHeight: '16px', padding: '0 4px', margin: 0 }}>
          {step.parallel_group}
        </Tag>
      )}

      {/* 操作按钮（hover 时显示） */}
      <Space size={2} className="step-actions" style={{ display: 'none' }}>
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
