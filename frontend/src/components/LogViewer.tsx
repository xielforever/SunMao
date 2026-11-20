import React, { useEffect, useRef, useState, useMemo, useCallback } from 'react';
import type { LogEvent } from '../types';
import { renderAnsi, stripAnsi } from '../utils/ansi';
import { Input, Button, Space, Tooltip, Switch } from 'antd';
import { SearchOutlined, DownloadOutlined, FullscreenOutlined, FullscreenExitOutlined, ArrowUpOutlined, ArrowDownOutlined } from '@ant-design/icons';
import { palette, logTheme } from '../theme';

interface Props {
  lines: LogEvent[];
  autoScroll?: boolean;
  loading?: boolean;
  buildNumber?: number;
}

// 超过此行数启动截断保护
const TRUNCATE_THRESHOLD = 3000;
const TRUNCATE_KEEP = 2000;

const LogViewer: React.FC<Props> = ({ lines, autoScroll = true, loading, buildNumber }) => {
  const containerRef = useRef<HTMLDivElement>(null);
  const [search, setSearch] = useState('');
  const [showLineNumbers, setShowLineNumbers] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const [showAll, setShowAll] = useState(false);
  const [matchIdx, setMatchIdx] = useState(0);
  const matchRefs = useRef<(HTMLDivElement | null)[]>([]);

  const shouldTruncate = lines.length > TRUNCATE_THRESHOLD && !showAll;
  const displayedLines = useMemo(() => {
    if (shouldTruncate) {
      return lines.slice(-TRUNCATE_KEEP);
    }
    return lines;
  }, [lines, shouldTruncate, showAll]);

  // 搜索匹配索引
  const matchIndices = useMemo(() => {
    if (!search) return [];
    const indices: number[] = [];
    displayedLines.forEach((line, i) => {
      if ((line.data.content || line.event).toLowerCase().includes(search.toLowerCase())) {
        indices.push(i);
      }
    });
    return indices;
  }, [displayedLines, search]);

  const currentMatch = matchIndices[matchIdx] ?? -1;

  // 自动滚动
  useEffect(() => {
    if (autoScroll && containerRef.current && !search) {
      containerRef.current.scrollTop = containerRef.current.scrollHeight;
    }
  }, [displayedLines, autoScroll, search]);

  // 搜索跳转
  const scrollToMatch = useCallback((index: number) => {
    if (index < 0) return;
    const el = matchRefs.current[index];
    if (el) {
      el.scrollIntoView({ behavior: 'smooth', block: 'center' });
    }
  }, []);

  const handleSearchPrev = () => {
    if (matchIndices.length === 0) return;
    const next = (matchIdx - 1 + matchIndices.length) % matchIndices.length;
    setMatchIdx(next);
    scrollToMatch(matchIndices[next]);
  };

  const handleSearchNext = () => {
    if (matchIndices.length === 0) return;
    const next = (matchIdx + 1) % matchIndices.length;
    setMatchIdx(next);
    scrollToMatch(matchIndices[next]);
  };

  // 高亮关键词
  const highlightText = (text: string, keyword: string) => {
    if (!keyword) return text;
    const lower = text.toLowerCase();
    const keywordLower = keyword.toLowerCase();
    const parts: React.ReactNode[] = [];
    let lastIndex = 0;
    let idx = lower.indexOf(keywordLower, lastIndex);
    while (idx !== -1) {
      if (idx > lastIndex) {
        parts.push(text.slice(lastIndex, idx));
      }
      parts.push(<mark key={idx} style={{ background: logTheme.highlight, color: logTheme.bg, borderRadius: 2, padding: '0 1px' }}>{text.slice(idx, idx + keyword.length)}</mark>);
      lastIndex = idx + keyword.length;
      idx = lower.indexOf(keywordLower, lastIndex);
    }
    if (lastIndex < text.length) {
      parts.push(text.slice(lastIndex));
    }
    return parts.length > 0 ? parts : text;
  };

  // 下载
  const handleDownload = () => {
    const content = displayedLines.map((line) => {
      switch (line.event) {
        case 'build_started':
          return `═══ 构建开始 ═══\n`;
        case 'step_started':
          return `▶ [${line.data.step_name}] 开始执行\n`;
        case 'step_finished':
          return `${line.data.success ? '✓' : '✗'} [${line.data.step_name}] ${line.data.success ? '完成' : '失败'}\n`;
        case 'log':
          return line.data.content ? stripAnsi(line.data.content) + '\n' : '';
        case 'build_finished':
          return `═══ 构建${line.data.success ? '成功' : '失败'} ═══\n`;
        default:
          return '';
      }
    }).join('');
    const blob = new Blob([content], { type: 'text/plain;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `build-${buildNumber || 'log'}.log`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const renderLine = (line: LogEvent, idx: number) => {
    const isError = line.event === 'step_finished' && line.data.success === false;
    const isLog = line.event === 'log';

    let content: React.ReactNode;
    if (line.event === 'build_started') {
      content = <span style={{ color: palette.primaryHover }}>═══ 构建开始 ═══</span>;
    } else if (line.event === 'step_started') {
      content = <span style={{ color: palette.primaryHover }}>▶ [{line.data.step_name}] 开始执行</span>;
    } else if (line.event === 'step_finished') {
      content = (
        <span style={{ color: isError ? logTheme.error : logTheme.success }}>
          {line.data.success ? '✓' : '✗'} [{line.data.step_name}] {line.data.success ? '完成' : '失败'}
        </span>
      );
    } else if (line.event === 'log' && line.data.content) {
      // 搜索模式下用纯文本显示高亮；否则用 ANSI 彩色渲染
      if (search && line.data.content.toLowerCase().includes(search.toLowerCase())) {
        content = highlightText(line.data.content, search);
      } else {
        content = renderAnsi(line.data.content);
      }
    } else if (line.event === 'build_finished') {
      content = <span style={{ color: line.data.success ? logTheme.success : logTheme.error }}>═══ 构建{line.data.success ? '成功' : '失败'} ═══</span>;
    } else {
      content = line.data.content || '';
    }

    const isMatch = currentMatch === idx;
    const lineStyle: React.CSSProperties = {
      ...(isMatch ? { background: logTheme.highlightBg, borderRadius: 2 } : {}),
    };

    return (
      <div
        key={`${idx}-${line.event}`}
        ref={(el) => { matchRefs.current[idx] = el; }}
        style={lineStyle}
      >
        {showLineNumbers && isLog && (
          <span style={{ color: palette.textSecondary, marginRight: 12, userSelect: 'none', minWidth: 40, display: 'inline-block', textAlign: 'right', fontSize: 11 }}>
            {idx + 1}
          </span>
        )}
        {content}
      </div>
    );
  };

  const containerStyle: React.CSSProperties = {
    background: logTheme.bg,
    color: logTheme.text,
    fontFamily: 'var(--sm-font-mono)',
    fontSize: 13,
    lineHeight: 1.6,
    padding: fullscreen ? '20px 24px' : '16px 18px',
    borderRadius: fullscreen ? 0 : 14,
    border: !fullscreen ? '1px solid rgba(255, 255, 255, 0.08)' : undefined,
    boxShadow: !fullscreen ? 'inset 0 1px 3px rgba(0, 0, 0, 0.4)' : undefined,
    height: fullscreen ? 'calc(100vh - 32px)' : 480,
    overflow: 'auto',
    whiteSpace: 'pre-wrap',
    wordBreak: 'break-all',
    position: fullscreen ? 'fixed' as const : undefined,
    top: fullscreen ? 16 : undefined,
    left: fullscreen ? 16 : undefined,
    right: fullscreen ? 16 : undefined,
    zIndex: fullscreen ? 1000 : undefined,
  };

  return (
    <div>
      {/* 工具栏 */}
      <div style={{ marginBottom: 8, display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
        <Input
          size="small"
          placeholder="搜索日志..."
          prefix={<SearchOutlined />}
          allowClear
          style={{ width: 220 }}
          value={search}
          onChange={(e) => { setSearch(e.target.value); setMatchIdx(0); }}
        />
        {search && matchIndices.length > 0 && (
          <Space size={2}>
            <span style={{ fontSize: 12, color: palette.textSecondary }}>
              {matchIdx + 1}/{matchIndices.length}
            </span>
            <Button size="small" icon={<ArrowUpOutlined />} onClick={handleSearchPrev} />
            <Button size="small" icon={<ArrowDownOutlined />} onClick={handleSearchNext} />
          </Space>
        )}
        <Space size="small" style={{ marginLeft: 'auto' }}>
          <Tooltip title="行号">
            <Switch
              size="small"
              checked={showLineNumbers}
              onChange={setShowLineNumbers}
              checkedChildren="L#"
              unCheckedChildren="L#"
            />
          </Tooltip>
          {shouldTruncate && (
            <Button size="small" type="link" onClick={() => setShowAll(true)} style={{ color: palette.primaryHover, fontSize: 12 }}>
              显示全部 ({lines.length} 行)
            </Button>
          )}
          {showAll && lines.length > TRUNCATE_THRESHOLD && (
            <Button size="small" type="link" onClick={() => setShowAll(false)} style={{ color: palette.primaryHover, fontSize: 12 }}>
              收起（显示尾部 {TRUNCATE_KEEP} 行）
            </Button>
          )}
          <Tooltip title="下载日志">
            <Button size="small" icon={<DownloadOutlined />} onClick={handleDownload} />
          </Tooltip>
          <Tooltip title={fullscreen ? '退出全屏 (Esc)' : '全屏'}>
            <Button size="small" icon={fullscreen ? <FullscreenExitOutlined /> : <FullscreenOutlined />} onClick={() => setFullscreen(!fullscreen)} />
          </Tooltip>
        </Space>
      </div>

      {/* 日志内容 */}
      <div
        ref={containerRef}
        style={containerStyle}
        onKeyDown={(e) => { if (e.key === 'Escape') setFullscreen(false); }}
        tabIndex={0}
      >
        {displayedLines.length === 0 && (
          <span style={{ color: palette.textSecondary }}>{loading ? '加载中...' : '等待日志输出...'}</span>
        )}
        {displayedLines.map((line, i) => renderLine(line, i))}
      </div>
    </div>
  );
};

export default LogViewer;
