import { useState } from 'react';
import type { Execution } from './useExecution';
import type { QuoteSettings } from './ExecutionQuotes';
import { show } from './real-data';
export default function AutomationPanel({ execution, code, fees, quotes, playing, direction, onDirection }: { direction: string; onDirection: (value: string) => void; execution: Execution; code: string; fees: string | null; quotes: QuoteSettings | null; playing: boolean }) {
  const auto = execution.data?.automation;
  const [threshold, setThreshold] = useState(direction === '申购' ? '0.2' : '-0.2');
  const [units, setUnits] = useState('1');
  const unfinished = execution.data?.cycles.find(c => c.status !== '已完成');
  return <div className="automation-panel">
    {auto ? <>
      <div className="automation-config"><b>{auto.code}</b><span>{auto.direction === '申购' ? '溢价率 ≥' : '溢价率 ≤'} {auto.threshold}%</span><span>每轮 {auto.units} 篮子</span><button disabled={execution.busy} onClick={() => void execution.disableAutomation()}>关闭自动化</button></div>
      <div role="status">{auto.error ? auto.error : unfinished ? `${unfinished.code} · ${unfinished.phase === 1 ? '买入' : unfinished.phase === 2 ? '申赎' : '卖出'} · ${unfinished.status}` : playing ? '等待阈值触发' : '时钟已暂停'} · 已触发 {auto.rounds} 轮</div>
      <div>最近检查溢价率 {show(auto.signal, 2)}%</div>
    </> : <>
      <div className="automation-config"><b>{code}</b><label>套利方向<select value={direction} onChange={e => {onDirection(e.target.value); setThreshold(e.target.value === '申购' ? '0.2' : '-0.2');}}><option value="申购">溢价申购</option><option value="赎回">折价赎回</option></select></label><label>IOPV 溢价率 {direction === '申购' ? '≥' : '≤'}<input aria-label="溢价率阈值" type="number" step="0.01" value={threshold} onChange={e => setThreshold(e.target.value)}/>%</label><label>每轮篮子数<input aria-label="每轮篮子数" type="number" min="1" step="1" value={units} onChange={e => setUnits(e.target.value)}/></label><button className="primary" disabled={execution.busy || !execution.data || !!unfinished || !quotes || threshold.trim() === '' || !Number.isFinite(+threshold) || !Number.isInteger(+units) || +units < 1} onClick={() => quotes && void execution.configureAutomation(code, +units, direction, +threshold, quotes, fees)}>启用自动化</button></div>
      <div>随回放时钟每秒检查，上一轮完成后再触发下一轮。使用交易面板当前报价和费用设置。</div>
    </>}
  </div>;
}
