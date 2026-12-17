import { useEffect, useRef, useState } from 'react';
import type { Row } from './real-data';

type Response = { date: string; time: number; rows: (Omit<Row, 'missing'> & { missing: {code: string; reason: string}[] })[]; errors: string[] };
const EMPTY: Row[] = [];

export function useIopv(date: string, clock: number, reload: number) {
  const latestClock = useRef(clock);
  latestClock.current = clock;
  const [result, setResult] = useState<{date: string; time: number; rows: Row[]} | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    let lastTime = -1;
    let first = true;
    setResult(null); setError('');
    async function update() {
      const time = Math.floor(latestClock.current);
      if (time !== lastTime) {
        try {
          const params = new URLSearchParams({date, time: String(time)});
          if (first && reload > 0) params.set('refresh', '1');
          first = false;
          const response = await fetch('/api/iopv?' + params, {signal: controller.signal});
          const body = await response.json();
          if (!response.ok) throw new Error(body.error || response.statusText);
          if (controller.signal.aborted) return;
          const data = body as Response;
          setResult({date: data.date, time: data.time, rows: data.rows.map(({missing, ...row}) => ({...row, iopv_status: missing.length ? missing.map(m => `${m.code}: ${m.reason}`).join('；') + `（共 ${row.missing_count ?? missing.length} 项）` : row.status}))});
          // Missing market files are represented by null valuations and cell tooltips.
          setError(data.errors.filter(message => !isMissingMarketData(message)).join('；'));
          lastTime = time;
        } catch (e) { if (!controller.signal.aborted) setError(String(e)); }
      }
      if (!controller.signal.aborted) timer = setTimeout(update, 250);
    }
    void update();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [date, reload]);
  return { valuations: result?.date === date && result.time <= clock ? result.rows : EMPTY, error };
}

function isMissingMarketData(message: string): boolean {
  return /^zhongtai\.cn\.(stock|etf)\.l2_depth\./.test(message) && /尚无已发布数据|文件缺失|文件不存在|No such file or directory/.test(message);
}
