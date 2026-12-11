import React, { useEffect, useRef, useState, useMemo, useCallback } from 'react';
import type { BuildStep, LogEvent } from '../types';
import { parseAnsi, renderAnsi, stripAnsi } from '../utils/ansi';
import { Input, Button, Space, Tooltip, Switch, Tag } from 'antd';
import {
  SearchOutlined,
  DownloadOutlined,
  FullscreenOutlined,
  FullscreenExitOutlined,
  ArrowUpOutlined,
  ArrowDownOutlined,
  CopyOutlined,
  CheckOutlined,
  ExclamationCircleOutlined,
  VerticalAlignBottomOutlined,
  CheckCircleFilled,
  CloseCircleFilled,
  SyncOutlined,
  MinusCircleOutlined,
  ClockCircleOutlined,
} from '@ant-design/icons';
import dayjs from 'dayjs';
import { palette, logTheme, semantic, tokens } from '../theme';

interface Props {
  lines: LogEvent[];
  steps?: BuildStep[];
  focusedStep?: string | null;
  onClearFocusStep?: () => void;
  buildStartedAt?: string | null;
  isRunning?: boolean;
  autoScroll?: boolean;
  loading?: boolean;
  buildNumber?: number;
  /** 填满父级剩余高度，由日志区自己滚动 */
  fill?: boolean;
}

type LogLevel = 'error' | 'warn' | 'success' | 'muted' | 'info';
type LevelFilter = 'all' | 'error' | 'warn_error' | 'hide_skipped';

interface ParsedLogLine {
  raw: string;
  clean: string;
  level: LogLevel;
  dtText: string;
}

interface StepLogGroup {
  stepName: string;
  stepType: string;
  stepOrder: number;
  status: string;
  startedAt: string | null;
  finishedAt: string | null;
  iterations: number;
  lines: ParsedLogLine[];
}

interface SearchTarget {
  stepName: string;
  anchorId: string;
}

type HighlightInstance = { priority: number };
type HighlightRegistryLike = {
  clear: () => void;
  set: (name: string, highlight: HighlightInstance) => void;
};
type HighlightCtor = new (...ranges: Range[]) => HighlightInstance;

const TRUNCATE_THRESHOLD_LINES = 5000;
const COLLAPSE_SUCCESS_THRESHOLD = 50;

function getHighlightSupport(): {
  supported: boolean;
  registry?: HighlightRegistryLike;
  HighlightClass?: HighlightCtor;
} {
  const g = globalThis as unknown as {
    CSS?: { highlights?: HighlightRegistryLike };
    Highlight?: HighlightCtor;
  };
  if (g.CSS?.highlights && typeof g.Highlight === 'function') {
    return {
      supported: true,
      registry: g.CSS.highlights,
      HighlightClass: g.Highlight,
    };
  }
  return { supported: false };
}

function classifyLogLine(cleanText: string, stepStatus: string): LogLevel {
  if (stepStatus === 'skipped' || cleanText.startsWith('⊘')) {
    return 'muted';
  }
  if (
    /(\[ERROR\]|^ERROR\b|^\s*error(\[\w+\])?:|\bfatal:|panic:|Failures:|--- FAIL:|Script FAILED|exit code [1-9]|\bFAILED\b)/i.test(
      cleanText
    )
  ) {
    return 'error';
  }
  if (/(\[WARNING\]|\[WARN\]|^\s*warn(ing)?[:\s])/i.test(cleanText)) {
    return 'warn';
  }
  if (
    /(--- PASS:|BUILD SUCCESS|Completed successfully|All checks passed|Status matched expected|Rollout complete)/i.test(
      cleanText
    )
  ) {
    return 'success';
  }
  return 'info';
}

function formatDeltaSecs(secs: number | null): string {
  if (secs === null || Number.isNaN(secs)) return '';
  const clamped = Math.max(0, secs);
  if (clamped >= 60) {
    const m = Math.floor(clamped / 60);
    const s = Math.floor(clamped % 60);
    return `+${m}m${String(s).padStart(2, '0')}s`;
  }
  return `+${clamped.toFixed(1)}s`;
}

function formatStepDuration(startedAt: string | null, finishedAt: string | null): string {
  if (!startedAt) return '';
  const end = finishedAt ? dayjs(finishedAt) : dayjs();
  const secs = Math.max(0, end.diff(dayjs(startedAt), 'second'));
  if (secs >= 60) return `${Math.floor(secs / 60)}m${secs % 60}s`;
  return `${secs}s`;
}

