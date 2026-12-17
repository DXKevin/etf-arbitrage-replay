import { useEffect, useMemo, useState } from 'react';
import { Layers3, Activity } from 'lucide-react';
import { api, dataset, read, show, snapshotTime, type Row } from './real-data';

type Coverage = { first_partition: string; last_partition: string; partition_count: number };
export default function RealApp({ onDemo }: { onDemo: () => void }) {
  const [date, setDate] = useState('2025-11-13');
  const [basic, setBasic] = useState<Row[]>([]), [pcfs, setPcfs] = useState<Row[]>([]);
  const [selected, setSelected] = useState('510300.SH'), [search, setSearch] = useState('');
  const [loading, setLoading] = useState(false), [errors, setErrors] = useState<string[]>([]);
  const [basket, setBasket] = useState<Row[]>([]), [basketStatus, setBasketStatus] = useState('');
  const [depth, setDepth] = useState<Row[]>([]), [depthStatus, setDepthStatus] = useState('尚未加载');
  const [coverage, setCoverage] = useState<Record<string, Coverage>>({});
  const [frame, setFrame] = useState(0), [playing, setPlaying] = useState(false), [speed, setSpeed] = useState(1);
  const [tab, setTab] = useState('申赎篮子'), [reload, setReload] = useState(0), [depthRequest, setDepthRequest] = useState(0);
  const [sort, setSort] = useState('ts_code'), [descending, setDescending] = useState(false);
  const [onlyPcf, setOnlyPcf] = useState(true);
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
    for (const market of ['sh', 'sz']) api<Coverage>(dataset.depth(market), 'coverage', {}, controller.signal)
      .then(c => { if (!controller.signal.aborted) setCoverage(old => ({...old, [market]: c})); })
      .catch(() => {});
    return () => controller.abort();
  }, [date, reload]);
  useEffect(() => {
    const controller = new AbortController();
    setBasket([]); setBasketStatus('加载中');
    read(dataset.basket(selected.endsWith('SH') ? 'sh' : 'sz'), { start: date, end: date, ts_code: selected }, controller.signal)
      .then(rows => { if (!controller.signal.aborted) { setBasket(rows); setBasketStatus(rows.length ? rows.length + ' 条' : '该日期无篮子记录'); } })
      .catch(e => { if (!controller.signal.aborted) setBasketStatus(String(e)); });
    return () => controller.abort();
  }, [selected, date, reload]);
  useEffect(() => {
    const controller = new AbortController();
    setDepth([]); setFrame(0); setPlaying(false);
    if (!depthRequest) { setDepthStatus('尚未加载'); return () => controller.abort(); }
    setDepthStatus('加载中');
    read(dataset.depth(selected.endsWith('SH') ? 'sh' : 'sz'), { start: date, end: date, symbol: selected.split('.')[0] }, controller.signal)
      .then(rows => {
        if (controller.signal.aborted) return;
        rows.sort((a, b) => snapshotTime(a).localeCompare(snapshotTime(b)) || Number(a.source_row_no ?? a.record_no ?? 0) - Number(b.source_row_no ?? b.record_no ?? 0));
        setDepth(rows); setDepthStatus(rows.length ? rows.length + ' 帧' : '该日期 / 标的无 L2 记录');
      }).catch(e => { if (!controller.signal.aborted) setDepthStatus(String(e)); });
    return () => controller.abort();
  }, [selected, date, depthRequest, reload]);
  useEffect(() => {
    if (!playing) return;
    const timer = window.setInterval(() => setFrame(f => Math.min(f + speed, depth.length - 1)), 500);
    return () => clearInterval(timer);
  }, [playing, speed, depth.length]);
  useEffect(() => { if (frame >= depth.length - 1) setPlaying(false); }, [frame, depth.length]);
  const rows = useMemo(() => {
    const map = new Map<string, Row>();
    for (const row of basic) if (/\.(SH|SZ)$/.test(String(row.ts_code)) && (!row.list_date || String(row.list_date) <= date)) map.set(String(row.ts_code), {...row});
    for (const row of pcfs) {
      const code = String(row.ts_code);
      const existing = map.get(code) ?? {};
      // Query is by disclosure date; retain both dates and choose deterministically.
      if (!existing.ann_date || String(row.trade_date) >= String(existing.trade_date)) map.set(code, {...existing, ...row});
    }
    return [...map.values()].filter(r => (!onlyPcf || r.ann_date) && (String(r.ts_code) + String(r.csname ?? r.etf_name ?? '')).toLowerCase().includes(search.toLowerCase()))
      .sort((a,b) => {
        const x = a[sort], y = b[sort];
        if (x == null) return y == null ? 0 : 1;
        if (y == null) return -1;
        return (typeof x === 'number' && typeof y === 'number' ? x-y : String(x).localeCompare(String(y))) * (descending ? -1 : 1);
      });
  }, [basic, pcfs, date, search, sort, descending, onlyPcf]);
  const selectedBasic = basic.find(r => r.ts_code === selected);
  const pcf = pcfs.filter(r => r.ts_code === selected).sort((a,b) => String(b.trade_date).localeCompare(String(a.trade_date)))[0];
  const current = depth[frame];
  const market = selected.endsWith('SH') ? 'sh' : 'sz';
  const columns = [['ts_code','代码'],['csname','名称'],['creation_redemption_unit','申赎单位/份'],['nav','PCF 净值'],['estimated_cash_component','预估现金差额'],['creation_redemption','申赎状态'],['ann_date','披露日期'],['trade_date','PCF 交易日期']];
  function select(code: string) { setSelected(code); setDepthRequest(0); }
  return <div className="shell real-app">
    <aside className="rail"><div className="logo"><Layers3 size={23}/></div><div className="rail-active"><Activity size={22}/></div><span>ETF<br/>回放</span><b>QS</b></aside>
    <main><header><h1>ETF 套利工作台</h1><div className="mode-controls"><span className="demo">● 真实数据 · QuantStone</span><button onClick={onDemo}>切换模拟演示</button></div></header>
      <section className="clockbar"><label>数据日期 <input aria-label="数据日期" type="date" value={date} onChange={e => { setDate(e.target.value); setDepthRequest(0); }}/></label><button onClick={() => setReload(v => v+1)} disabled={loading}>刷新数据</button><span>{loading ? '正在读取基础信息与沪深 PCF…' : rows.length + ' 只 ETF · ' + pcfs.length + ' 条 PCF'}</span><span className="real-data-note">基础信息为当前快照，PCF 按披露日期读取</span></section>
      {errors.map(e => <div role="alert" className="data-error" key={e}>{e}</div>)}
      <div className="console-grid">
        <section className="panel market-panel"><div className="market-toolbar"><h2>ETF 申赎资料</h2><button className={onlyPcf ? 'active' : ''} onClick={() => setOnlyPcf(!onlyPcf)}>{onlyPcf ? '有 PCF' : '全部 ETF'}</button><input aria-label="搜索 ETF" placeholder="代码 / 名称" value={search} onChange={e => setSearch(e.target.value)}/><span>{rows.length} 只</span></div><div className="market-scroll"><table className="market-table"><thead><tr>{columns.map(([key,label]) => <th key={key}><button onClick={() => { if (sort === key) setDescending(!descending); else { setSort(key); setDescending(false); } }}>{label}{sort === key ? descending ? ' ↓' : ' ↑' : ''}</button></th>)}<th>申购净利</th><th>赎回净利</th></tr></thead><tbody>{rows.map(r => <tr key={String(r.ts_code)} className={r.ts_code === selected ? 'selected' : ''} onClick={() => select(String(r.ts_code))}><td><button className="symbol-button" onClick={e => { e.stopPropagation(); select(String(r.ts_code)); }}>{show(r.ts_code)}</button></td><td className="fund-name">{show(r.csname ?? r.etf_name)}</td>{columns.slice(2).map(([key]) => <td key={key}>{show(r[key])}</td>)}<td>待计算</td><td>待计算</td></tr>)}</tbody></table>{!loading && !rows.length && <div className="empty">无匹配数据</div>}</div><div className="market-status">PCF 净值非实时 IOPV；空值保留为 —<span>套利计算尚未接入成分股行情</span></div></section>
        <div className="detail-area"><section className="panel real-detail"><div className="panel-heading"><h2>{show(selectedBasic?.csname ?? pcf?.etf_name)} <small>{selected}</small></h2><span>真实申赎资料</span></div><dl className="pcf-fields">{[['披露日期','ann_date'],['PCF 交易日期','trade_date'],['最小申赎单位','creation_redemption_unit'],['申赎允许情况','creation_redemption'],['份额净值','nav'],['预估现金差额','estimated_cash_component'],['前日现金差额（原文）','pre_cash_component'],['单位净值（原文）','navpercu'],['现金替代上限 %','max_cash_ratio'],['申购上限','creation_limit'],['赎回上限','redemption_limit']].map(([label,key]) => <div key={key}><dt>{label}</dt><dd>{show(pcf?.[key])}</dd></div>)}</dl>{!pcf && <p className="model-note">该披露日期没有此 ETF 的 PCF 记录。</p>}</section>
          <section className="panel real-depth"><div className="panel-heading"><h2>ETF L2 盘口</h2><button disabled={depthStatus === '加载中'} onClick={() => setDepthRequest(v => v+1)}>加载当前 ETF 盘口</button></div><div className="depth-controls"><span>{depthStatus}</span><button disabled={!depth.length || frame === depth.length-1} onClick={() => setPlaying(!playing)}>{playing ? '暂停' : '播放快照'}</button><button disabled={!depth.length || frame === depth.length-1} onClick={() => setFrame(f=>Math.min(f+1,depth.length-1))}>下一帧</button><select aria-label="每步帧数" value={speed} onChange={e=>setSpeed(+e.target.value)}>{[1,10,100].map(n=><option key={n} value={n}>{n} 帧 / 步</option>)}</select></div>
          {depth.length > 0 && <div className="depth-slider"><input aria-label="盘口帧" type="range" min="0" max={depth.length-1} value={frame} onChange={e=>{setPlaying(false);setFrame(+e.target.value);}}/><span>{frame+1}/{depth.length}</span></div>}
          <div className="real-book-meta">{current ? snapshotTime(current) : '尚无盘口'} · 最新价 {show(current?.last_px)} · IOPV {show(current?.iopv ?? current?.real_time_nav)}</div>
          <table className="real-book"><thead><tr><th>买档</th><th>价格</th><th>数量（源值）</th><th>卖档</th><th>价格</th><th>数量（源值）</th></tr></thead><tbody>{Array.from({length:10},(_,i)=>i+1).map(n=><tr key={n}><td>买 {n}</td><td className="positive">{show(current?.['bid_price_'+n])}</td><td>{show(current?.[(market==='sh'?'bid_order_qty_':'bid_qty_')+n])}</td><td>卖 {n}</td><td className="negative">{show(current?.['offer_price_'+n])}</td><td>{show(current?.[(market==='sh'?'offer_order_qty_':'offer_qty_')+n])}</td></tr>)}</tbody></table>
          <p className="model-note">按原始记录逐帧浏览，不等同于按真实时间间隔回放。沪市增量、深市未匹配记录保持源值，未补齐档位。覆盖范围：{coverage[market] ? coverage[market].first_partition + ' ～ ' + coverage[market].last_partition + '（' + coverage[market].partition_count + ' 个分区，可能有缺日）' : '未获取'}。</p></section>
        </div>
      </div>
      <section className="panel real-basket"><div className="records-header"><div className="tabs">{['申赎篮子','PCF 原始记录'].map(t=><button className={tab===t?'active':''} key={t} onClick={()=>setTab(t)}>{t}</button>)}</div><span>{selected} · {date} · {basketStatus}</span></div><div className="table-scroll">{tab==='申赎篮子' ? <table><thead><tr>{['成分代码','名称','数量','交易所','替代标志','申购溢价/保证金','赎回折价/保证金','替代金额','申购替代金额','赎回替代金额'].map(v=><th key={v}>{v}</th>)}</tr></thead><tbody>{basket.map((r,i)=><tr key={i}>{['con_code','con_name','qty','exchange','sub_flag','cpr','rdr','sca','sub_cc','red_cc'].map(k=><td key={k}>{show(r[k])}</td>)}</tr>)}</tbody></table> : <pre>{JSON.stringify(pcfs.filter(r=>r.ts_code===selected),null,2)}</pre>}</div><p className="model-note">{basketStatus}。篮子按交易日期读取，现金替代标志与金额保留原值。仅接入资料与 ETF 行情，真实套利估值和执行尚未启用。</p></section>
      <footer><span>Rust API → QuantStone Rust SDK → 已发布数据</span><span>数据错误直接展示，不回退到模拟行情</span></footer>
    </main>
  </div>;
}
