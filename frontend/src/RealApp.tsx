import { useEffect, useMemo, useState } from 'react';
import PanelDivider from './PanelDivider';
import { snapshotMillis, latestSnapshot, clockText } from './replay-clock';
import RealTradePanel from './RealTradePanel';
import { dataset, read, show, snapshotTime, type Row } from './real-data';

export default function RealApp() {
  const [date, setDate] = useState(() => new URLSearchParams(window.location.search).get('date') || '2025-11-13');
  const [basic, setBasic] = useState<Row[]>([]), [pcfs, setPcfs] = useState<Row[]>([]);
  const [selected, setSelected] = useState(() => new URLSearchParams(window.location.search).get('etf') || '510300.SH'), [search, setSearch] = useState('');
  const [loading, setLoading] = useState(false), [errors, setErrors] = useState<string[]>([]);
  const [depth, setDepth] = useState<Row[]>([]), [depthStatus, setDepthStatus] = useState('尚未加载');
  const [clock, setClock] = useState(34200000), [playing, setPlaying] = useState(false), [speed, setSpeed] = useState(1);
  const [reload, setReload] = useState(0);
  const [sort, setSort] = useState('ts_code'), [descending, setDescending] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    setLoading(true); setErrors([]); setBasic([]); setPcfs([]);
    const params = { start: date, end: date };
    Promise.allSettled([
      read(dataset.basic, {}, controller.signal),
      read(dataset.pcf('sh'), params, controller.signal),
      read(dataset.pcf('sz'), params, controller.signal),
    ]).then(results => {
      if (controller.signal.aborted) return;
      if (results[0].status === 'fulfilled') setBasic(results[0].value);
      setPcfs(results.slice(1).flatMap(r => r.status === 'fulfilled' ? r.value : []));
      setErrors(results.flatMap((r, i) => r.status === 'rejected' ? [['基础信息', '沪市 PCF', '深市 PCF'][i] + '：' + String(r.reason)] : []));
      setLoading(false);
    });
    return () => controller.abort();
  }, [date, reload]);
  useEffect(() => {
    const controller = new AbortController();
    setDepth([]);
    setDepthStatus('加载中');
    read(dataset.depth(selected.endsWith('SH') ? 'sh' : 'sz'), { start: date, end: date, symbol: selected.split('.')[0] }, controller.signal)
      .then(rows => {
        if (controller.signal.aborted) return;
        rows = rows.filter(row => Number.isFinite(snapshotMillis(row)));
        rows.sort((a, b) => snapshotMillis(a) - snapshotMillis(b) || Number(a.source_row_no ?? a.record_no ?? 0) - Number(b.source_row_no ?? b.record_no ?? 0));
        setDepth(rows); setDepthStatus(rows.length ? rows.length + ' 条快照' : '该日期 / 标的无 L2 记录');
      }).catch(e => { if (!controller.signal.aborted) setDepthStatus(String(e)); });
    return () => controller.abort();
  }, [selected, date, reload]);
  useEffect(() => {
    if (!playing) return;
    let previous = performance.now();
    const timer = window.setInterval(() => {
      const now = performance.now();
      const elapsed = now - previous;
      previous = now;
      setClock(t => Math.min(54000000, t + elapsed * speed));
    }, 100);
    return () => clearInterval(timer);
  }, [playing, speed]);
  useEffect(() => { if (clock >= 54000000) setPlaying(false); }, [clock]);
  const rows = useMemo(() => {
    const map = new Map<string, Row>();
    for (const row of basic) if (/\.(SH|SZ)$/.test(String(row.ts_code)) && (!row.list_date || String(row.list_date) <= date)) map.set(String(row.ts_code), {...row});
    for (const row of pcfs) {
      const code = String(row.ts_code);
      const existing = map.get(code) ?? {};
      // Query is by disclosure date; retain both dates and choose deterministically.
      if (!existing.ann_date || String(row.trade_date) >= String(existing.trade_date)) map.set(code, {...existing, ...row});
    }
    return [...map.values()].filter(r => r.ann_date && (String(r.ts_code) + String(r.csname ?? r.etf_name ?? '')).toLowerCase().includes(search.toLowerCase()))
      .sort((a,b) => {
        const x = a[sort], y = b[sort];
        if (x == null) return y == null ? 0 : 1;
        if (y == null) return -1;
        return (typeof x === 'number' && typeof y === 'number' ? x-y : String(x).localeCompare(String(y))) * (descending ? -1 : 1);
      });
  }, [basic, pcfs, date, search, sort, descending]);
  const selectedBasic = basic.find(r => r.ts_code === selected);
  const pcf = pcfs.filter(r => r.ts_code === selected).sort((a,b) => String(b.trade_date).localeCompare(String(a.trade_date)))[0];
  const times = useMemo(() => depth.map(snapshotMillis), [depth]);
  const frame = latestSnapshot(times, clock);
  const current = depth[frame];
  const market = selected.endsWith('SH') ? 'sh' : 'sz';
  const columns = [['ts_code','代码'],['csname','名称'],['creation_redemption_unit','申赎单位/份'],['nav','PCF 净值'],['estimated_cash_component','预估现金差额'],['creation_redemption','申赎状态'],['ann_date','披露日期'],['trade_date','PCF 交易日期']];
  function select(code: string) { setSelected(code); }
  return <div className="shell real-app">
    <main>
      <section className="clockbar"><label>回放日期 <input aria-label="数据日期" type="date" value={date} onChange={e => { setDate(e.target.value); setPlaying(false); setClock(34200000); }}/></label><label>回放时钟 <input aria-label="回放时钟" type="time" step="1" value={clockText(clock)} onChange={e => { if (!e.target.value) return; const [h,m,s=0] = e.target.value.split(':').map(Number); setPlaying(false); setClock((h*3600+m*60+s)*1000); }}/></label><button className="primary" onClick={() => setPlaying(!playing)} disabled={clock >= 54000000}>{playing ? '暂停回放' : '播放回放'}</button><button onClick={() => { setPlaying(false); setClock(t => Math.min(54000000,t+1000)); }}>前进 1 秒</button><select aria-label="回放速度" value={speed} onChange={e=>setSpeed(+e.target.value)}>{[1,5,10,30,60].map(n=><option key={n} value={n}>{n}×</option>)}</select><button onClick={() => { setPlaying(false); setClock(34200000); }}>重置时钟</button><button onClick={() => setReload(v=>v+1)} disabled={loading}>刷新数据</button><span className="real-data-note">统一时钟 · 真实数据</span></section>
      {errors.map(e => <div role="alert" className="data-error" key={e}>{e}</div>)}
      <div className="console-grid">
        <section className="panel market-panel"><div className="market-toolbar"><h2>ETF 行情</h2><input aria-label="搜索 ETF" placeholder="代码 / 名称" value={search} onChange={e => setSearch(e.target.value)}/><span>{rows.length} 只</span></div><div className="market-scroll"><table className="market-table"><thead><tr>{columns.map(([key,label]) => <th key={key}><button onClick={() => { if (sort === key) setDescending(!descending); else { setSort(key); setDescending(false); } }}>{label}{sort === key ? descending ? ' ↓' : ' ↑' : ''}</button></th>)}<th>申购净利</th><th>赎回净利</th></tr></thead><tbody>{rows.map(r => <tr key={String(r.ts_code)} className={r.ts_code === selected ? 'selected' : ''} onClick={() => select(String(r.ts_code))}><td><button className="symbol-button" onClick={e => { e.stopPropagation(); select(String(r.ts_code)); }}>{show(r.ts_code)}</button></td><td className="fund-name">{show(r.csname ?? r.etf_name)}</td>{columns.slice(2).map(([key]) => <td key={key}>{show(r[key])}</td>)}<td>待计算</td><td>待计算</td></tr>)}</tbody></table>{!loading && !rows.length && <div className="empty">无匹配数据</div>}</div></section>
        <PanelDivider/>
        <div className="detail-container"><div className="detail-area"><RealTradePanel key={selected + date} code={selected} date={date} name={String(selectedBasic?.csname ?? pcf?.etf_name ?? selected)} pcf={pcf} current={current}/>
          <section className="panel real-depth"><div className="panel-heading"><h2>ETF L2 盘口</h2><span>跟随回放时钟</span></div><div className="depth-controls"><span>{depthStatus}</span></div>

          <div className="real-book-meta">{current ? snapshotTime(current) : depth.length ? '当前时刻尚无快照' : '尚无盘口'} · 最新价 {show(current?.last_px)} · IOPV {show(current?.iopv ?? current?.real_time_nav)}</div>
          <table className="real-book stacked-book"><thead><tr><th>档位</th><th>价格</th><th>数量</th></tr></thead><tbody>{[10,9,8,7,6,5,4,3,2,1].map(n => <tr key={'ask'+n}><td>卖 {n}</td><td className="negative">{show(current?.['offer_price_'+n])}</td><td>{show(current?.[(market==='sh'?'offer_order_qty_':'offer_qty_')+n])}</td></tr>)}<tr className="book-midpoint"><td>最新</td><td>{show(current?.last_px)}</td><td>IOPV {show(current?.iopv ?? current?.real_time_nav)}</td></tr>{[1,2,3,4,5,6,7,8,9,10].map(n => <tr key={'bid'+n}><td>买 {n}</td><td className="positive">{show(current?.['bid_price_'+n])}</td><td>{show(current?.[(market==='sh'?'bid_order_qty_':'bid_qty_')+n])}</td></tr>)}</tbody></table>
          </section>
        </div></div>
      </div>

    </main>
  </div>;
}
