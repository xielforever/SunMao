import React, { useEffect, useRef } from 'react';
import type { LogEvent } from '../types';

interface Props {
  lines: LogEvent[];
  autoScroll?: boolean;
}

const LogViewer: React.FC<Props> = ({ lines, autoScroll = true }) => {
  const containerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (autoScroll && containerRef.current) {
      containerRef.current.scrollTop = containerRef.current.scrollHeight;
    }
  }, [lines, autoScroll]);

  return (
    <div
      ref={containerRef}
      style={{
        background: '#1e1e1e',
        color: '#d4d4d4',
        fontFamily: "'JetBrains Mono', 'Fira Code', 'Consolas', monospace",
        fontSize: 13,
        lineHeight: 1.6,
        padding: '12px 16px',
        borderRadius: 6,
        height: 480,
        overflow: 'auto',
        whiteSpace: 'pre-wrap',
        wordBreak: 'break-all',
      }}
    >
      {lines.length === 0 && (
        <span style={{ color: '#666' }}>等待日志输出...</span>
      )}
      {lines.map((line, i) => {
        const isStep = line.event === 'step_started' || line.event === 'step_finished';
        const isError = line.event === 'step_finished' && line.data.success === false;
        return (
          <div key={i} style={{ color: isError ? '#f48771' : isStep ? '#569cd6' : '#d4d4d4' }}>
            {line.event === 'step_started' && `▶ [${line.data.step_name}] 开始执行`}
            {line.event === 'step_finished' &&
              `${line.data.success ? '✓' : '✗'} [${line.data.step_name}] ${line.data.success ? '完成' : '失败'}`}
            {line.event === 'log' && line.data.content}
            {line.event === 'build_finished' && `═══ 构建${line.data.success ? '成功' : '失败'} ═══`}
          </div>
        );
      })}
    </div>
  );
};

export default LogViewer;