function splitContentLines(content: string): string[] {
  const normalized = content.replace(/\r\n/g, '\n');
  const trimmedTrailing = normalized.endsWith('\n') ? normalized.slice(0, -1) : normalized;
  if (trimmedTrailing.length === 0) return [];
  return trimmedTrailing.split('\n');
}

function renderStatusGlyph(status: string) {
  switch (status) {
    case 'success':
      return <CheckCircleFilled style={{ color: logTheme.success }} />;
    case 'failed':
      return <CloseCircleFilled style={{ color: logTheme.error }} />;
    case 'running':
    case 'waiting':
      return <SyncOutlined spin style={{ color: palette.primaryHover }} />;
    case 'skipped':
      return <MinusCircleOutlined style={{ color: logTheme.textMuted }} />;
    default:
      return <ClockCircleOutlined style={{ color: logTheme.textMuted }} />;
  }
}

function lineTextColor(level: LogLevel): string | undefined {
  switch (level) {
    case 'error':
      return logTheme.error;
    case 'warn':
      return logTheme.warning;
    case 'muted':
      return logTheme.textMuted;
    default:
      return undefined;
  }
}

function renderAnsiWithFallbackHighlight(raw: string, keyword: string): React.ReactNode {
  const segments = parseAnsi(raw);
  if (!keyword) {
    return segments.map((seg, i) => (
      <span
        key={i}
        style={{
          fontWeight: seg.bold ? 700 : undefined,
          color: seg.color,
          backgroundColor: seg.bg,
        }}
      >
        {seg.text}
      </span>
    ));
  }
  const kwLower = keyword.toLowerCase();
  return segments.map((seg, i) => {
    const segLower = seg.text.toLowerCase();
    let idx = segLower.indexOf(kwLower);
    if (idx === -1) {
      return (
        <span
          key={i}
          style={{
            fontWeight: seg.bold ? 700 : undefined,
            color: seg.color,
            backgroundColor: seg.bg,
          }}
        >
          {seg.text}
        </span>
      );
    }
    const parts: React.ReactNode[] = [];
    let last = 0;
    while (idx !== -1) {
      if (idx > last) parts.push(seg.text.slice(last, idx));
      parts.push(
        <mark
          key={`${i}-${idx}`}
          style={{
            background: logTheme.highlight,
            color: logTheme.bg,
            borderRadius: 2,
            padding: '0 1px',
          }}
        >
          {seg.text.slice(idx, idx + keyword.length)}
        </mark>
      );
      last = idx + keyword.length;
      idx = segLower.indexOf(kwLower, last);
    }
    if (last < seg.text.length) parts.push(seg.text.slice(last));
    return (
      <span
        key={i}
        style={{
          fontWeight: seg.bold ? 700 : undefined,
          color: seg.color,
          backgroundColor: seg.bg,
        }}
      >
        {parts}
      </span>
    );
  });
}

