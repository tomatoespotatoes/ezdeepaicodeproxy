/**
 * State hooks.
 *
 * One polling loop per resource, each owning its own error state. A failed
 * poll keeps the last good data on screen and reports the failure rather than
 * blanking the view — that is the difference between a tool and a demo.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ApiError } from "./api";

/** Cheap structural check: the payloads are JSON, so their text decides. */
function samePayload(previous: unknown, next: unknown): boolean {
  if (previous === next) return true;
  if (previous === null || next === null) return false;
  try {
    return JSON.stringify(previous) === JSON.stringify(next);
  } catch {
    return false;
  }
}

type Resource<T> = {
  data: T | null;
  error: string | null;
  loading: boolean;
  /// Consecutive failed polls. One blip is not an outage; three in a row is.
  failures: number;
  reload: () => void;
};

export function useResource<T>(
  loader: () => Promise<T>,
  intervalMs: number,
  deps: unknown[] = [],
): Resource<T> {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [failures, setFailures] = useState(0);
  const [loading, setLoading] = useState(true);
  const [nonce, setNonce] = useState(0);
  const alive = useRef(true);
  const loaderRef = useRef(loader);
  loaderRef.current = loader;

  const reload = useCallback(() => setNonce((n) => n + 1), []);

  useEffect(() => {
    alive.current = true;
    let cancelled = false;

    const run = async () => {
      // A hidden window has nobody to show numbers to; stop asking. The
      // visibility listener below does one immediate fetch on the way back.
      if (document.visibilityState === "hidden") return;
      try {
        const next = await loaderRef.current();
        if (cancelled) return;
        // Keep the previous object when the payload is identical, so React can
        // skip the whole subtree instead of re-rendering it twice a second.
        setData((previous) => (samePayload(previous, next) ? previous : next));
        setError(null);
        setFailures(0);
      } catch (cause) {
        if (cancelled) return;
        setError(cause instanceof ApiError ? cause.message : String(cause));
        setFailures((count) => count + 1);
      } finally {
        if (!cancelled) setLoading(false);
      }
    };

    const onVisible = () => {
      if (document.visibilityState === "visible") void run();
    };

    setLoading(true);
    void run();
    const timer = intervalMs > 0 ? window.setInterval(run, intervalMs) : undefined;
    document.addEventListener("visibilitychange", onVisible);

    return () => {
      cancelled = true;
      alive.current = false;
      if (timer !== undefined) window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [intervalMs, nonce, ...deps]);

  return { data, error, loading, failures, reload };
}

/** A clock that ticks, so "12s ago" is actually true. */
export function useNow(intervalMs = 1000): number {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now() / 1000), intervalMs);
    return () => window.clearInterval(timer);
  }, [intervalMs]);
  return now;
}

/** Tween a number so a metric walks to its new value instead of jumping. */
export function useAnimatedNumber(target: number, durationMs = 450): number {
  const [value, setValue] = useState(target);
  const from = useRef(target);
  const start = useRef(0);
  const frame = useRef(0);

  useEffect(() => {
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (reduce || !Number.isFinite(target)) {
      setValue(target);
      from.current = target;
      return;
    }
    from.current = value;
    start.current = performance.now();
    cancelAnimationFrame(frame.current);

    const step = (now: number) => {
      const progress = Math.min(1, (now - start.current) / durationMs);
      const eased = 1 - Math.pow(1 - progress, 3);
      setValue(from.current + (target - from.current) * eased);
      if (progress < 1) frame.current = requestAnimationFrame(step);
    };
    frame.current = requestAnimationFrame(step);

    return () => cancelAnimationFrame(frame.current);
    // `value` is deliberately not a dependency: it would restart the tween.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target, durationMs]);

  return value;
}

export type Toast = {
  id: number;
  text: string;
  tone: "ok" | "error";
};

let toastSeq = 0;

export function useToasts() {
  const [toasts, setToasts] = useState<Toast[]>([]);

  const push = useCallback((text: string, tone: "ok" | "error" = "ok") => {
    const id = ++toastSeq;
    setToasts((list) => [...list.slice(-2), { id, text, tone }]);
    window.setTimeout(() => {
      setToasts((list) => list.filter((toast) => toast.id !== id));
    }, 4000);
  }, []);

  const dismiss = useCallback((id: number) => {
    setToasts((list) => list.filter((toast) => toast.id !== id));
  }, []);

  return { toasts, push, dismiss };
}

/** Requests bucketed over a window, oldest first. */
export function useVolume(requests: { at: number }[] | null, buckets = 24, spanSecs = 3600): number[] {
  const now = useNow(5000);
  return useMemo(() => {
    const out = new Array<number>(buckets).fill(0);
    if (!requests) return out;
    for (const record of requests) {
      const age = now - record.at;
      if (age < 0 || age > spanSecs) continue;
      const index = buckets - 1 - Math.floor((age * buckets) / spanSecs);
      if (index >= 0 && index < buckets) out[index] += 1;
    }
    return out;
  }, [requests, buckets, spanSecs, now]);
}

/**
 * Windowed rows for long tables.
 *
 * Renders only what fits, with two rows of overscan, so a 200 row ledger costs
 * the same to scroll as a 20 row one.
 */
export function useWindowed<T>(
  rows: T[],
  rowHeight: number,
  viewportHeight: number,
  scrollTop: number,
  overscan = 4,
): { slice: T[]; offset: number } {
  return useMemo(() => {
    const start = Math.max(0, Math.floor(scrollTop / rowHeight) - overscan);
    const visible = Math.ceil(viewportHeight / rowHeight) + overscan * 2;
    const end = Math.min(rows.length, start + visible);
    return { slice: rows.slice(start, end), offset: start };
  }, [rows, rowHeight, viewportHeight, scrollTop, overscan]);
}
