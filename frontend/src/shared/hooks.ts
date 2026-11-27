import { useCallback, useEffect, useRef, useState } from "react";

/**
 * Runs `task` now and every `ms` milliseconds while mounted (and while `enabled`).
 * The latest `task` is always used, so callers need not memoize it.
 */
export function usePolling(task: () => Promise<unknown> | void, ms: number, deps: unknown[] = [], enabled = true) {
  const latest = useRef(task);
  latest.current = task;
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    const run = () => {
      if (alive) Promise.resolve(latest.current()).catch(() => {});
    };
    run();
    const timer = setInterval(run, ms);
    return () => {
      alive = false;
      clearInterval(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ms, enabled, ...deps]);
}

/** Tracks one async action at a time; repeated triggers while busy are ignored (no double submit). */
export function useBusy(): [boolean, <T>(task: () => Promise<T>) => Promise<T | undefined>] {
  const [busy, setBusy] = useState(false);
  const running = useRef(false);
  const run = useCallback(async <T,>(task: () => Promise<T>) => {
    if (running.current) return undefined;
    running.current = true;
    setBusy(true);
    try {
      return await task();
    } finally {
      running.current = false;
      setBusy(false);
    }
  }, []);
  return [busy, run];
}

/** Adds the "scrolled" class to the top bar once content passes beneath it. */
export function useScrolled(): boolean {
  const [scrolled, setScrolled] = useState(false);
  useEffect(() => {
    const onScroll = () => setScrolled(window.scrollY > 4);
    window.addEventListener("scroll", onScroll, { passive: true });
    return () => window.removeEventListener("scroll", onScroll);
  }, []);
  return scrolled;
}
