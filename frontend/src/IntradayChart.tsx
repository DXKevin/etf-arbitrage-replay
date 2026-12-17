import { useEffect, useRef, useState } from 'react';
import { clockText } from './replay-clock';
import { show } from './real-data';
import './intraday.css';
type Point = { time: number; price: number | null; iopv: number | null };
type Series = { code: string; date: string; points: Point[] };
export type ChartProps = { code: string; date: string; clock: number; reload: number };
const minute = (t: number) => t <= 41400000 ? (t - 34200000) / 60000 : 120 + (t - 46800000) / 60000;
export default function IntradayChart({ code, date, clock, reload }: ChartProps) {
  const latest = useRef(clock); latest.current = clock;
  const host = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 600, height: 260 });
  const [data, setData] = useState<Series | null>(null);
  const [error, setError] = useState('');
  const [hover, setHover] = useState<number | null>(null);
  useEffect(() => {
    const observer = new ResizeObserver(([e]) => setSize({ width: e.contentRect.width, height: e.contentRect.height }));
    if (host.current) observer.observe(host.current);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>, previous = -1;
    setData(null); setError(''); setHover(null);
    async function update() {
      const time = Math.floor(latest.current / 1000) * 1000;
      if (time !== previous) {
        try {
          const response = await fetch('/api/iopv?' + new URLSearchParams({ series: '1', code, date, time: String(time) }), { signal: controller.signal });
          const body = await response.json();
          if (!response.ok) throw new Error(body.error || response.statusText);
          if (!controller.signal.aborted) { setData(body); setError(''); previous = time; }
        } catch (e) { if (!controller.signal.aborted) setError(String(e)); }
      }
      if (!controller.signal.aborted) timer = setTimeout(update, 500);
    }
    void update();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [code, date, reload]);
  const points = data?.code === code && data.date === date ? data.points.filter(p => p.time <= clock) : [];
  const values = points.flatMap(p => [p.price, p.iopv]).filter((v): v is number => v != null && Number.isFinite(v));
  const low = values.length ? Math.min(...values) : 0, high = values.length ? Math.max(...values) : 1;
  const pad = Math.max((high - low) * .1, high * .0001), min = low - pad, max = high + pad;
  const width = Math.max(size.width, 150), height = Math.max(size.height, 100);
  const left = 66, right = width - 22, top = 14, bottom = height - 28;
  const x = (t: number) => left + minute(t) / 240 * (right - left);
  const y = (v: number) => bottom - (v - min) / (max - min) * (bottom - top);
  const path = (key: 'price' | 'iopv') => {
    let connected = false;
    return points.map(p => {
      const v = p[key]; if (v == null) { connected = false; return ''; }
      const segment = `${connected ? 'L' : 'M'}${x(p.time).toFixed(2)},${y(v).toFixed(2)}`;
      connected = true; return segment;
    }).join(' ');
  };
  const active = hover == null ? points.at(-1) : points.reduce<Point | undefined>((best, p) => !best || Math.abs(x(p.time) - hover) < Math.abs(x(best.time) - hover) ? p : best, undefined);
  return <div className="intraday">
    <div className="intraday-legend"><b>{code}</b><span className="price-line">分时 {show(active?.price, 4)}</span><span className="iopv-line">IOPV {show(active?.iopv, 4)}</span><time>{active ? clockText(active.time) : date}</time></div>
    {error && <div className="reference-error" role="alert">{error}</div>}
    <div className="intraday-plot" ref={host}><svg width="100%" height="100%" viewBox={`0 0 ${width} ${height}`} role="img" aria-label={`${code} 分时价格与 IOPV`} onPointerMove={e => setHover(e.clientX - e.currentTarget.getBoundingClientRect().left)} onPointerLeave={() => setHover(null)}>
      {[0, 1, 2, 3, 4].map(i => { const v = min + (max - min) * i / 4; return <g key={i}><line className="chart-grid" x1={left} x2={right} y1={y(v)} y2={y(v)}/><text x={left - 8} y={y(v) + 4} textAnchor="end">{values.length ? v.toFixed(4) : '—'}</text></g>; })}
      {[[0, '09:30'], [60, '10:30'], [120, '11:30 / 13:00'], [180, '14:00'], [240, '15:00']].map(([m, label]) => <text key={m} x={left + Number(m) / 240 * (right - left)} y={height - 7} textAnchor="middle">{label}</text>)}
      <path className="chart-price" d={path('price')}/><path className="chart-iopv" d={path('iopv')}/>
      {active && <g>{hover != null && <line className="chart-cursor" x1={x(active.time)} x2={x(active.time)} y1={top} y2={bottom}/>} {(['price', 'iopv'] as const).map(key => active[key] != null && <circle key={key} className={`dot-${key}`} cx={x(active.time)} cy={y(active[key])} r="3"/>)}</g>}
      {!values.length && <text x={(left + right) / 2} y={(top + bottom) / 2} textAnchor="middle">{data ? '暂无分时数据' : '加载中'}</text>}
    </svg></div>
  </div>;
}
