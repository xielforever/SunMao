import React, { useState } from 'react';
import { Modal, Input, Row, Col, Card, Typography, Empty } from 'antd';
import { SearchOutlined } from '@ant-design/icons';
import { STEP_TYPE_CONFIG, type StepTypeMeta } from '../utils/stepConfig';
import { palette } from '../theme';

const { Text } = Typography;

interface AddStepModalProps {
  open: boolean;
  onClose: () => void;
  onSelect: (type: string) => void;
}

/** 步骤类型卡片 */
const TypeCard: React.FC<{ meta: StepTypeMeta; onClick: () => void }> = ({ meta, onClick }) => (
  <Card
    hoverable
    size="small"
    onClick={onClick}
    style={{
      borderRadius: 12,
      border: `1px solid ${palette.glassBorder}`,
      background: palette.glassBg,
      cursor: 'pointer',
      height: '100%',
    }}
    bodyStyle={{ padding: '14px 12px', display: 'flex', alignItems: 'center', gap: 10 }}
  >
    <span style={{ color: meta.color, fontSize: 22, display: 'flex' }}>{meta.icon}</span>
    <div style={{ minWidth: 0 }}>
      <div style={{ fontSize: 14, fontWeight: 600, color: palette.textBase, lineHeight: 1.3 }}>
        {meta.title}
      </div>
      <div style={{ fontSize: 12, color: palette.textTertiary, lineHeight: 1.3, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
        <Text code style={{ fontSize: 11 }}>{meta.type}</Text> · {meta.summary.slice(0, 40)}...
      </div>
    </div>
  </Card>
);

const AddStepModal: React.FC<AddStepModalProps> = ({ open, onClose, onSelect }) => {
  const [search, setSearch] = useState('');

  const types = Object.values(STEP_TYPE_CONFIG);
  const filtered = search
    ? types.filter(t =>
        t.title.includes(search) || t.type.includes(search) || t.summary.includes(search)
      )
    : types;

  // Group by stage
  const grouped = filtered.reduce<Record<string, StepTypeMeta[]>>((acc, t) => {
    if (!acc[t.stage]) acc[t.stage] = [];
    acc[t.stage].push(t);
    return acc;
  }, {});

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
      width={560}
      destroyOnClose
    >
      <Input
        placeholder="搜索步骤类型..."
        prefix={<SearchOutlined />}
        allowClear
        value={search}
        onChange={(e) => setSearch(e.target.value)}
        style={{ marginBottom: 16 }}
      />

      {filtered.length === 0 ? (
        <Empty description="无匹配的步骤类型" />
      ) : (
        Object.entries(grouped).map(([stage, items]) => (
          <div key={stage} style={{ marginBottom: 16 }}>
            <Text type="secondary" style={{ fontSize: 12, marginBottom: 8, display: 'block' }}>{stage}</Text>
            <Row gutter={[8, 8]}>
              {items.map(meta => (
                <Col key={meta.type} xs={24} sm={12}>
                  <TypeCard meta={meta} onClick={() => handleSelect(meta.type)} />
                </Col>
              ))}
            </Row>
          </div>
        ))
      )}
    </Modal>
  );
};

export default AddStepModal;
