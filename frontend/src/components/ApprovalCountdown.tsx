import React, { useEffect, useState } from 'react';
import { Tag } from 'antd';
import { ClockCircleOutlined } from '@ant-design/icons';
import { tintStyle } from '../theme';

function formatRemaining(ms: number): string {
  const totalSecs = Math.max(0, Math.floor(ms / 1000));
  const hrs = Math.floor(totalSecs / 3600);
  const mins = Math.floor((totalSecs % 3600) / 60);
  const secs = totalSecs % 60;
  if (hrs > 0) {
    return `${hrs}h ${String(mins).padStart(2, '0')}m ${String(secs).padStart(2, '0')}s`;
  }
  return `${mins}m ${String(secs).padStart(2, '0')}s`;
}

interface ApprovalCountdownProps {
  deadline?: string | null;
}

const ApprovalCountdown: React.FC<ApprovalCountdownProps> = ({ deadline }) => {
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!deadline) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [deadline]);

  if (!deadline) {
    return (
      <Tag bordered={false} style={tintStyle('gray')}>
        不限时
      </Tag>
    );
  }

  const targetMs = new Date(deadline).getTime();
  if (Number.isNaN(targetMs)) {
    return <span className="sm-mono">-</span>;
  }

  const remainingMs = targetMs - now;
  if (remainingMs <= 0) {
    return (
      <Tag icon={<ClockCircleOutlined />} bordered={false} style={tintStyle('red')} title="等待系统处理">
        已到期
      </Tag>
    );
  }

  const tone = remainingMs <= 5 * 60 * 1000 ? 'orange' : 'blue';
  return (
    <Tag icon={<ClockCircleOutlined />} bordered={false} style={tintStyle(tone)}>
      <span className="sm-mono">剩余 {formatRemaining(remainingMs)}</span>
    </Tag>
  );
};

export default ApprovalCountdown;
