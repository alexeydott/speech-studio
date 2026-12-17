import { useCallback, useEffect, useRef, useState } from "react";
import { PROJECTS_CHANGED, useChanged } from "./mcpBridge";
import { errorText } from "./voices";

export function useRecentProjects<T extends { pid: string }>(read: (signal: AbortSignal) => Promise<T[]>) {
  const [projects, setProjects] = useState<T[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const running = useRef<AbortController | null>(null);
  const mounted = useRef(false);

  const load = useCallback(async () => {
    if (!mounted.current) return;
    running.current?.abort();
    const operation = new AbortController();
    running.current = operation;
    const current = () => running.current === operation && !operation.signal.aborted;
    setLoadError(null);
    try {
      const updated = await read(AbortSignal.any([operation.signal, AbortSignal.timeout(45_000)]));
      if (current()) setProjects(updated);
    } catch (error) {
      if (current()) setLoadError(errorText(error));
    } finally {
      if (running.current === operation) running.current = null;
    }
  }, [read]);

  useEffect(() => {
    mounted.current = true;
    let live = true;
    // Strict Mode can dispose this effect before the initial request is sent.
    queueMicrotask(() => { if (live) void load(); });
    return () => {
      live = false;
      mounted.current = false;
      running.current?.abort();
      running.current = null;
    };
  }, [load]);
  useChanged(PROJECTS_CHANGED, load);

  function removed(pid: string) {
    // The delete already succeeded. An error refreshing must not restore its stale card.
    setProjects(current => current?.filter(p => p.pid !== pid) ?? null);
    void load();
  }

  return { projects, loadError, load, removed };
}
