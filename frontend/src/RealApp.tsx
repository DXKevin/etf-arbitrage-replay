import ReplayDatePicker from './ReplayDatePicker';
import { useCallback, useEffect, useMemo, useState, useRef } from 'react';
import { tradingTime, advanceTradingClock } from './trading-clock';
import VirtualEtfTable from './VirtualEtfTable';
import { useLoadProgress } from './useLoadProgress';
import { useIopv } from './useIopv';
import { useWatchlist } from './useWatchlist';
import { useExecution } from './useExecution';
import PanelDivider from './PanelDivider';
import { clockText } from './replay-clock';
import { useReplayBuffer } from './useReplayBuffer';
import RealTradePanel from './RealTradePanel';
import { dataset, read, show, isMissingData, type Row } from './real-data';

let calendar: Promise<Row[]> | null = null;
function tradingCalendar() {
  if (!calendar) calendar = read('tushare.cn.stock.trade_cal', { exchange: 'SSE' }).catch(error => { calendar = null; throw error; });
  return calendar;
}

export default function RealApp() {
  const [initialDate] = useState(() => new URLSearchParams(window.location.search).get('date') || '2025-11-13');
  const [date, setDate] = useState<string | null>(null);
  const [notice, setNotice] = useState('正在检查交易日历…');
  const request = useRef(0);
  const mounted = useRef(true);
  const choose = useCallback(async (value: string) => {
    const id = ++request.current;
    setNotice('正在检查交易日历…');
    try {
      const rows = await tradingCalendar();
      if (!mounted.current || id !== request.current) return false;
      const day = rows.find(row => row.cal_date === value);
      if (!day) { setNotice(`交易日历未覆盖 ${value}，未加载数据。`); return false; }
      if (Number(day.is_open) !== 1) { setNotice(`${value} 不是交易日，请选择其他日期。`); return false; }
      setDate(value); setNotice(''); return true;
    } catch {
      if (mounted.current && id === request.current) setNotice('交易日历读取失败，未加载数据，请重新选择日期重试。');
      return false;
    }
  }, []);
  useEffect(() => { mounted.current = true; void choose(initialDate); return () => {mounted.current = false; ++request.current;}; }, [choose, initialDate]);
  if (!date) return <div className="shell real-app"><main><header className="workspace-topbar"><strong>ETF 套利回放</strong></header><div className="date-gate"><ReplayDatePicker date={initialDate} onDate={value => void choose(value)}/><span role="status">{notice}</span></div></main></div>;
  return <RealWorkspace date={date} onDate={choose} notice={notice}/>;
}

