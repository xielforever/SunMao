import type { BuildStatus } from '../types';
import { semantic, type ToneName } from '../theme';

// 状态 → Apple 语义色调 + 文案
const statusConfig: Record<BuildStatus, { tone: ToneName; label: string; pulse?: boolean }> = {
  pending: { tone: 'gray', label: '等待中' },
  running: { tone: 'blue', label: '运行中', pulse: true },
  success: { tone: 'green', label: '成功' },
  failed: { tone: 'red', label: '失败' },
  cancelled: { tone: 'gray', label: '已取消' },
  waiting: { tone: 'yellow', label: '待审批', pulse: true },
};

interface Props {
  status: BuildStatus | string;
}

const StatusBadge: React.FC<Props> = ({ status }) => {
  const cfg = statusConfig[status as BuildStatus] || { tone: 'gray' as ToneName, label: status };
  const c = semantic[cfg.tone];

  return (
    <span
      style={{
        display: 'inline-flex',
        alignItems: 'center',
        gap: 6,
        padding: '2px 10px',
        borderRadius: 999,
        background: c.bg,
        color: c.color,
        fontWeight: 500,
        fontSize: 13,
        lineHeight: '20px',
        whiteSpace: 'nowrap',
      }}
    >
      <span
        className={cfg.pulse ? 'sm-dot-pulse' : undefined}
        style={{
          width: 7,
          height: 7,
          borderRadius: '50%',
          background: c.dot,
          flex: 'none',
        }}
      />
      {cfg.label}
    </span>
  );
};

export default StatusBadge;
