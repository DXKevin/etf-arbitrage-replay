import { useEffect, useState } from 'react';
type Progress = { date: string; kind: string; status: string; phase?: string; phase_percent?: number | null; remaining_seconds?: number | null; phase_remaining_seconds?: number | null; elapsed_seconds?: number };
export function useLoadProgress(date: string, kind: string, active: boolean, reload: number) {
  const [progress, setProgress] = useState<Progress | null>(null);
  useEffect(() => {
    setProgress(null);
    if (!active) return;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        const response = await fetch('/api/load-progress?' + new URLSearchParams({ date, kind }), { signal: controller.signal });
        if (response.ok) { const value: Progress = await response.json(); if (!controller.signal.aborted) setProgress(value); }
      } catch { /* The data request itself reports failures. */ }
      if (!controller.signal.aborted) timer = setTimeout(poll, 1000);
    }
    void poll();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [date, kind, active, reload]);
  if (!active) return '';
  if (progress?.date !== date || progress.kind !== kind || progress.status !== 'loading') return '正在估算';
  const phase = progress.phase?.startsWith('读取 ') ? '读取数据' : progress.phase;
  const percentage = progress.phase_percent != null ? ` ${Math.floor(progress.phase_percent)}%` : '';
  const eta = progress.remaining_seconds != null ? `预计剩余 ${progress.remaining_seconds} 秒` : progress.phase_remaining_seconds != null ? `本阶段约剩 ${progress.phase_remaining_seconds} 秒` : '正在估算';
  return `${phase}${percentage} · ${eta}`;
}
