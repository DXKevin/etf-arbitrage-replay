import ReplayDatePicker from './ReplayDatePicker';
import { bufferTrackStyle } from './buffer-track';
import { useEffect, useRef, useState } from 'react';
import type { ChartProps } from './IntradayChart';
import type { Execution } from './useExecution';
import { clockText } from './replay-clock';
import { show } from './real-data';
import { tradingClock, tradingElapsed } from './trading-clock';
import './intraday.css';

export default function PnlChart({ execution, date, clock, playing, speed, onPlay, onPause, onSeek, onSpeed, onDate, bufferedUntil = 0, buffering = false, pendingSeek = null }: ChartProps & { execution: Execution }) {
  const host = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 600, height: 260 });
  const [hover, setHover] = useState<number | null>(null);
  const [scrub, setScrub] = useState<number | null>(null);
  useEffect(() => { const observer = new ResizeObserver(([entry]) => setSize({ width: entry.contentRect.width, height: entry.contentRect.height })); if (host.current) observer.observe(host.current); return () => observer.disconnect(); }, []);
  const settlement = clock >= 54_000_000 ? execution.data?.close_settlement_status : null;
  const title = settlement === '已结算' ? '收盘盈亏（结算后）' : settlement === '待结算' ? '收盘盈亏（待结算）' : '日内盈亏（估算）';
  const points = (execution.data?.pnl_series ?? []).filter(p => p.time <= clock);
  const values = points.flatMap(p => p.pnl == null ? [] : [p.pnl]);
  const magnitude = Math.max(100, ...values.map(Math.abs)) * 1.1;
  const { width, height } = size, left = 82, right = Math.max(left + 20, width - 20), top = 16, bottom = Math.max(top + 20, height - 28);
  const x = (time: number) => left + tradingElapsed(time) / 14400000 * (right - left);
  const y = (value: number) => top + (magnitude - value) / (2 * magnitude) * (bottom - top);
  let connected = false;
  const path = points.map(point => { if (point.pnl == null) { connected = false; return ''; } const part = `${connected ? 'L' : 'M'}${x(point.time)},${y(point.pnl)}`; connected = true; return part; }).join(' ');
  const active = hover == null ? points.at(-1) : points.reduce<typeof points[number] | undefined>((best,p) => !best || Math.abs(x(p.time)-hover)<Math.abs(x(best.time)-hover) ? p : best, undefined);
  const seek = (value: string) => { onSeek(tradingClock(Number(value) * 1000)); setScrub(null); };
  return <div className="intraday pnl-chart">
    <div className="intraday-legend"><b title="账户总资产相对日初的变化，含持仓浮盈亏与退补估值；收盘计入已完成的现金替代退补及最终现金差额结算；不含尚未入账的买卖佣金、印花税">{title}</b><span className={(active?.pnl ?? 0) > 0 ? 'profit-gain' : (active?.pnl ?? 0) < 0 ? 'profit-loss' : ''}>{show(active?.pnl, 2)} 元</span><div className="intraday-date"><ReplayDatePicker date={date} onDate={onDate}/>{buffering && <span className="pending">缓冲中</span>}<time>{clockText(hover != null && active ? active.time : clock)}</time></div></div>
    <div className="intraday-plot" ref={host}><svg width="100%" height="100%" viewBox={`0 0 ${width} ${height}`} role="img" aria-label="日内预估盈亏曲线" onPointerMove={e => setHover(e.clientX - e.currentTarget.getBoundingClientRect().left)} onPointerLeave={() => setHover(null)}>
      <defs><clipPath id="pnl-positive"><rect x={left} y={top} width={right-left} height={y(0)-top}/></clipPath><clipPath id="pnl-negative"><rect x={left} y={y(0)} width={right-left} height={bottom-y(0)}/></clipPath></defs>
      {[-1,-0.5,0,0.5,1].map(n => <g key={n}><line className={n===0 ? 'chart-baseline' : 'chart-grid'} x1={left} x2={right} y1={y(n*magnitude)} y2={y(n*magnitude)}/><text className={n>0?'chart-up':n<0?'chart-down':'chart-neutral'} x={left-8} y={y(n*magnitude)+4} textAnchor="end">{show(n*magnitude, 2)}</text></g>)}
      {[[0,'09:30'],[60,'10:30'],[120,'11:30 / 13:00'],[180,'14:00'],[240,'15:00']].map(([minute,label]) => {const px=left+Number(minute)/240*(right-left);return <g key={minute}><line className="chart-grid" x1={px} x2={px} y1={top} y2={bottom}/><text x={px} y={height-7} textAnchor="middle">{label}</text></g>;})}
      <path d={path} fill="none" stroke="#ce3c35" strokeWidth="1.5" clipPath="url(#pnl-positive)"/><path d={path} fill="none" stroke="#00865c" strokeWidth="1.5" clipPath="url(#pnl-negative)"/>
      {active?.pnl != null && <g>{hover != null && <line className="chart-cursor" x1={x(active.time)} x2={x(active.time)} y1={top} y2={bottom}/>}<circle cx={x(active.time)} cy={y(active.pnl)} r="3" fill={active.pnl>=0?'#ce3c35':'#00865c'}/></g>}
      {!values.length && <text x={(left+right)/2} y={(top+bottom)/2} textAnchor="middle">{execution.data ? '缺少持仓估值' : '加载中'}</text>}
    </svg></div>
    <div className="intraday-player"><button className="chart-play primary" aria-label={playing?'暂停回放':'开始播放'} onClick={onPlay}>{playing?'Ⅱ':'▶'}</button><div className="intraday-seek"><input style={bufferTrackStyle(clock, bufferedUntil)} type="range" aria-label="盈亏回放进度" min="0" max="14400" step="1" value={scrub ?? tradingElapsed(pendingSeek ?? clock)/1000} onPointerDown={onPause} onKeyDown={onPause} onChange={e=>setScrub(Number(e.target.value))} onPointerUp={e=>seek(e.currentTarget.value)} onKeyUp={e=>seek(e.currentTarget.value)} onPointerCancel={()=>setScrub(null)} onBlur={e=>{if(scrub!=null)seek(e.currentTarget.value);}}/></div><select className="chart-speed" aria-label="回放倍速" value={speed} onChange={e=>onSpeed(Number(e.target.value))}>{[1,5,10,30,60].map(n=><option key={n} value={n}>{n}×</option>)}</select></div>
  </div>;
}
