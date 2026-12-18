import { useRef, useState } from 'react';
import { Settings } from 'lucide-react';
import BasketLimitsDialog from './BasketLimitsDialog';
import FeeSettings, { savedFees, FEE_STORAGE } from './FeeSettings';
import { show, type Row } from './real-data';
import EtfDetailsDialog from './EtfDetailsDialog';
import { useVolumeReference } from './useVolumeReference';
import { useIopv } from './useIopv';
import ExecutionQuotes, { type QuoteSettings } from './ExecutionQuotes';
import ExecutionRecords from './ExecutionRecords';
import type { ChartProps } from './IntradayChart';
import type { Execution } from './useExecution';

export default function RealTradePanel({ code, date, name, pcf, clock, reload, execution, ...playback }: {
  code: string; date: string; name: string; pcf?: Row; clock: number; reload: number; execution: Execution;
} & ChartProps) {
  const [fees, setFees] = useState(savedFees);
  const [limitKind, setLimitKind] = useState<string | null>(null);
  const [feesOpen, setFeesOpen] = useState(false);
  const [direction, setDirection] = useState('申购');
  const [units, setUnits] = useState(1);
  const [quotes, setQuotes] = useState<QuoteSettings | null>(null);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const { data: reference, pending: referencePending, error: referenceError } = useVolumeReference(code, date, clock, units, reload);
  const { valuations, error: valuationError, seeking: valuationSeeking } = useIopv(date, clock, reload, code, units, fees);
  const valuation = valuations.find(row => row.ts_code === code);
  const profit = valuation?.[direction === '申购' ? (fees ? 'order_premium_net_profit' : 'order_premium_profit') : (fees ? 'order_discount_net_profit' : 'order_discount_profit')];
  const estimatePending = valuationSeeking || valuation?.order_units !== units || (!!fees && valuation?.fee_config !== fees);
  const unit = typeof pcf?.creation_redemption_unit === 'number' ? pcf.creation_redemption_unit : null;
  const quantity = reference?.quantity;
  const cash = reference?.cash;
  const unfinishedCycle = execution.data?.cycles?.find(c => c.status !== '已完成');
  const cycle = unfinishedCycle ?? execution.data?.cycles?.find(c => c.code === code);
  const cycleActive = cycle?.status === '执行中';
  const executionLocked = !!execution.data?.automation || !!unfinishedCycle || execution.busy || !execution.data;
  const starting = useRef(false);
  const [submittingCycle, setSubmittingCycle] = useState(false);
  const steps = direction === '申购' ? ['买入股票篮子', '申购 ETF', '卖出 ETF'] : ['买入 ETF', '赎回 ETF', '卖出股票篮子'];
  const cycleSteps = cycle?.direction === '赎回' ? ['买入 ETF', '赎回 ETF', '卖出股票篮子'] : ['买入股票篮子', '申购 ETF', '卖出 ETF'];
  const currentStage = cycle ? `${String(cycle.phase).padStart(2, '0')} ${cycleSteps[cycle.phase - 1] ?? '执行'}` : '';
  const stepState = (index: number) => {
    if (submittingCycle || !cycle || cycle.code !== code || cycle.direction !== direction) return '';
    if (cycle.status === '已完成' || index + 1 < cycle.phase) return 'step-complete';
    if (index + 1 === cycle.phase) return cycleActive ? 'step-active' : 'step-stopped';
    return '';
  };
  return <>
    {limitKind && <BasketLimitsDialog code={code} date={date} clock={clock} kind={limitKind} onClose={() => setLimitKind(null)}/>}
    {feesOpen && <FeeSettings config={fees} valuation={valuation?.fee_config === fees ? valuation : undefined} direction={direction} onClose={() => setFeesOpen(false)} onSave={value => { localStorage.setItem(FEE_STORAGE, value); setFees(value); }}/>}
    {detailsOpen && <EtfDetailsDialog code={code} date={date} onClose={() => setDetailsOpen(false)}/>}
    <section className="panel trade real-trade">
      <div className="instrument"><div><span className="eyebrow">当前交易标的</span><h2><span className="instrument-name" title={name}>{name}</span><small>{code}</small></h2></div>
        <div className="instrument-actions"><button className="detail-link" onClick={() => setDetailsOpen(true)}>ETF 详情</button>
      <section className="volume-reference" aria-label="成交量参考预警（估算）">
        <div className="quota-limits">{[reference?.creation, reference?.redemption].map((r, i) =>
          <div className="quota-limit" key={i}>
            <span>{i === 0 ? '申购上限' : '赎回上限'}</span>
            <strong>{r?.unlimited ? '不限额' : show(r?.limit)}{!r?.unlimited && r?.limit != null && <small> 份</small>}</strong>
            {!r?.unlimited && r?.limit != null && <span
              className={'volume-status ' + (r?.status ?? 'unknown')}
              title={`成交量 / 上限（估算），预警阈值 ${show(reference?.warning_threshold_percent)}%`}
            >（{r.comparison_percent == null ? '—' : show(r.comparison_percent, 1) + '%'}）</span>}
          </div>
        )}</div>
        {referenceError && <div role="alert" className="reference-error">{referenceError}</div>}
      </section>
        </div>
      </div>
      <div className="direction"><button className={'premium-direction' + (direction === '申购' ? ' chosen' : '')} disabled={executionLocked} aria-pressed={direction === '申购'} onClick={() => setDirection('申购')}>溢价申购套利</button><button className={'discount-direction' + (direction === '赎回' ? ' chosen' : '')} disabled={executionLocked} aria-pressed={direction === '赎回'} onClick={() => setDirection('赎回')}>折价赎回套利</button></div>
      <div className="configuration"><div><label>最小申赎单位</label><b>{show(unit)} <small>份</small></b></div><div><label>本次 ETF 数量</label><b aria-busy={referencePending} title={referencePending ? "正在更新数量" : undefined}>{show(quantity)} <small>份</small></b></div><div><label htmlFor="real-units">申赎单位数</label><input id="real-units" disabled={executionLocked} type="number" min="1" step="1" value={units} onChange={e => setUnits(Math.max(1, Math.floor(+e.target.value) || 1))}/></div></div>
      {valuationError && <div role="alert" className="reference-error">{valuationError}</div>}
      <div className="estimate"><div><span>{fees ? '预期净利润' : '预期利润（未扣费用）'}</span><strong aria-busy={estimatePending}
        className={typeof profit === 'number' ? profit > 0 ? 'profit-gain' : profit < 0 ? 'profit-loss' : undefined : undefined}
        title={estimatePending ? '正在更新' : profit == null ? String(valuation?.iopv_status === 'ok' ? '缺少对应方向 ETF 盘口' : valuation?.iopv_status ?? '加载中') : undefined}>{show(profit, 2)}</strong></div>
        <dl>
          <div><dt>申赎篮子估值</dt><dd aria-busy={estimatePending}>{show(valuation?.order_basket_value, 2)} 元</dd></div>
          <div><dt>预估现金差额 × 单位数</dt><dd aria-busy={referencePending} title={referencePending ? "正在更新现金差额" : undefined}>{show(cash)} 元</dd></div>
          <div><dt>全周期预估费用<button className="fee-setting-link" disabled={executionLocked} aria-label="费用设置" title="费用设置" onClick={() => setFeesOpen(true)}><Settings size={14}/></button></dt><dd aria-busy={estimatePending}>{fees ? show(valuation?.[direction === '申购' ? 'order_premium_fees' : 'order_discount_fees'], 2) + ' 元' : '待配置'}</dd></div>
          <div><dt>当前篮子</dt><dd className="basket-limit-counts">{(['up', 'down', 'suspended', 'unknown'] as const).map((kind, i) => <button key={kind} className={i === 0 ? 'profit-gain' : i === 1 ? 'profit-loss' : ''} onClick={() => setLimitKind(kind)}>{['涨停', '跌停', '停牌', '未知'][i]} {show(valuation?.['basket_limit_' + kind])} 只</button>)}</dd></div>
          <div><dt>申赎状态（PCF 原文）</dt><dd>{show(pcf?.creation_redemption)}</dd></div></dl>
      </div>
      <div className="execution-heading"><h3>人工执行</h3><span>{!pcf ? '暂无当日 PCF' : valuationSeeking || referencePending ? '正在定位回放…' : execution.busy ? '处理中' : '快照撮合'}</span></div>
      <ExecutionQuotes key={`${code}:${direction}`} code={code} direction={direction} disabled={executionLocked} onChange={setQuotes}/>
      <div className="steps execution-step-row">{steps.map((step, i) => {
        const asset = (direction === '申购' ? i === 0 : i === 2) ? 'stock' : 'etf';
        return <button key={step} className={stepState(i)} aria-current={stepState(i) === 'step-active' ? 'step' : undefined} disabled={executionLocked || estimatePending || referencePending || !quotes || !pcf} title={i === 1 ? '按当日 PCF 即时模拟转换持仓' : '按当前报价配置提交委托'}
          onClick={() => { playback.onPause(); if (i === 1) void execution.convert(code, units, direction, fees); else if (quotes) void execution.submit(code, units, direction, asset, quotes[asset]); }}><span>{stepState(i) === 'step-complete' ? '✓' : `0${i + 1}`}</span>{step}</button>;
      })}
        <button className="primary" disabled={executionLocked || estimatePending || referencePending || !quotes || !pcf} onClick={async () => {
          if (!quotes || starting.current || executionLocked) return;
          starting.current = true;
          setSubmittingCycle(true);
          playback.onResume();
          try {
            if (!await execution.startCycle(code, units, direction, quotes, fees)) playback.onPause();
          } finally { starting.current = false; setSubmittingCycle(false); }
        }}>{submittingCycle ? '正在提交…' : '一键执行'}</button>
      </div>
      {(submittingCycle || cycle) && <div className="execution-actions cycle-progress">
        <span role="status" aria-live="polite">{submittingCycle ? <strong>提交准备 · 正在准备行情与委托</strong> : cycle && <>
          {cycle.code !== code && <span>{cycle.code} · </span>}
          <strong>{cycle.status === '已完成' ? '整轮已完成' : `${currentStage} · ${cycle.status === '执行中' ? (playback.playing ? '执行中' : '已暂停') : cycle.status}`}</strong>
          <span className="cycle-progress-message">{cycle.message}</span>
        </>}</span>
        {!submittingCycle && cycleActive && <button disabled={execution.busy} onClick={() => { playback.onPause(); void execution.stopCycle(cycle.id); }}>停止整轮</button>}
      </div>}
      {execution.error && <div className="reference-error" role="alert">{execution.error}</div>}
      {execution.data?.conversions?.[0]?.code === code && (!cycle || execution.data.conversions[0].time > cycle.started) && <div className="execution-conversion-status" role="status">{execution.data.conversions[0].direction} {execution.data.conversions[0].status}{execution.data.conversions[0].reason && ` · ${execution.data.conversions[0].reason}`}</div>}
    </section>
    <ExecutionRecords direction={direction} onDirection={setDirection} fees={fees} quotes={quotes} execution={execution} code={code} date={date} clock={clock} reload={reload} {...playback}/>
  </>;
}
