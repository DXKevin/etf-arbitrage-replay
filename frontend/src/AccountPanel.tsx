import { useEffect, useState } from 'react';
import type { Execution } from './useExecution';
import { show } from './real-data';
import { clockText } from './replay-clock';
import './account.css';

export default function AccountPanel({ execution, date }: { execution: Execution; date: string }) {
  const [ledger, setLedger] = useState<'substitution' | 'component'>('substitution');
  const data = execution.data;
  const account = data?.account;
  const [capital, setCapital] = useState('10000000');
  useEffect(() => { if (account) setCapital(String(account.initial_capital)); }, [account?.initial_capital, date]);
  const metrics = [
    ['现金余额', account?.cash_balance], ['冻结资金', account?.frozen_cash], ['可用资金', account?.available_cash],
    ['持仓市值', account?.market_value], ['总资产', account?.equity], ['累计盈亏', account?.pnl],
  ] as const;
  return <div className="account-panel">
    <div className="account-heading"><strong>资金账户 · 元</strong><span>{date}{data && ` · ${clockText(data.time)}`}</span></div>
    <form className="account-config" onSubmit={event => { event.preventDefault(); void execution.configureAccount(Number(capital)); }}>
      <label htmlFor="initial-capital">初始资金</label><input id="initial-capital" type="number" min="0.01" step="0.01" value={capital} onChange={event => setCapital(event.target.value)} disabled={!account?.configurable || execution.busy}/>
      <button disabled={!account?.configurable || execution.busy || !(Number(capital) > 0)} title={account?.configurable ? '保存初始资金' : '清空执行后可修改'}>设置</button>
    </form>
    <dl className="account-cash">{metrics.map(([label, value]) => <div key={label}><dt>{label}</dt><dd className={label === '累计盈亏' && value != null ? value > 0 ? 'account-profit' : value < 0 ? 'account-loss' : '' : ''} title={value == null && account?.missing_prices ? `${account.missing_prices} 只持仓缺少成交价` : label === '累计盈亏' ? '含持仓浮盈亏；买卖佣金、印花税及 T+1 最终现金调整尚未入账' : undefined}>{show(value, 2)}</dd></div>)}</dl>
    <div className="account-heading"><div className="settlement-tabs"><button className={ledger === 'substitution' ? 'active' : ''} onClick={() => setLedger('substitution')}>现金替代退补</button><button className={ledger === 'component' ? 'active' : ''} onClick={() => setLedger('component')}>现金差额</button></div><span>待退补 {show(account?.pending_substitution_value, 2)} 元</span></div>
    {ledger === 'substitution' ? <div className="execution-scroll"><table><thead><tr>{['申赎日', 'T+2', 'ETF', '成分股', '方向', '数量', '替代金额', '保证金／折价', '预收付', 'T+2收盘价', '最终金额', '退补款', '状态'].map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>
      {account?.cash_substitutions?.map(item => <tr key={item.id}><td>{item.origin_date}</td><td>{item.due_date}</td><td>{item.etf}</td><td>{item.code}</td><td>{item.direction}</td><td>{show(item.quantity)}</td><td>{show(item.base, 2)}</td><td>{show(item.margin, 2)}</td><td>{show(item.prepaid, 2)}</td><td>{show(item.close, 3)}</td><td>{show(item.final_amount, 2)}</td><td title="正数退回账户，负数账户补交" className={(item.adjustment ?? 0) > 0 ? 'account-profit' : (item.adjustment ?? 0) < 0 ? 'account-loss' : ''}>{show(item.adjustment, 2)}</td><td>{item.status}</td></tr>)}
      {!account?.cash_substitutions?.length && <tr><td colSpan={13} className="account-empty">{account ? '暂无现金替代退补' : '正在加载账户'}</td></tr>}
    </tbody></table></div> : <>
    <div className="execution-scroll"><table><thead><tr>{['ETF', '方向', '单位数', '盘前差额', '最终差额', '待收付', '状态'].map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>
      {account?.pending_settlements.map(item => <tr key={`${item.date}-${item.id}-${item.code}`}><td>{item.code}</td><td>{item.direction}</td><td>{show(item.units)}</td><td>{show(item.estimated_cash_component, 2)}</td><td>{show(item.final_cash_component, 2)}</td><td>{show(item.cash_adjustment, 2)}</td><td>{item.status}</td></tr>)}
      {!account?.pending_settlements.length && <tr><td colSpan={7} className="account-empty">{account ? '暂无待结算项' : '正在加载账户'}</td></tr>}
    </tbody></table></div></>}
  </div>;
}