function RealWorkspace({ date, onDate, notice }: { date: string; onDate: (date: string) => Promise<boolean>; notice: string }) {
  const [basic, setBasic] = useState<Row[]>([]), [pcfs, setPcfs] = useState<Row[]>([]);
  const [selected, setSelected] = useState(() => new URLSearchParams(window.location.search).get('etf') || '510300.SH'), [search, setSearch] = useState('');
  const [loading, setLoading] = useState(true), [errors, setErrors] = useState<string[]>([]);
  const [current, setCurrent] = useState<Row | null>(null), [depthStatus, setDepthStatus] = useState('尚未加载');
  const [clock, setClock] = useState(34200000), [playing, setPlaying] = useState(false), [speed, setSpeed] = useState(1);
  const reload = 0;
  const [pendingSeek, setPendingSeek] = useState<number | null>(null);
  const buffer = useReplayBuffer(date, pendingSeek ?? clock);
  const bufferedUntil = buffer?.buffered_until ?? 0;
  const ready = bufferedUntil >= clock;
  const buffering = !ready || pendingSeek != null || (playing && clock >= bufferedUntil);
  const latestClock = useRef(clock); latestClock.current = clock;
  const latestBuffer = useRef(bufferedUntil); latestBuffer.current = bufferedUntil;
  useEffect(() => { if (pendingSeek != null && bufferedUntil >= pendingSeek) { setClock(pendingSeek); setPendingSeek(null); } }, [bufferedUntil, pendingSeek]);
  const seek = useCallback((time: number) => { setPlaying(false); setPendingSeek(tradingTime(time)); }, []);
  const pause = useCallback(() => setPlaying(false), []);
  const resume = useCallback(() => setPlaying(true), []);
  const changeDate = useCallback(async (value: string) => { if (!value || value === date) return; setPlaying(false); if (await onDate(value)) { setPendingSeek(null); setClock(34200000); } }, [date, onDate]);
  const togglePlaying = useCallback(() => { if (clock >= 54000000) setClock(34200000); setPlaying(v => !v); }, [clock]);
  const execution = useExecution(date, clock, ready && pendingSeek == null);
  const { codes: favorites, onlyFavorites, toggleFavorite, setOnlyFavorites } = useWatchlist();
  const { valuations, error: iopvError, loading: marketLoading, seeking } = useIopv(date, clock, reload);
  const iopvProgress = useLoadProgress(date, 'iopv', marketLoading, reload);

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
      setErrors(results.flatMap((r, i) => r.status === 'rejected' && !isMissingData(r.reason) ? [['基础信息', '沪市 PCF', '深市 PCF'][i] + '：' + String(r.reason)] : []));
      setLoading(false);
    });
    return () => controller.abort();
  }, [date, reload]);
  useEffect(() => {
    const controller = new AbortController(); let timer: ReturnType<typeof setTimeout>; let previous = -1;
    setCurrent(null); setDepthStatus('加载中');
    async function update() {
      const time = Math.floor(latestClock.current);
      if (time <= latestBuffer.current && time !== previous) {
        try {
          const response = await fetch('/api/replay-depth?' + new URLSearchParams({ date, code: selected, time: String(time) }), { signal: controller.signal });
          const body = await response.json();
          if (!response.ok) throw Error(body.error || response.statusText);
          if (!controller.signal.aborted) { setCurrent(body.row); setDepthStatus(body.row ? '' : '当前时刻尚无快照'); previous = time; }
        } catch (error) { if (!controller.signal.aborted) { setDepthStatus(isMissingData(error) ? '暂无当日盘口数据' : String(error)); if (isMissingData(error)) previous = time; } }
      }
      if (!controller.signal.aborted) timer = setTimeout(update, 250);
    }
    void update(); return () => { controller.abort(); clearTimeout(timer); };
  }, [selected, date, reload]);
  useEffect(() => {
    if (!playing) return;
    let previous = performance.now();
    const timer = window.setInterval(() => {
      const now = performance.now();
      const elapsed = now - previous;
      previous = now;
      setClock(t => pendingSeek != null || latestBuffer.current < t ? t : Math.min(advanceTradingClock(t, elapsed * speed), latestBuffer.current));
    }, 100);
    return () => clearInterval(timer);
  }, [playing, speed, pendingSeek]);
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
    for (const value of valuations) {
      const code = String(value.ts_code);
      if (map.has(code)) Object.assign(map.get(code)!, value);
    }
    return [...map.values()].filter(r => r.ann_date && (!onlyFavorites || favorites.includes(String(r.ts_code))) && (String(r.ts_code) + String(r.csname ?? r.etf_name ?? '')).toLowerCase().includes(search.toLowerCase()))
      .sort((a,b) => {
        const x = a[sort], y = b[sort];
        if (x == null) return y == null ? 0 : 1;
        if (y == null) return -1;
        return (typeof x === 'number' && typeof y === 'number' ? x-y : String(x).localeCompare(String(y))) * (descending ? -1 : 1);
      });
  }, [basic, pcfs, date, search, sort, descending, valuations, favorites, onlyFavorites]);
  const selectedBasic = basic.find(r => r.ts_code === selected);
  const pcf = pcfs.filter(r => r.ts_code === selected).sort((a,b) => String(b.trade_date).localeCompare(String(a.trade_date)))[0];
  const market = selected.endsWith('SH') ? 'sh' : 'sz';
  const select = useCallback((code: string) => setSelected(code), []);
  const changeSort = useCallback((key: string) => {
    if (sort === key) setDescending(value => !value);
    else { setSort(key); setDescending(false); }
  }, [sort]);
  return <div className="shell real-app">
    <main>
      <header className="workspace-topbar"><strong>ETF 套利回放</strong></header>
      {notice && <div className="no-date-data" role="status">{notice}</div>}
      {errors.map(e => <div role="alert" className="data-error" key={e}>{e}</div>)}
      {buffer?.error && !isMissingData(buffer.error) && <div role="alert" className="data-error">行情缓冲：{buffer.error}</div>}
      {iopvError && <div role="alert" className="data-error">IOPV：{iopvError}</div>}
      {!loading && !pcfs.length && !errors.length && <div className="no-date-data" role="status">{date} 暂无 PCF 数据，请选择其他回放日期。</div>}
      <div className="console-grid">
        <section className="panel market-panel"><div className="market-toolbar">
          {(seeking || loading || marketLoading || depthStatus === "加载中") && <small className="pending" role="status">{seeking ? "正在定位回放…" : marketLoading ? `加载行情 · ${iopvProgress}` : depthStatus === "加载中" ? '加载盘口' : "加载 PCF"}</small>}
          <button className={!onlyFavorites ? 'active' : ''} aria-pressed={!onlyFavorites} onClick={() => setOnlyFavorites(false)}>全部</button>
          <button className={onlyFavorites ? 'active' : ''} aria-pressed={onlyFavorites} onClick={() => setOnlyFavorites(true)}>自选</button>
          <input aria-label="搜索 ETF" placeholder="代码 / 名称" value={search} onChange={e => setSearch(e.target.value)}/><span>{rows.length} 只</span>
        </div><VirtualEtfTable rows={rows} selected={selected} loading={loading} sort={sort} descending={descending} onSelect={select} onSort={changeSort}
          favorites={favorites} onToggleFavorite={toggleFavorite} emptyContent={onlyFavorites ? <><span>{search ? '无匹配自选' : '暂无当日有 PCF 的自选标的'}</span><button onClick={() => { setOnlyFavorites(false); setSearch(''); }}>添加标的</button></> : undefined}/></section>
        <PanelDivider/>
        <div className="detail-container"><div className="detail-area"><RealTradePanel key={selected + date} code={selected} date={date} name={String(selectedBasic?.csname ?? pcf?.etf_name ?? selected)} pcf={pcf} clock={clock} reload={reload} execution={execution} bufferedUntil={bufferedUntil} buffering={buffering} pendingSeek={pendingSeek} onSeek={seek} onPause={pause} playing={playing} speed={speed} onPlay={togglePlaying} onResume={resume} onSpeed={setSpeed} onDate={changeDate}/>
          <section className="panel real-depth"><div className="panel-heading"><h2>ETF L2 盘口</h2><span>跟随回放时钟</span></div>
          <div className={"real-book-meta" + (depthStatus === '加载中' ? ' pending' : '')} role="status">{depthStatus || (current ? `${date} ${clockText(Number(current.time))}` : '尚无盘口')}</div>
          <table className="real-book stacked-book"><thead><tr><th>档位</th><th>价格</th><th>数量</th></tr></thead><tbody>{[10,9,8,7,6,5,4,3,2,1].map(n => <tr key={'ask'+n}><td>卖 {n}</td><td className="negative">{show(current?.['offer_price_'+n])}</td><td>{show(current?.[(market==='sh'?'offer_order_qty_':'offer_qty_')+n])}</td></tr>)}<tr className="book-midpoint"><td>最新</td><td>{show(current?.last_px)}</td><td></td></tr>{[1,2,3,4,5,6,7,8,9,10].map(n => <tr key={'bid'+n}><td>买 {n}</td><td className="positive">{show(current?.['bid_price_'+n])}</td><td>{show(current?.[(market==='sh'?'bid_order_qty_':'bid_qty_')+n])}</td></tr>)}</tbody></table>
          </section>
        </div></div>
      </div>

    </main>
  </div>;
}
