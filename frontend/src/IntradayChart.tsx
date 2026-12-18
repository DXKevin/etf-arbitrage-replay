import { isMissingData } from './real-data';
import ReplayDatePicker from './ReplayDatePicker';
import { bufferTrackStyle } from './buffer-track';
import { useEffect, useRef, useState } from 'react';
import { clockText } from './replay-clock';
import { show } from './real-data';
import './intraday.css';
import { tradingClock, tradingElapsed } from './trading-clock';
type Point = { time: number; price: number | null; iopv: number | null; premium_rate: number | null };
type Series = { code: string; date: string; points: Point[]; axis: { price: number; percent: number | null }[] };
export type ChartProps = { bufferedUntil?: number; buffering?: boolean; pendingSeek?: number | null; code: string; date: string; clock: number; reload: number; onSeek: (time: number) => void; onPause: () => void; playing: boolean; speed: number; onPlay: () => void; onResume: () => void; onSpeed: (speed: number) => void; onDate: (date: string) => void };
const minute = (t: number) => t <= 41400000 ? (t - 34200000) / 60000 : 120 + (t - 46800000) / 60000;
export default function IntradayChart({ code, date, clock, reload, onSeek, onPause, playing, speed, onPlay, onSpeed, onDate, bufferedUntil = 0, buffering = false, pendingSeek = null }: ChartProps) {
  const [scrub, setScrub] = useState<number | null>(null);
  const scrubTime = (value: number) => tradingClock(value * 1000);
  const progress = tradingElapsed(clock) / 1000;
  const commitSeek = (value: string) => { onSeek(scrubTime(Number(value))); setScrub(null); };
  const latest = useRef(clock); latest.current = clock;
  const host = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 600, height: 260 });
  const [data, setData] = useState<Series | null>(null);
  const [error, setError] = useState('');
  const [absent, setAbsent] = useState(false);
  const [hover, setHover] = useState<number | null>(null);
  useEffect(() => {
    const observer = new ResizeObserver(([e]) => setSize({ width: e.contentRect.width, height: e.contentRect.height }));
    if (host.current) observer.observe(host.current);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>, previous = -1, lastFetch = 0;
    setData(null); setError(''); setAbsent(false); setHover(null); setScrub(null);
    async function update() {
      const time = Math.floor(latest.current / 1000) * 1000;
      if (time !== previous || Date.now() - lastFetch >= 10_000) {
        try {
          const response = await fetch('/api/iopv?' + new URLSearchParams({ series: '1', code, date, time: String(time) }), { signal: controller.signal });
          const body = await response.json();
          if (!response.ok) throw new Error(body.error || response.statusText);
          if (!controller.signal.aborted) { setData(body); setError(''); setAbsent(false); previous = time; lastFetch = Date.now(); }
        } catch (e) { if (!controller.signal.aborted) { setError(isMissingData(e) ? '' : String(e)); setAbsent(isMissingData(e)); previous = time; lastFetch = Date.now(); } }
      }
      if (!controller.signal.aborted) timer = setTimeout(update, 500);
    }
    void update();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [code, date, reload]);
  const points = data?.code === code && data.date === date ? data.points.filter(p => p.time <= clock) : [];
  const values = points.flatMap(p => [p.price, p.iopv]).filter((v): v is number => v != null && Number.isFinite(v));
  const axis = data?.code === code && data.date === date ? data.axis ?? [] : [];
  const min = axis[0]?.price ?? 0, max = axis.at(-1)?.price ?? 1;
  const width = Math.max(size.width, 150), height = Math.max(size.height, 100);
  const left = 66, right = width - 66, top = 14, bottom = height - 28;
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
    <div className="intraday-legend"><b>{code}</b><span className="price-line">分时 {show(active?.price, 4)}</span><span className="iopv-line">IOPV {show(active?.iopv, 4)}</span><span className={active?.premium_rate == null ? undefined : active.premium_rate > 0 ? "profit-gain" : active.premium_rate < 0 ? "profit-loss" : undefined} title="(ETF 最新成交价 / IOPV − 1) × 100%">溢价率 {show(active?.premium_rate, 2)}{active?.premium_rate != null ? "%" : ""}</span><div className="intraday-date"><ReplayDatePicker date={date} onDate={onDate}/>{buffering && <span className="pending">缓冲中</span>}<time>{scrub != null ? clockText(scrubTime(scrub)) : hover != null && active ? clockText(active.time) : clockText(clock)}</time></div></div>
    {error && <div className="reference-error" role="alert">{error}</div>}
    <div className="intraday-plot" ref={host}><svg width="100%" height="100%" viewBox={`0 0 ${width} ${height}`} role="img" aria-label={`${code} 分时价格与 IOPV`} onPointerMove={e => setHover(e.clientX - e.currentTarget.getBoundingClientRect().left)} onPointerLeave={() => setHover(null)}>
      {[0, 1, 2, 3, 4].map(i => { const tick = axis[i], v = tick?.price ?? i / 4; const percent = tick?.percent; const color = percent == null || Math.abs(percent) < 1e-8 ? 'chart-neutral' : percent > 0 ? 'chart-up' : 'chart-down'; return <g key={i}><line className={i === 2 ? 'chart-baseline' : 'chart-grid'} x1={left} x2={right} y1={y(v)} y2={y(v)}/><text className={color} x={left - 8} y={y(v) + 4} textAnchor="end">{tick ? v.toFixed(4) : '—'}</text><text className={color} x={right + 8} y={y(v) + 4}>{percent == null ? '—' : (percent > 1e-8 ? '+' : '') + (Math.abs(percent) < 1e-8 ? 0 : percent).toFixed(2) + '%'}</text></g>; })}
      {[[0, '09:30'], [60, '10:30'], [120, '11:30 / 13:00'], [180, '14:00'], [240, '15:00']].map(([m, label]) => { const px = left + Number(m) / 240 * (right - left); return <g key={m}><line className="chart-grid" x1={px} x2={px} y1={top} y2={bottom}/><text x={px} y={height - 7} textAnchor="middle">{label}</text></g>; })}
      <path className="chart-price" d={path('price')}/><path className="chart-iopv" d={path('iopv')}/>
      {active && <g>{hover != null && <line className="chart-cursor" x1={x(active.time)} x2={x(active.time)} y1={top} y2={bottom}/>} {(['price', 'iopv'] as const).map(key => active[key] != null && <circle key={key} className={`dot-${key}`} cx={x(active.time)} cy={y(active[key])} r="3"/>)}</g>}
      {!values.length && <text x={(left + right) / 2} y={(top + bottom) / 2} textAnchor="middle">{data || absent ? '暂无分时数据' : error ? '分时数据加载失败' : '加载中'}</text>}
    </svg></div>
    <div className="intraday-player"><button className="chart-play primary" aria-label={playing ? "暂停回放" : "开始播放"} title={playing ? "暂停回放" : "开始播放"} onClick={onPlay}>{playing ? "Ⅱ" : "▶"}</button><div className="intraday-seek" title={buffering ? `正在缓冲${pendingSeek != null ? "至 " + clockText(pendingSeek) : ""}` : `已缓冲至 ${clockText(bufferedUntil)}`}><input style={bufferTrackStyle(clock, bufferedUntil)} type="range" aria-label="分时回放进度" aria-valuetext={clockText(scrub == null ? clock : scrubTime(scrub))} min="0" max="14400" step="1" value={scrub ?? (pendingSeek == null ? Math.max(0, Math.min(14400, progress)) : tradingElapsed(pendingSeek) / 1000)}
      onPointerDown={onPause} onChange={e => setScrub(Number(e.target.value))} onPointerUp={e => commitSeek(e.currentTarget.value)} onPointerCancel={() => setScrub(null)} onKeyDown={onPause} onKeyUp={e => commitSeek(e.currentTarget.value)} onBlur={e => { if (scrub != null) commitSeek(e.currentTarget.value); }}/></div><select className="chart-speed" aria-label="回放倍速" value={speed} onChange={e => onSpeed(Number(e.target.value))}>{[1,5,10,30,60].map(n => <option key={n} value={n}>{n}×</option>)}</select></div>
  </div>;
}
