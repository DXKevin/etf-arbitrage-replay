import { useState } from 'react';
import AutomationPanel from './AutomationPanel';
import type { QuoteSettings } from './ExecutionQuotes';
import VirtualRows from './VirtualRows';
import PnlChart from './PnlChart';
import AccountPanel from './AccountPanel';
import IntradayChart, { type ChartProps } from './IntradayChart';
import { show } from './real-data';
import { clockText } from './replay-clock';
import type { Execution } from './useExecution';

export default function ExecutionRecords({ execution, fees, quotes, direction, onDirection, ...chart }: { direction: string; onDirection: (value: string) => void; execution: Execution; fees: string | null; quotes: QuoteSettings | null } & ChartProps) {
  const [tab, setTab] = useState('分时');
  const data = execution.data;
  const count = tab === '整轮' ? data?.cycles?.length : tab === '申赎' ? data?.conversions?.length : tab === '委托' ? data?.orders.length : tab === '成交' ? data?.fills.length : tab === '持仓' ? data?.positions.length : data?.logs.length;
  return <section className="panel records execution-records">
    <div className="records-header"><div className="tabs">{['分时', '盈亏', '自动化', '账户', '整轮', '委托', '成交', '申赎', '持仓', '事件日志'].map(t => <button key={t} className={tab === t ? 'active' : ''} onClick={() => setTab(t)}>{t}</button>)}</div>
      {tab !== '分时' && tab !== '自动化' && <>{tab !== '账户' && tab !== '盈亏' && <span>{count ?? 0} 条</span>}<button disabled={execution.busy || !data || data.account.configurable} onClick={() => void execution.reset()} title="清空当前回放日的委托、成交、申赎和持仓">清空执行</button></>}
    </div>

    {tab !== '分时' && execution.error && <div className="reference-error" role="alert">{execution.error}</div>}
    {tab === '自动化' ? <AutomationPanel direction={direction} onDirection={onDirection} execution={execution} code={chart.code} fees={fees} quotes={quotes} playing={chart.playing}/> : tab === '分时' ? <IntradayChart {...chart}/> : tab === '盈亏' ? <PnlChart execution={execution} {...chart}/> : tab === '账户' ? <AccountPanel execution={execution} date={chart.date}/> : !count ? <div className="empty">暂无{tab}</div> : <>
      {tab === '委托' && <VirtualRows key={tab} count={data!.orders.length} headers={['编号', '时间', '证券', '方向', '限价', '数量', '已成交', '均价', '重挂', '状态', '操作']} label={tab} renderRow={index => { const o = data!.orders[index]; return <tr key={o.id}>
        <td>{o.id}</td><td>{clockText(o.time)}</td><td>{o.code}</td><td>{o.side}</td><td>{show(o.limit, 3)}</td><td>{show(o.quantity)}</td><td>{show(o.filled)}</td><td>{show(o.average, 4)}</td><td>{o.requeues || 0}</td><td title={o.reason}>{o.status}{o.reason && <span className="order-reason"> · {o.reason}</span>}</td><td>{o.cancelable && <button disabled={execution.busy} onClick={() => void execution.cancel(o.id)}>撤单</button>}{o.retryable && <button disabled={execution.busy} onClick={() => void execution.retry(o.id)}>重试剩余</button>}</td>
      </tr>; }}/>}
      {tab === '成交' && <VirtualRows key={tab} count={data!.fills.length} headers={['委托', '成交时间', '快照时间', '证券', '方向', '价格', '数量', '金额', '档位']} label={tab} renderRow={index => { const f = data!.fills[index]; return <tr key={f.id}><td>{f.order}</td><td>{clockText(f.time)}</td><td>{clockText(f.snapshot_time)}</td><td>{f.code}</td><td>{f.side}</td><td>{show(f.price, 3)}</td><td>{show(f.quantity)}</td><td>{show(f.amount, 2)}</td><td>{f.level}</td></tr>; }}/>}
      {tab === '整轮' && <VirtualRows key={tab} count={data!.cycles.length} headers={['编号', '开始', '更新', 'ETF', '方向', '单位数', '步骤', '状态', '说明', '操作']} label={tab} renderRow={index => { const c = data!.cycles[index]; return <tr key={c.id}><td>{c.id}</td><td>{clockText(c.started)}</td><td>{clockText(c.updated)}</td><td>{c.code}</td><td>{c.direction}</td><td>{c.units}</td><td>{c.phase}</td><td>{c.status}</td><td>{c.message}</td><td>{c.status === '执行中' && <button disabled={execution.busy} onClick={() => void execution.stopCycle(c.id)}>停止</button>}</td></tr>; }}/>}
      {tab === '申赎' && <VirtualRows key={tab} count={data!.conversions.length} headers={['编号', '时间', 'ETF', '方向', '单位数', '份额', '盘前现金差额', '现金替代', '费用', '现金流', '状态']} label={tab} renderRow={index => { const c = data!.conversions[index]; return <tr key={`${c.date}-${c.id}`}><td>{c.id}</td><td>{clockText(c.time)}</td><td>{c.code}</td><td>{c.direction}</td><td>{show(c.units)}</td><td>{show(c.quantity)}</td><td>{show(c.cash_component, 2)}</td><td>{show(c.substitution_cash, 2)}</td><td>{show(c.fee, 2)}</td><td>{show(c.cash_flow, 2)}</td><td title={c.reason}>{c.status}{c.reason && <span className="order-reason"> · {c.reason}</span>}</td></tr>; }}/>}
      {tab === '持仓' && <VirtualRows key={tab} count={data!.positions.length} headers={['证券', '持仓', '冻结', '可用']} label={tab} renderRow={index => { const p = data!.positions[index]; return <tr key={p.code}><td>{p.code}</td><td>{show(p.quantity)}</td><td>{show(p.frozen)}</td><td>{show(p.available)}</td></tr>; }}/>}
      {tab === '事件日志' && <VirtualRows key={tab} count={data!.logs.length} headers={['时间', '事件']} label={tab} renderRow={i => { const log = data!.logs[i]; return <tr key={i}><td>{clockText(log.time)}</td><td title={log.message}>{log.message}</td></tr>; }}/>}
    </>}
  </section>;
}