const LogViewer: React.FC<Props> = ({
  lines,
  steps,
  focusedStep = null,
  onClearFocusStep,
  buildStartedAt = null,
  isRunning = false,
  autoScroll = true,
  loading,
  buildNumber,
  fill = false,
}) => {
  const viewportRef = useRef<HTMLDivElement>(null);
  const [search, setSearch] = useState('');
  const [matchIdx, setMatchIdx] = useState(0);
  const [levelFilter, setLevelFilter] = useState<LevelFilter>('all');
  const [showLineNumbers, setShowLineNumbers] = useState(true);
  const [showTimestamps, setShowTimestamps] = useState(true);
  const [wrapLines, setWrapLines] = useState(true);
  const [fullscreen, setFullscreen] = useState(false);
  const [followBottom, setFollowBottom] = useState(autoScroll);
  const [anchoredId, setAnchoredId] = useState<string | null>(null);
  const [copiedStep, setCopiedStep] = useState<string | null>(null);
  const [showAllLines, setShowAllLines] = useState(false);
  const [manualOpenMap, setManualOpenMap] = useState<Record<string, boolean>>({});
  const [, setToggleEpoch] = useState(0);

  const highlightSupport = useMemo(() => getHighlightSupport(), []);

  // 按步骤聚合真实文本行
  const stepGroups = useMemo<StepLogGroup[]>(() => {
    const map = new Map<string, StepLogGroup>();
    const orderList: StepLogGroup[] = [];

    const buildStartMs = buildStartedAt ? dayjs(buildStartedAt).valueOf() : null;

    const getOrCreateGroup = (
      stepName: string,
      stepType = 'step',
      stepOrder = orderList.length,
      status = 'pending',
      startedAt: string | null = null,
      finishedAt: string | null = null
    ): StepLogGroup => {
      const existing = map.get(stepName);
      if (existing) return existing;
      const created: StepLogGroup = {
        stepName,
        stepType,
        stepOrder,
        status,
        startedAt,
        finishedAt,
        iterations: 0,
        lines: [],
      };
      map.set(stepName, created);
      orderList.push(created);
      return created;
    };

    if (steps && steps.length > 0) {
      for (const s of steps) {
        getOrCreateGroup(
          s.step_name,
          s.step_type,
          s.step_order,
          s.status,
          s.started_at,
          s.finished_at
        );
      }
    }

    for (const ev of lines) {
      const stepName = ev.data.step_name || (ev.event === 'build_started' || ev.event === 'build_finished' ? '' : 'output');
      if (!stepName) continue;

      const group = getOrCreateGroup(stepName, 'step', ev.data.step_order ?? orderList.length);
      if (ev.event === 'step_started') {
        if (group.status === 'pending') group.status = 'running';
      } else if (ev.event === 'step_skipped') {
        group.status = 'skipped';
        if (group.lines.length === 0) {
          group.lines.push({
            raw: `⊘ [${stepName}] 已跳过`,
            clean: `⊘ [${stepName}] 已跳过`,
            level: 'muted',
            dtText:
              buildStartMs && group.startedAt
                ? formatDeltaSecs((dayjs(group.startedAt).valueOf() - buildStartMs) / 1000)
                : '',
          });
        }
      } else if (ev.event === 'step_waiting') {
        group.status = 'waiting';
      } else if (ev.event === 'step_finished') {
        if (group.status === 'pending' || group.status === 'running') {
          group.status = ev.data.success ? 'success' : 'failed';
        }
      } else if (ev.event === 'log' && ev.data.content) {
        const split = splitContentLines(ev.data.content);
        const stepOffsetSecs =
          buildStartMs && group.startedAt
            ? (dayjs(group.startedAt).valueOf() - buildStartMs) / 1000
            : buildStartMs && ev.receivedAt
              ? (ev.receivedAt - buildStartMs) / 1000
              : null;
        const dt = formatDeltaSecs(stepOffsetSecs);
        for (const rawLine of split) {
          const clean = stripAnsi(rawLine);
          if (clean.startsWith('── 迭代 #')) {
            group.iterations += 1;
          }
          group.lines.push({
            raw: rawLine,
            clean,
            level: classifyLogLine(clean, group.status),
            dtText: dt,
          });
        }
      }
    }

    // 对已跳过但尚无日志行记录的步骤补一条直观说明
    for (const group of orderList) {
      if (group.status === 'skipped' && group.lines.length === 0) {
        group.lines.push({
          raw: `⊘ [${group.stepName}] 已跳过`,
          clean: `⊘ [${group.stepName}] 已跳过`,
          level: 'muted',
          dtText: '',
        });
      }
    }

    return orderList;
  }, [steps, lines, buildStartedAt]);

  const errorStats = useMemo(() => {
    let errorCount = 0;
    let firstErrorTarget: SearchTarget | null = null;
    for (const g of stepGroups) {
      g.lines.forEach((l, idx) => {
        if (l.level === 'error') {
          errorCount += 1;
          if (!firstErrorTarget) {
            firstErrorTarget = {
              stepName: g.stepName,
              anchorId: `${g.stepName}-L${idx + 1}`,
            };
          }
        }
      });
    }
    return { errorCount, firstErrorTarget };
  }, [stepGroups]);

  const lineMatchesFilter = useCallback(
    (line: ParsedLogLine): boolean => {
      if (levelFilter === 'error') return line.level === 'error';
      if (levelFilter === 'warn_error') return line.level === 'error' || line.level === 'warn';
      return true;
    },
    [levelFilter]
  );

  // 应用步骤聚焦 & 级别过滤
  const visibleGroups = useMemo(() => {
    return stepGroups
      .filter((g) => {
        if (focusedStep && g.stepName !== focusedStep) return false;
        if (levelFilter === 'hide_skipped' && g.status === 'skipped') return false;
        if (levelFilter === 'error' || levelFilter === 'warn_error') {
          return g.lines.some(lineMatchesFilter);
        }
        return true;
      })
      .map((g) => {
        const indexedLines = g.lines
          .map((line, idx) => ({ line, stepLineNum: idx + 1, anchorId: `${g.stepName}-L${idx + 1}` }))
          .filter((item) => lineMatchesFilter(item.line));
        return { ...g, indexedLines };
      });
  }, [stepGroups, focusedStep, levelFilter, lineMatchesFilter]);

  const totalVisibleLines = useMemo(
    () => visibleGroups.reduce((acc, g) => acc + g.indexedLines.length, 0),
    [visibleGroups]
  );

  // 计算搜索命中清单（用于计数、上下跳转与自动展开对应 <details>）
  const searchTargets = useMemo<SearchTarget[]>(() => {
    const q = search.trim().toLowerCase();
    if (!q) return [];
    const targets: SearchTarget[] = [];
    for (const g of visibleGroups) {
      for (const item of g.indexedLines) {
        const hay = item.line.clean.toLowerCase();
        let pos = hay.indexOf(q);
        while (pos !== -1) {
          targets.push({ stepName: g.stepName, anchorId: item.anchorId });
          pos = hay.indexOf(q, pos + q.length);
        }
      }
    }
    return targets;
  }, [visibleGroups, search]);

  const isGroupOpen = useCallback(
    (g: StepLogGroup & { indexedLines: { anchorId: string }[] }): boolean => {
      if (Object.prototype.hasOwnProperty.call(manualOpenMap, g.stepName)) {
        return manualOpenMap[g.stepName];
      }
      if (focusedStep === g.stepName) return true;
      if (g.status === 'failed' || g.status === 'running' || g.status === 'waiting') return true;
      if (g.status === 'skipped' || g.status === 'pending') return false;
      if (levelFilter === 'error' || levelFilter === 'warn_error') return true;
      return g.indexedLines.length <= COLLAPSE_SUCCESS_THRESHOLD;
    },
    [manualOpenMap, focusedStep, levelFilter]
  );

  const allExpanded =
    visibleGroups.length > 0 && visibleGroups.every((g) => isGroupOpen(g));

  // 使用 TreeWalker + CSS Custom Highlight API 保留 ANSI span 颜色并高亮命中词
  useEffect(() => {
    if (!highlightSupport.supported || !highlightSupport.registry || !highlightSupport.HighlightClass) {
      return;
    }
    const { registry, HighlightClass } = highlightSupport;
    registry.clear();

    const root = viewportRef.current;
    const q = search.trim();
    if (!root || !q) return;

    const qLower = q.toLowerCase();
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const allRanges: Range[] = [];
    let current = walker.nextNode();
    while (current) {
      const parentEl = current.parentElement;
      if (parentEl && parentEl.closest('.sm-log-text') && current.nodeValue) {
        const textLower = current.nodeValue.toLowerCase();
        let pos = textLower.indexOf(qLower);
        while (pos !== -1) {
          const range = new Range();
          range.setStart(current, pos);
          range.setEnd(current, pos + q.length);
          allRanges.push(range);
          pos = textLower.indexOf(qLower, pos + q.length);
        }
      }
      current = walker.nextNode();
    }

    if (allRanges.length === 0) return;
    const baseHighlight = new HighlightClass(...allRanges);
    baseHighlight.priority = 0;
    registry.set('sm-log-search', baseHighlight);

    const safeIdx = Math.min(matchIdx, allRanges.length - 1);
    const activeHighlight = new HighlightClass(allRanges[safeIdx]);
    activeHighlight.priority = 1;
    registry.set('sm-log-search-active', activeHighlight);

    return () => {
      registry.clear();
    };
  }, [highlightSupport, search, matchIdx, visibleGroups, showAllLines, manualOpenMap]);

  // 监听原生 toggle（包括浏览器 Ctrl+F 自动揭开 <details>）保持状态同步（toggle 不冒泡，须用 capture: true）
  useEffect(() => {
    const root = viewportRef.current;
    if (!root) return;
    const handleCaptureToggle = (event: Event) => {
      const target = event.target;
      if (target instanceof HTMLDetailsElement && target.dataset.stepName) {
        const stepName = target.dataset.stepName;
        const openState = target.open;
        setManualOpenMap((prev) =>
          prev[stepName] === openState ? prev : { ...prev, [stepName]: openState }
        );
        setToggleEpoch((n) => n + 1);
      }
    };
    root.addEventListener('toggle', handleCaptureToggle, { capture: true });
    return () => root.removeEventListener('toggle', handleCaptureToggle, { capture: true });
  }, []);

  // 智能贴底：仅当处于跟随态、无搜索/锚点锁定且构建在运行时滚动到底部
  useEffect(() => {
    if (!followBottom || !isRunning || search.trim() || anchoredId) return;
    const el = viewportRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [lines.length, followBottom, isRunning, search, anchoredId]);

  // Focused step 变化时平滑展开并滚动到位
  useEffect(() => {
    if (!focusedStep) return;
    setManualOpenMap((prev) => ({ ...prev, [focusedStep]: true }));
    requestAnimationFrame(() => {
      const el = document.getElementById(`sm-step-${focusedStep}`);
      el?.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
    });
  }, [focusedStep]);

  const jumpToTarget = useCallback((target: SearchTarget) => {
    setManualOpenMap((prev) => ({ ...prev, [target.stepName]: true }));
    setAnchoredId(target.anchorId);
    setFollowBottom(false);
    requestAnimationFrame(() => {
      const lineEl = document.getElementById(target.anchorId);
      lineEl?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    });
  }, []);

  const handleSearchPrev = () => {
    if (searchTargets.length === 0) return;
    const next = (matchIdx - 1 + searchTargets.length) % searchTargets.length;
    setMatchIdx(next);
    jumpToTarget(searchTargets[next]);
  };

  const handleSearchNext = () => {
    if (searchTargets.length === 0) return;
    const next = (matchIdx + 1) % searchTargets.length;
    setMatchIdx(next);
    jumpToTarget(searchTargets[next]);
  };

  const handleJumpFirstError = () => {
    if (!errorStats.firstErrorTarget) return;
    setLevelFilter('all');
    onClearFocusStep?.();
    jumpToTarget(errorStats.firstErrorTarget);
  };

  const handleToggleAll = () => {
    const nextOpen = !allExpanded;
    const nextMap: Record<string, boolean> = {};
    for (const g of visibleGroups) {
      nextMap[g.stepName] = nextOpen;
    }
    setManualOpenMap((prev) => ({ ...prev, ...nextMap }));
  };

  const handleCopyStep = (group: StepLogGroup) => {
    const text = group.lines.map((l) => l.clean).join('\n');
    navigator.clipboard?.writeText(text).catch(() => {});
    setCopiedStep(group.stepName);
    setTimeout(() => setCopiedStep((cur) => (cur === group.stepName ? null : cur)), 1500);
  };

  const handleDownload = () => {
    const content = stepGroups
      .map((g) => {
        const dur = formatStepDuration(g.startedAt, g.finishedAt);
        const header = `=== [${g.stepName}] (${g.stepType}, ${g.status}${dur ? `, ${dur}` : ''}) ===`;
        const body = g.lines.map((l) => `${l.dtText ? `${l.dtText} ` : ''}${l.clean}`).join('\n');
        return `${header}\n${body}`;
      })
      .join('\n\n');
    const blob = new Blob([content], { type: 'text/plain;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `build-${buildNumber || 'log'}.log`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const handleViewportScroll = () => {
    const el = viewportRef.current;
    if (!el) return;
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 32;
    setFollowBottom(nearBottom);
  };

  const shouldTruncate = totalVisibleLines > TRUNCATE_THRESHOLD_LINES && !showAllLines;
  let globalLineCounter = 0;

  const containerStyle: React.CSSProperties = {
    background: logTheme.bg,
    color: logTheme.text,
    fontFamily: 'var(--sm-font-mono)',
    fontSize: tokens.fontSize.sm,
    lineHeight: 1.65,
    padding: fullscreen ? `${tokens.space.md}px 20px` : '12px',
    borderRadius: fullscreen ? 0 : tokens.radius,
    border: `1px solid ${logTheme.border}`,
    boxShadow: logTheme.shadowInset,
    height: fullscreen ? 'calc(100vh - 96px)' : fill ? 'auto' : 540,
    flex: fill && !fullscreen ? 1 : undefined,
    minHeight: fill && !fullscreen ? 0 : undefined,
    overflow: 'auto',
  };

  const wrapperStyle: React.CSSProperties = fullscreen
    ? {
        position: 'fixed',
        inset: 0,
        zIndex: 1050,
        background: logTheme.backdropFullscreen,
        padding: tokens.space.md,
        display: 'flex',
        flexDirection: 'column',
        gap: tokens.space.sm,
      }
    : fill
      ? {
          display: 'flex',
          flexDirection: 'column',
          flex: 1,
          minHeight: 0,
          height: '100%',
        }
      : {};

  return (
    <div style={wrapperStyle}>
      {/* 主搜索与级别过滤行 */}
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: tokens.space.sm,
          flexWrap: 'wrap',
          marginBottom: tokens.space.sm,
        }}
      >
        <Input
          size="small"
          placeholder="搜索日志（保留 ANSI 色彩，支持上下跳转）"
          prefix={<SearchOutlined />}
          allowClear
          style={{ flex: '1 1 160px', width: 'auto', maxWidth: 280, minWidth: 0 }}
          value={search}
          onChange={(e) => {
            setSearch(e.target.value);
            setMatchIdx(0);
          }}
        />
        {search.trim() && (
          <Space size={tokens.space.xs}>
            <span
              className="sm-mono"
              style={{
                fontSize: tokens.fontSize.xs,
                color: fullscreen ? logTheme.textSecondary : palette.textSecondary,
              }}
            >
              {searchTargets.length > 0 ? `${Math.min(matchIdx + 1, searchTargets.length)}/${searchTargets.length}` : '0/0'}
            </span>
            <Button size="small" icon={<ArrowUpOutlined />} onClick={handleSearchPrev} disabled={searchTargets.length === 0} />
            <Button size="small" icon={<ArrowDownOutlined />} onClick={handleSearchNext} disabled={searchTargets.length === 0} />
          </Space>
        )}

        <Space size={4} wrap>
          {(
            [
              { key: 'all', label: '全部' },
              {
                key: 'error',
                label: errorStats.errorCount > 0 ? `仅 Error (${errorStats.errorCount})` : '仅 Error',
              },
              { key: 'warn_error', label: 'Warn+Error' },
              { key: 'hide_skipped', label: '隐藏已跳过' },
            ] as const
          ).map((opt) => (
            <Button
              key={opt.key}
              size="small"
              type={levelFilter === opt.key ? 'primary' : 'default'}
              onClick={() => {
                setLevelFilter(opt.key);
                setMatchIdx(0);
              }}
            >
              {opt.label}
            </Button>
          ))}
        </Space>

        {errorStats.firstErrorTarget && (
          <Button
            size="small"
            danger
            icon={<ExclamationCircleOutlined />}
            onClick={handleJumpFirstError}
          >
            定位首个错误
          </Button>
        )}

        {focusedStep && onClearFocusStep && (
          <Tag
            closable
            onClose={onClearFocusStep}
            color="processing"
            style={{ margin: 0 }}
          >
            仅看步骤: {focusedStep}
          </Tag>
        )}
      </div>

      {/* 视图开关与折叠/贴底工具行 */}
      <div
        style={{
          marginBottom: 10,
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 10,
          flexWrap: 'wrap',
          fontSize: tokens.fontSize.xs,
          color: fullscreen ? logTheme.textSecondary : palette.textSecondary,
        }}
      >
        <Space size="middle" wrap>
          <Space size={6}>
            <Switch size="small" checked={showLineNumbers} onChange={setShowLineNumbers} />
            <span>行号 (#L)</span>
          </Space>
          <Space size={6}>
            <Switch size="small" checked={showTimestamps} onChange={setShowTimestamps} />
            <span>时间戳 (+Δt)</span>
          </Space>
          <Space size={6}>
            <Switch size="small" checked={wrapLines} onChange={setWrapLines} />
            <span>自动换行</span>
          </Space>
          {anchoredId && (
            <Tag
              closable
              onClose={() => setAnchoredId(null)}
              color="blue"
              style={{ margin: 0 }}
            >
              锚点 #{anchoredId}
            </Tag>
          )}
        </Space>

        <Space size={8} wrap>
          {shouldTruncate && (
            <Button size="small" type="link" onClick={() => setShowAllLines(true)}>
              显示全部 ({totalVisibleLines} 行)
            </Button>
          )}
          <Button
            size="small"
            aria-expanded={allExpanded}
            onClick={handleToggleAll}
            disabled={visibleGroups.length === 0}
          >
            {allExpanded ? '折叠全部' : '展开全部'}
          </Button>
          {isRunning && !followBottom && (
            <Button
              size="small"
              icon={<VerticalAlignBottomOutlined />}
              onClick={() => {
                setFollowBottom(true);
                setAnchoredId(null);
                if (viewportRef.current) {
                  viewportRef.current.scrollTo({
                    top: viewportRef.current.scrollHeight,
                    behavior: 'smooth',
                  });
                }
              }}
            >
              已暂停跟随 · 回到底部
            </Button>
          )}
          <Tooltip title="下载干净文本日志">
            <Button size="small" icon={<DownloadOutlined />} onClick={handleDownload}>
              导出
            </Button>
          </Tooltip>
          <Tooltip title={fullscreen ? '退出全屏 (Esc)' : '全屏'}>
            <Button
              size="small"
              icon={fullscreen ? <FullscreenExitOutlined /> : <FullscreenOutlined />}
              onClick={() => setFullscreen(!fullscreen)}
            />
          </Tooltip>
        </Space>
      </div>

      {/* 按步骤折叠的结构化终端视口 */}
      <div
        ref={viewportRef}
        style={containerStyle}
        onScroll={handleViewportScroll}
        onKeyDown={(e) => {
          if (e.key === 'Escape' && fullscreen) setFullscreen(false);
        }}
        tabIndex={0}
      >
        {visibleGroups.length === 0 && (
          <div style={{ color: logTheme.textMuted, padding: '24px 8px', textAlign: 'center' }}>
            {loading ? '正在加载构建日志...' : lines.length === 0 ? '等待日志输出...' : '当前筛选条件下无匹配日志'}
          </div>
        )}

        <div style={{ display: 'flex', flexDirection: 'column', gap: tokens.space.sm }}>
          {visibleGroups.map((group, groupIdx) => {
            const isFailed = group.status === 'failed';
            const isOpen = isGroupOpen(group);
            const dur = formatStepDuration(group.startedAt, group.finishedAt);
            const linesToRender = shouldTruncate
              ? group.indexedLines.slice(-600)
              : group.indexedLines;

            return (
              <details
                key={group.stepName}
                id={`sm-step-${group.stepName}`}
                data-step-name={group.stepName}
                open={isOpen}
                className={`sm-log-details ${groupIdx >= 4 ? 'sm-log-deferred' : ''}`}
                style={{
                  borderRadius: tokens.radiusSm,
                  border: isFailed
                    ? `1px solid ${logTheme.borderError}`
                    : `1px solid ${logTheme.border}`,
                  background: isFailed ? logTheme.surfaceError : logTheme.surface,
                }}
              >
                {/* 注意：summary 内不放置 h1..h6 或嵌套交互按钮，chevron 通过 CSS ::before 紧贴标签左侧 */}
                <summary className="sm-log-summary">
                  <span
                    style={{
                      flex: 1,
                      minWidth: 0,
                      display: 'flex',
                      alignItems: 'center',
                      gap: tokens.space.sm,
                    }}
                  >
                    {renderStatusGlyph(group.status)}
                    <span
                      className="sm-mono"
                      style={{
                        flex: 1,
                        minWidth: 0,
                        fontWeight: 600,
                        color: group.status === 'skipped' ? logTheme.textMuted : logTheme.textStrong,
                        overflow: 'hidden',
                        textOverflow: 'ellipsis',
                        whiteSpace: 'nowrap',
                      }}
                    >
                      {group.stepName}
                    </span>
                    <span
                      style={{
                        fontSize: tokens.fontSize.xs,
                        padding: '1px 6px',
                        borderRadius: tokens.radiusXs,
                        background: logTheme.pillBg,
                        color: logTheme.textSecondary,
                      }}
                    >
                      {group.stepType}
                    </span>
                    {group.iterations > 1 && (
                      <span
                        style={{
                          fontSize: tokens.fontSize.xs,
                          padding: '1px 6px',
                          borderRadius: tokens.radiusXs,
                          background: logTheme.accentBg,
                          color: logTheme.accent,
                        }}
                      >
                        ×{group.iterations} 迭代
                      </span>
                    )}
                    {group.status === 'skipped' && (
                      <span
                        style={{
                          fontSize: tokens.fontSize.xs,
                          padding: '1px 6px',
                          borderRadius: tokens.radiusXs,
                          background: logTheme.pillBg,
                          color: logTheme.textMuted,
                        }}
                      >
                        已跳过
                      </span>
                    )}
                  </span>

                  <span
                    className="sm-mono"
                    style={{
                      flexShrink: 0,
                      fontSize: tokens.fontSize.xs,
                      color: logTheme.textSecondary,
                    }}
                  >
                    {group.indexedLines.length} 行{dur ? ` · ${dur}` : ''}
                  </span>
                </summary>

                <div
                  style={{
                    borderTop: `1px solid ${logTheme.borderSubtle}`,
                    padding: '6px 8px 8px',
                    overflowX: wrapLines ? 'visible' : 'auto',
                  }}
                >
                  {/* 步内次级操作条（位于 body 内，避免 summary 嵌套交互控件） */}
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      padding: '2px 6px 6px',
                      marginBottom: tokens.space.xs,
                      borderBottom: `1px solid ${logTheme.borderSubtle}`,
                      fontSize: tokens.fontSize.xs,
                      fontFamily: tokens.fontFamily,
                      color: logTheme.textMuted,
                    }}
                  >
                    <span>
                      {group.startedAt ? `开始于 ${dayjs(group.startedAt).format('HH:mm:ss')}` : '步骤输出'}
                    </span>
                    <button
                      type="button"
                      onClick={() => handleCopyStep(group)}
                      style={{
                        background: 'transparent',
                        border: 'none',
                        padding: 0,
                        cursor: 'pointer',
                        color: copiedStep === group.stepName ? logTheme.success : logTheme.accent,
                        fontSize: tokens.fontSize.xs,
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: tokens.space.xs,
                      }}
                    >
                      {copiedStep === group.stepName ? <CheckOutlined /> : <CopyOutlined />}
                      {copiedStep === group.stepName ? '已复制' : '复制本步日志'}
                    </button>
                  </div>

                  {linesToRender.length === 0 ? (
                    <div style={{ padding: '4px 6px', color: logTheme.textMuted, fontSize: tokens.fontSize.xs }}>
                      该步骤暂无日志输出
                    </div>
                  ) : (
                    linesToRender.map((item) => {
                      globalLineCounter += 1;
                      const isAnchored = anchoredId === item.anchorId;
                      const textColor = lineTextColor(item.line.level);
                      const useFallbackHl = !highlightSupport.supported && search.trim().length > 0;

                      return (
                        <div
                          key={item.anchorId}
                          id={item.anchorId}
                          className={`sm-log-line ${isAnchored ? 'is-anchored' : ''}`}
                          style={{
                            display: 'flex',
                            alignItems: 'flex-start',
                            gap: 10,
                            padding: '1px 6px',
                            borderRadius: tokens.radiusXs,
                          }}
                        >
                          {showLineNumbers && (
                            <button
                              type="button"
                              title={`锁定行锚点 #${item.anchorId}`}
                              onClick={() =>
                                setAnchoredId((cur) =>
                                  cur === item.anchorId ? null : item.anchorId
                                )
                              }
                              className="sm-mono"
                              style={{
                                background: 'transparent',
                                border: 'none',
                                padding: 0,
                                width: 38,
                                flexShrink: 0,
                                textAlign: 'right',
                                color: isAnchored ? logTheme.accent : logTheme.lineNumber,
                                cursor: 'pointer',
                                userSelect: 'none',
                                fontSize: tokens.fontSize.xs,
                              }}
                            >
                              {String(globalLineCounter).padStart(3, '0')}
                            </button>
                          )}

                          {showTimestamps && item.line.dtText && (
                            <span
                              style={{
                                flexShrink: 0,
                                minWidth: 56,
                                color: logTheme.textMuted,
                                userSelect: 'none',
                                fontSize: tokens.fontSize.xs,
                              }}
                            >
                              {item.line.dtText}
                            </span>
                          )}

                          <span
                            className="sm-log-text"
                            style={{
                              flex: 1,
                              minWidth: 0,
                              whiteSpace: wrapLines ? 'pre-wrap' : 'pre',
                              wordBreak: wrapLines ? 'break-word' : 'normal',
                              color: textColor,
                            }}
                          >
                            {useFallbackHl
                              ? renderAnsiWithFallbackHighlight(item.line.raw, search.trim())
                              : renderAnsi(item.line.raw)}
                          </span>
                        </div>
                      );
                    })
                  )}
                </div>
              </details>
            );
          })}
        </div>
      </div>

      {/* 底部元信息提示 */}
      <div
        style={{
          marginTop: tokens.space.sm,
          fontSize: tokens.fontSize.xs,
          color: fullscreen ? logTheme.textSecondary : palette.textSecondary,
          display: 'flex',
          justifyContent: 'space-between',
          flexWrap: 'wrap',
          gap: tokens.space.sm,
        }}
      >
        <span>
          共 {visibleGroups.length} 个步骤分组 · {totalVisibleLines} 行日志
        </span>
        <span style={{ color: semantic.blue.color }}>
          点击左侧步骤可聚焦查看，点击行号可锁定定位行
        </span>
      </div>
    </div>
  );
};

export default LogViewer;
