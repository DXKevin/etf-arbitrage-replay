import { useEffect, useRef, useState } from 'react';
import type { Row } from './real-data';

type Response = { date: string; time: number; rows: (Omit<Row, 'missing'> & { missing: {code: string; reason: string}[] })[]; errors: string[] };
const EMPTY: Row[] = [];

export function useIopv(date: string, clock: number, reload: number, code?: string, units = 1, fees = '') {
  const latestFees = useRef(fees); latestFees.current = fees;
  const latestUnits = useRef(units);
  latestUnits.current = units;
  const latestClock = useRef(clock);
  latestClock.current = clock;
  const [result, setResult] = useState<{date: string; time: number; rows: Row[]} | null>(null);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    let lastKey = '';
    let first = true;
    let retryAt = 0;
    let refreshFailedCache = false;
    setResult(null); setError(''); setLoading(true);
    async function update() {
      const time = Math.floor(latestClock.current);
      const requestedUnits = latestUnits.current;
      const requestedFees = latestFees.current;
      const key = `${time}/${requestedUnits}/${requestedFees}`;
      if (Date.now() >= retryAt && (key !== lastKey || refreshFailedCache)) {
        try {
          const params = new URLSearchParams({date, time: String(time)});
          if (requestedFees) params.set("fees", requestedFees);
          if (code) { params.set('code', code); params.set('units', String(requestedUnits)); }
          if (!code && ((first && reload > 0) || refreshFailedCache)) params.set('refresh', '1');
          if (refreshFailedCache) setLoading(true);
          first = false;
          const response = await fetch('/api/iopv?' + params, {signal: controller.signal});
          const body = await response.json();
          if (!response.ok) throw new Error(body.error || response.statusText);
          if (controller.signal.aborted) return;
          const data = body as Response;
          if (requestedUnits === latestUnits.current && requestedFees === latestFees.current && time <= latestClock.current) setResult({date: data.date, time: data.time, rows: data.rows.map(({missing, ...row}) => ({...row, iopv_status: missing.length ? missing.map(m => `${m.code}: ${m.reason}`).join('；') + `（共 ${row.missing_count ?? missing.length} 项）` : row.status}))});
          // Missing market files are represented by null valuations and cell tooltips.
          setError(data.errors.filter(message => !isMissingMarketData(message)).join('；'));
          refreshFailedCache = data.errors.some(message => /无法访问 QuantStone API|error sending request|timed out|connection refused/i.test(message));
          retryAt = refreshFailedCache ? Date.now() + 10_000 : 0;
          lastKey = key; setLoading(false);
        } catch (e) { if (!controller.signal.aborted) { setError(String(e)); setLoading(false); refreshFailedCache = /无法访问 QuantStone API|error sending request|timed out|connection refused|Failed to fetch/i.test(String(e)); retryAt = Date.now() + 10_000; } }
      }
      if (!controller.signal.aborted) timer = setTimeout(update, 250);
    }
    void update();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [date, reload, code]);
  return { valuations: result?.date === date ? result.rows : EMPTY, error, loading, seeking: result?.date === date && result.time > clock };
}

function isMissingMarketData(message: string): boolean {
  return /^zhongtai\.cn\.(stock|etf)\.l2_depth\./.test(message) && /尚无已发布数据|文件缺失|文件不存在|No such file or directory/.test(message);
}
