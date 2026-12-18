import { useEffect, useRef, useState } from 'react';
import { isMissingData } from './real-data';

export type LimitReference = { limit: number | null; unlimited: boolean; comparison_percent: number | null; status: string; label: string };
type Reference = { code: string; date: string; time: number; units: number; volume: number | null; warning_threshold_percent: number; creation: LimitReference; redemption: LimitReference; quantity: number | null; cash: number | null };

export function useVolumeReference(code: string, date: string, clock: number, units: number, reload: number) {
  const latest = useRef({clock, units});
  latest.current = {clock, units};
  const [data, setData] = useState<Reference | null>(null);
  const [error, setError] = useState('');
  const [absent, setAbsent] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    let previous = '';
    let first = true;
    setData(null); setError(''); setAbsent(false);
    async function update() {
      const time = Math.floor(latest.current.clock);
      const requestedUnits = latest.current.units;
      const key = `${time}/${requestedUnits}`;
      if (key !== previous) {
        try {
          const params = new URLSearchParams({code, date, time: String(time), units: String(requestedUnits)});
          if (first && reload > 0) params.set('refresh', '1');
          first = false;
          const response = await fetch('/api/volume-reference?' + params, {signal: controller.signal});
          const body = await response.json();
          if (!response.ok) throw new Error(body.error || response.statusText);
          if (controller.signal.aborted) return;
          // Keep the last displayed result while editing; never apply an obsolete unit count.
          if (requestedUnits === latest.current.units && time <= latest.current.clock) { setData(body); setAbsent(false); }
          const sourceError = String(body.source_error ?? '');
          setError(/尚无已发布数据|文件缺失|文件不存在|No such file or directory/.test(sourceError) ? '' : sourceError);
          previous = key;
        } catch (e) { if (!controller.signal.aborted) { setError(isMissingData(e) ? '' : String(e)); if (isMissingData(e)) { previous = key; setAbsent(true); } } }
      }
      if (!controller.signal.aborted) timer = setTimeout(update, 250);
    }
    void update();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [code, date, reload]);
  const visible = data?.code === code && data.date === date ? data : null;
  return { data: visible, pending: !absent && (visible == null || visible.units !== units || visible.time > clock), error };
}
