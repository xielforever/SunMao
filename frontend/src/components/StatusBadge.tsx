import { Tag } from 'antd';
import type { BuildStatus } from '../types';

const statusConfig: Record<BuildStatus, { color: string; label: string }> = {
  pending: { color: 'default', label: '等待中' },
  running: { color: 'processing', label: '运行中' },
  success: { color: 'success', label: '成功' },
  failed: { color: 'error', label: '失败' },
  cancelled: { color: 'warning', label: '已取消' },
};

interface Props {
  status: BuildStatus | string;
}

const StatusBadge: React.FC<Props> = ({ status }) => {
  const cfg = statusConfig[status as BuildStatus] || { color: 'default', label: status };
  return <Tag color={cfg.color}>{cfg.label}</Tag>;
};

export default StatusBadge;
