import { useEffect, useRef, useCallback, useState } from 'react';
import type { LogEvent } from '../types';

interface UseSSEOptions {
  onEvent?: (event: LogEvent) => void;
  onError?: (error: Event) => void;
  enabled?: boolean;
}

export function useSSE(url: string | null, options: UseSSEOptions = {}) {
  const { onEvent, onError, enabled = true } = options;
  const [connected, setConnected] = useState(false);
  const [lines, setLines] = useState<LogEvent[]>([]);
  const esRef = useRef<EventSource | null>(null);

  const close = useCallback(() => {
    if (esRef.current) {
      esRef.current.close();
      esRef.current = null;
      setConnected(false);
    }
  }, []);

  useEffect(() => {
    if (!url || !enabled) {
      close();
      return;
    }

    const es = new EventSource(url);
    esRef.current = es;

    es.onopen = () => setConnected(true);

    es.onmessage = (e) => {
      try {
        const parsed: LogEvent = JSON.parse(e.data);
        setLines((prev) => [...prev, parsed]);
        onEvent?.(parsed);
      } catch {
        // ignore malformed events
      }
    };

    es.onerror = (e) => {
      setConnected(false);
      onError?.(e);
      // EventSource auto-reconnects, but if readyState is CLOSED we stop
      if (es.readyState === EventSource.CLOSED) {
        close();
      }
    };

    return () => {
      es.close();
      esRef.current = null;
      setConnected(false);
    };
  }, [url, enabled]);

  const reset = useCallback(() => setLines([]), []);

  return { connected, lines, close, reset };
}
