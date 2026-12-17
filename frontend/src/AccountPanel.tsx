import type { Execution } from './useExecution';
import { show } from './real-data';
import { clockText } from './replay-clock';
import './account.css';

export default function AccountPanel({ execution, date }: { execution: Execution; date: string }) {
  const data = execution.data;
  return <div className="account-panel">
    <div className="account-heading"><strong>回放账户</strong><span>{date}{data && ` · ${clockText(data.time)}`}</span></div>
    <dl className="account-cash">
      <div><dt>累计收入 / 元</dt><dd>{show(data?.received, 2)}</dd></div>
      <div><dt>累计支出 / 元</dt><dd>{show(data?.spent, 2)}</dd></div>
      <div><dt>净现金流 / 元</dt><dd>{show(data?.cash_flow, 2)}</dd></div>
    </dl>
    <div className="account-heading"><strong>账户持仓</strong><span>当前回放日 · 全部标的</span></div>
    <div className="execution-scroll"><table><thead><tr>{['证券', '持仓数量', '冻结数量', '可用数量'].map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>
      {data?.positions.map(position => <tr key={position.code}><td>{position.code}</td><td>{show(position.quantity)}</td><td>{show(position.frozen)}</td><td>{show(position.available)}</td></tr>)}
      {!data?.positions.length && <tr><td colSpan={4} className="account-empty">{data ? '暂无持仓' : '正在加载账户'}</td></tr>}
    </tbody></table></div>
  </div>;
}
