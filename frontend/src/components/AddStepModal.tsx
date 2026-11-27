import React, { useState } from 'react';
import { Modal, Input, Row, Col, Typography, Empty } from 'antd';
import { SearchOutlined } from '@ant-design/icons';
import { STEP_TYPE_CONFIG, type StepTypeMeta } from '../utils/stepConfig';
import { palette, tokens } from '../theme';

const { Text } = Typography;

interface AddStepModalProps {
  open: boolean;
  onClose: () => void;
  onSelect: (type: string) => void;
}

/** 步骤类型卡片 — Apple 毛玻璃风格 */
const TypeCard: React.FC<{ meta: StepTypeMeta; onClick: () => void }> = ({ meta, onClick }) => {
  // 步骤类型色作为左侧装饰条
  const accentColor = meta.color;

  return (
    <div
      onClick={onClick}
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 14,
        padding: '14px 16px',
        borderRadius: tokens.radius,
        background: palette.glassBg,
        backdropFilter: tokens.blur,
        WebkitBackdropFilter: tokens.blur,
        border: `1px solid ${palette.glassBorder}`,
        boxShadow: tokens.shadowSm,
        cursor: 'pointer',
        transition: 'all 0.2s ease',
        position: 'relative',
        overflow: 'hidden',
        height: '100%',
      }}
      onMouseEnter={(e) => {
        e.currentTarget.style.background = palette.glassBgStrong;
        e.currentTarget.style.borderColor = accentColor + '55';
        e.currentTarget.style.boxShadow = `0 2px 12px ${accentColor}22`;
      }}
      onMouseLeave={(e) => {
        e.currentTarget.style.background = palette.glassBg;
        e.currentTarget.style.borderColor = palette.glassBorder;
        e.currentTarget.style.boxShadow = tokens.shadowSm;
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

      {/* 图标圆形容器 */}
      <div
        style={{
          width: 40,
          height: 40,
          borderRadius: '50%',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          background: `${accentColor}14`,
          color: accentColor,
          fontSize: 20,
          flexShrink: 0,
        }}
      >
        {meta.icon}
      </div>

      {/* 文本 */}
      <div style={{ flex: 1, minWidth: 0 }}>
        <div
          style={{
            fontSize: 14,
            fontWeight: 600,
            color: palette.textBase,
            lineHeight: 1.3,
            marginBottom: 2,
          }}
        >
          {meta.title}
        </div>
        <div
          style={{
            fontSize: 12,
            color: palette.textTertiary,
            lineHeight: 1.4,
            display: 'flex',
            alignItems: 'center',
            gap: 6,
          }}
        >
          <Text
            code
            style={{
              fontSize: 10,
              color: accentColor,
              background: `${accentColor}0d`,
              border: 'none',
              padding: '0 4px',
              borderRadius: 4,
            }}
          >
            {meta.type}
          </Text>
          <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
            {meta.summary}
          </span>
        </div>
      </div>
    </div>
  );
};

const AddStepModal: React.FC<AddStepModalProps> = ({ open, onClose, onSelect }) => {
  const [search, setSearch] = useState('');

  const types = Object.values(STEP_TYPE_CONFIG);
  const filtered = search
    ? types.filter(t =>
        t.title.includes(search) || t.type.includes(search) || t.summary.includes(search)
      )
    : types;

  // 按阶段分组（保留已知顺序并兜底展示新增阶段，如部署 / 语法 / DSL）
  const stageOrder = ['基础', '阶段一', '阶段二', '阶段三', '阶段四', '部署', '语法', 'DSL'];
  const grouped = filtered.reduce<Record<string, StepTypeMeta[]>>((acc, t) => {
    const stage = t.stage;
    if (!acc[stage]) acc[stage] = [];
    acc[stage].push(t);
    return acc;
  }, {});
  const orderedStages = [
    ...stageOrder.filter(s => grouped[s]),
    ...Object.keys(grouped).filter(s => !stageOrder.includes(s)),
  ];

  const handleSelect = (type: string) => {
    onSelect(type);
    onClose();
  };

  return (
    <Modal
      title="选择步骤类型"
      open={open}
      onCancel={onClose}
      footer={null}
      width={600}
      destroyOnClose
      style={{ top: 60 }}
    >
      <Input
        placeholder="搜索步骤类型..."
        prefix={<SearchOutlined style={{ color: palette.textTertiary }} />}
        allowClear
        value={search}
        onChange={(e) => setSearch(e.target.value)}
        variant="borderless"
        style={{
          background: 'rgba(0,0,0,0.04)',
          borderRadius: tokens.radiusSm,
          padding: '6px 12px',
          marginBottom: tokens.space.lg,
          fontSize: 14,
        }}
      />

      {filtered.length === 0 ? (
        <Empty
          description={
            <span style={{ color: palette.textTertiary }}>无匹配的步骤类型</span>
          }
          style={{ padding: '40px 0' }}
        />
      ) : (
        <div style={{ maxHeight: 480, overflow: 'auto', marginRight: -4, paddingRight: 4 }}>
          {orderedStages.map(stage => (
            <div key={stage} style={{ marginBottom: tokens.space.lg }}>
              <div
                style={{
                  fontSize: 11,
                  fontWeight: 600,
                  color: palette.textTertiary,
                  textTransform: 'uppercase',
                  letterSpacing: '0.06em',
                  marginBottom: 10,
                  paddingLeft: 2,
                }}
              >
                {stage}
              </div>
              <Row gutter={[10, 10]}>
                {grouped[stage].map(meta => (
                  <Col key={meta.type} xs={24} sm={12}>
                    <TypeCard meta={meta} onClick={() => handleSelect(meta.type)} />
                  </Col>
                ))}
              </Row>
            </div>
          ))}
        </div>
      )}
    </Modal>
  );
};

export default AddStepModal;
