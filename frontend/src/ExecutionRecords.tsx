import { useState } from 'react';
import AccountPanel from './AccountPanel';
import IntradayChart, { type ChartProps } from './IntradayChart';
import { show } from './real-data';
import { clockText } from './replay-clock';
import type { Execution } from './useExecution';

export default function ExecutionRecords({ execution, ...chart }: { execution: Execution } & ChartProps) {
  const [tab, setTab] = useState('分时');
  const data = execution.data;
  const count = tab === '整轮' ? data?.cycles?.length : tab === '申赎' ? data?.conversions?.length : tab === '委托' ? data?.orders.length : tab === '成交' ? data?.fills.length : tab === '持仓' ? data?.positions.length : data?.logs.length;
  return <section className="panel records execution-records">
    <div className="records-header"><div className="tabs">{['分时', '账户', '整轮', '委托', '成交', '申赎', '持仓', '事件日志'].map(t => <button key={t} className={tab === t ? 'active' : ''} onClick={() => setTab(t)}>{t}</button>)}</div>
      {tab !== '分时' && <>{tab !== '账户' && <span>{count ?? 0} 条</span>}<button disabled={execution.busy || !(data?.orders.length || data?.conversions?.length || data?.cycles?.length)} onClick={() => void execution.reset()} title="清空当前回放日的委托、成交、申赎和持仓">清空执行</button></>}
    </div>
    {tab !== '分时' && tab !== '账户' && !!(data?.orders.length || data?.conversions?.length || data?.cycles?.length) && <div className="execution-totals"><span>支出 {show(data!.spent, 2)}</span><span>收入 {show(data!.received, 2)}</span><span>现金流 {show(data!.cash_flow, 2)} 元</span></div>}
    {tab !== '分时' && execution.error && <div className="reference-error" role="alert">{execution.error}</div>}
    {tab === '分时' ? <IntradayChart {...chart}/> : tab === '账户' ? <AccountPanel execution={execution} date={chart.date}/> : !count ? <div className="empty">暂无{tab}</div> : <div className="execution-scroll">
      {tab === '委托' && <table><thead><tr>{['编号', '时间', '证券', '方向', '限价', '数量', '已成交', '均价', '状态', '操作'].map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>{data!.orders.map(o => <tr key={o.id}>
        <td>{o.id}</td><td>{clockText(o.time)}</td><td>{o.code}</td><td>{o.side}</td><td>{show(o.limit, 3)}</td><td>{show(o.quantity)}</td><td>{show(o.filled)}</td><td>{show(o.average, 4)}</td><td title={o.reason}>{o.status}{o.reason && <span className="order-reason"> · {o.reason}</span>}</td><td>{o.cancelable && <button disabled={execution.busy} onClick={() => void execution.cancel(o.id)}>撤单</button>}{o.retryable && <button disabled={execution.busy} onClick={() => void execution.retry(o.id)}>重试剩余</button>}</td>
      </tr>)}</tbody></table>}
      {tab === '成交' && <table><thead><tr>{['委托', '成交时间', '快照时间', '证券', '方向', '价格', '数量', '金额', '档位'].map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>{data!.fills.map(f => <tr key={f.id}><td>{f.order}</td><td>{clockText(f.time)}</td><td>{clockText(f.snapshot_time)}</td><td>{f.code}</td><td>{f.side}</td><td>{show(f.price, 3)}</td><td>{show(f.quantity)}</td><td>{show(f.amount, 2)}</td><td>{f.level}</td></tr>)}</tbody></table>}
      {tab === '整轮' && <table><thead><tr>{['编号', '开始', '更新', 'ETF', '方向', '单位数', '步骤', '状态', '说明', '操作'].map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>{data!.cycles.map(c => <tr key={c.id}><td>{c.id}</td><td>{clockText(c.started)}</td><td>{clockText(c.updated)}</td><td>{c.code}</td><td>{c.direction}</td><td>{c.units}</td><td>{c.phase}</td><td>{c.status}</td><td>{c.message}</td><td>{c.status === '执行中' && <button disabled={execution.busy} onClick={() => void execution.stopCycle(c.id)}>停止</button>}</td></tr>)}</tbody></table>}
      {tab === '申赎' && <table><thead><tr>{['编号', '时间', 'ETF', '方向', '单位数', '份额', '盘前现金差额', '现金替代', '费用', '现金流', '状态'].map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>{data!.conversions.map(c => <tr key={c.id}><td>{c.id}</td><td>{clockText(c.time)}</td><td>{c.code}</td><td>{c.direction}</td><td>{show(c.units)}</td><td>{show(c.quantity)}</td><td>{show(c.cash_component, 2)}</td><td>{show(c.substitution_cash, 2)}</td><td>{show(c.fee, 2)}</td><td>{show(c.cash_flow, 2)}</td><td title={c.reason}>{c.status}{c.reason && <span className="order-reason"> · {c.reason}</span>}</td></tr>)}</tbody></table>}
      {tab === '持仓' && <table><thead><tr>{['证券', '持仓', '冻结', '可用'].map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>{data!.positions.map(p => <tr key={p.code}><td>{p.code}</td><td>{show(p.quantity)}</td><td>{show(p.frozen)}</td><td>{show(p.available)}</td></tr>)}</tbody></table>}
      {tab === '事件日志' && <div className="execution-logs">{data!.logs.map((log, i) => <div key={i}><time>{clockText(log.time)}</time>{log.message}</div>)}</div>}
    </div>}
  </section>;
}
