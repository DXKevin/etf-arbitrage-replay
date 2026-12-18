import { useEffect, useRef, useState } from 'react';
type BufferState = { date: string; buffered_until: number | null; complete: boolean; loading: boolean; error: string | null };
export function useReplayBuffer(date: string, target: number) {
  const latest = useRef(target); latest.current = target;
  const [state, setState] = useState<BufferState | null>(null);
  useEffect(() => {
    const controller = new AbortController(); let timer: ReturnType<typeof setTimeout>;
    setState(null);
    async function poll() {
      try {
        const response = await fetch('/api/replay-buffer?' + new URLSearchParams({ date, time: String(Math.floor(latest.current)) }), { signal: controller.signal });
        const body = await response.json();
        if (!response.ok) throw Error(body.error || response.statusText);
        if (!controller.signal.aborted) setState(body);
      } catch (error) {
        if (!controller.signal.aborted) setState(old => ({ date, buffered_until: old?.date === date ? old.buffered_until : null, complete: false, loading: false, error: String(error) }));
      }
      if (!controller.signal.aborted) timer = setTimeout(poll, 750);
    }
    void poll(); return () => { controller.abort(); clearTimeout(timer); };
  }, [date]);
  return state?.date === date ? state : null;
}
