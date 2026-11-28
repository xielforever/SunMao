import React from 'react';
import { Link } from 'react-router-dom';
import { Tooltip, Typography } from 'antd';
import dayjs from 'dayjs';
import StatusBadge from './StatusBadge';
import type { LastBuildSummary } from '../types';

interface Props {
  build?: LastBuildSummary | null;
}

/** 管道列表中的「最近构建」单元格 */
const LastBuildCell: React.FC<Props> = ({ build }) => {
  if (build === undefined) {
    return <Typography.Text type="secondary">—</Typography.Text>;
  }
  if (build === null) {
    return <Typography.Text type="secondary">从未构建</Typography.Text>;
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
      <Link
        to={`/builds/${build.id}`}
        style={{ display: 'inline-flex', alignItems: 'center', gap: 6, width: 'fit-content' }}
      >
        <StatusBadge status={build.status} />
        <span className="sm-mono">#{build.number}</span>
      </Link>
      <Tooltip title={dayjs(build.created_at).format('YYYY-MM-DD HH:mm:ss')}>
        <Typography.Text type="secondary" style={{ fontSize: 12, width: 'fit-content' }}>
          {dayjs(build.created_at).fromNow()}
        </Typography.Text>
      </Tooltip>
    </div>
  );
};

export default LastBuildCell;
