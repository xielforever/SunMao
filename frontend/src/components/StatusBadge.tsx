import type { BuildStatus } from '../types';
import { semantic, tintStyle, type ToneName } from '../theme';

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

  return (
    <span
      style={{
        // 胶囊基础样式（圆角 / padding / 字重 / 语义色）统一由 tintStyle 提供
        ...tintStyle(cfg.tone),
        display: 'inline-flex',
        alignItems: 'center',
        gap: 6,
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
          background: semantic[cfg.tone].dot,
          flex: 'none',
        }}
      />
      {cfg.label}
    </span>
  );
};

export default StatusBadge;
