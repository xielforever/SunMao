import { useEffect, useRef, useCallback, useState } from 'react';
import type { LogEvent } from '../types';

interface UseSSEOptions {
  onEvent?: (event: LogEvent) => void;
  onError?: (error: Event) => void;
  enabled?: boolean;
}

const SSE_EVENT_TYPES = ['build_started', 'step_started', 'log', 'step_finished', 'step_waiting', 'step_skipped', 'build_finished'] as const;

export function useSSE(url: string | null, options: UseSSEOptions = {}) {
  const { onEvent, onError, enabled = true } = options;
  const [connected, setConnected] = useState(false);
  const [lines, setLines] = useState<LogEvent[]>([]);
  const esRef = useRef<EventSource | null>(null);
  const onEventRef = useRef(onEvent);
  onEventRef.current = onEvent;

  const close = useCallback(() => {
    if (esRef.current) {
      esRef.current.close();
      esRef.current = null;
      setConnected(false);
    }
  }, []);

  useEffect(() => {
    setLines([]);
    if (!url || !enabled) {
      close();
      return;
    }

    const es = new EventSource(url);
    esRef.current = es;

    es.onopen = () => setConnected(true);

    // 后端发送的是命名事件，需要用 addEventListener 监听
    const handler = (eventType: string) => (e: Event) => {
      try {
        const data = JSON.parse((e as MessageEvent).data);
        const parsed: LogEvent = { event: eventType, receivedAt: Date.now(), data };
        setLines((prev) => [...prev, parsed]);
        onEventRef.current?.(parsed);
        // 构建结束后关闭连接，防止 EventSource 自动重连导致日志重复
        if (eventType === 'build_finished') {
          es.close();
          esRef.current = null;
          setConnected(false);
        }
      } catch {
        // ignore malformed events
      }
    };

    const listeners = SSE_EVENT_TYPES.map((type) => {
      const fn = handler(type);
      es.addEventListener(type, fn);
      return { type, fn };
    });

    es.onerror = (e) => {
      setConnected(false);
      onError?.(e);
      // EventSource auto-reconnects, but if readyState is CLOSED we stop
      if (es.readyState === EventSource.CLOSED) {
        close();
      }
    };

    return () => {
      listeners.forEach(({ type, fn }) => es.removeEventListener(type, fn));
      es.close();
      esRef.current = null;
      setConnected(false);
    };
  }, [url, enabled]);

  const reset = useCallback(() => setLines([]), []);

  return { connected, lines, close, reset };
}
