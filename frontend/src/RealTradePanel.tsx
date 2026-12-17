import { useState } from 'react';
import { show, type Row } from './real-data';
import EtfDetailsDialog from './EtfDetailsDialog';
import { useVolumeReference } from './useVolumeReference';
import { useIopv } from './useIopv';
import ExecutionQuotes from './ExecutionQuotes';

export default function RealTradePanel({ code, date, name, pcf, clock, reload }: {
  code: string; date: string; name: string; pcf?: Row; clock: number; reload: number;
}) {
  const [direction, setDirection] = useState('申购');
  const [units, setUnits] = useState(1);
  const [tab, setTab] = useState('套利周期');
  const [detailsOpen, setDetailsOpen] = useState(false);
  const { data: reference, pending: referencePending, error: referenceError } = useVolumeReference(code, date, clock, units, reload);
  const { valuations, error: valuationError } = useIopv(date, clock, reload, code, units);
  const valuation = valuations.find(row => row.ts_code === code);
  const profit = valuation?.[direction === '申购' ? 'order_premium_profit' : 'order_discount_profit'];
  const estimatePending = valuation?.order_units !== units;
  const unit = typeof pcf?.creation_redemption_unit === 'number' ? pcf.creation_redemption_unit : null;
  const quantity = reference?.quantity;
  const cash = reference?.cash;
  const steps = direction === '申购' ? ['买入股票篮子', '申购 ETF', '卖出 ETF'] : ['买入 ETF', '赎回股票', '卖出股票篮子'];
  return <>
    {detailsOpen && <EtfDetailsDialog code={code} date={date} onClose={() => setDetailsOpen(false)}/>}
    <section className="panel trade real-trade">
      <div className="instrument"><div><span className="eyebrow">当前交易标的</span><h2>{name} <small>{code}</small></h2></div>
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
      <div className="direction"><button className={direction === '申购' ? 'chosen' : ''} onClick={() => setDirection('申购')}>溢价申购套利</button><button className={direction === '赎回' ? 'chosen blue' : ''} onClick={() => setDirection('赎回')}>折价赎回套利</button></div>
      <div className="configuration"><div><label>最小申赎单位</label><b>{show(unit)} <small>份</small></b></div><div><label>本次 ETF 数量</label><b aria-busy={referencePending} title={referencePending ? "正在更新数量" : undefined}>{show(quantity)} <small>份</small></b></div><div><label htmlFor="real-units">申赎单位数</label><input id="real-units" type="number" min="1" step="1" value={units} onChange={e => setUnits(Math.max(1, Math.floor(+e.target.value) || 1))}/></div></div>
      {valuationError && <div role="alert" className="reference-error">{valuationError}</div>}
      <div className="estimate"><div><span>预期利润（未扣费用）</span><strong aria-busy={estimatePending}
        className={typeof profit === 'number' ? profit > 0 ? 'profit-gain' : profit < 0 ? 'profit-loss' : undefined : undefined}
        title={estimatePending ? '正在更新' : profit == null ? String(valuation?.iopv_status === 'ok' ? '缺少对应方向 ETF 盘口' : valuation?.iopv_status ?? '加载中') : undefined}>{show(profit, 2)}</strong></div>
        <dl>
          <div><dt>申赎篮子估值</dt><dd aria-busy={estimatePending}>{show(valuation?.order_basket_value, 2)} 元</dd></div>
          <div><dt>预估现金差额 × 单位数</dt><dd aria-busy={referencePending} title={referencePending ? "正在更新现金差额" : undefined}>{show(cash)} 元</dd></div>
          <div><dt>全周期交易费用</dt><dd>待配置</dd></div>
          <div><dt>申赎状态（PCF 原文）</dt><dd>{show(pcf?.creation_redemption)}</dd></div></dl>
      </div>
      <div className="execution-heading"><h3>人工执行</h3><span>撮合待接入</span></div>
      <ExecutionQuotes key={`${code}:${direction}`} code={code} direction={direction}/>
      <div className="steps">{steps.map((step, i) => <button key={step} disabled title="真实数据执行模型尚未接入"><span>0{i + 1}</span>{step}</button>)}</div>
      <div className="execution-actions"><button className="primary" disabled>启动整轮套利</button><button disabled>暂停后续步骤</button></div>
    </section>
    <section className="panel records"><div className="records-header"><div className="tabs">{['套利周期', '委托与成交', '剩余持仓', '事件日志'].map(t => <button key={t} className={tab === t ? 'active' : ''} onClick={() => setTab(t)}>{t}</button>)}</div></div><div className="empty"><b>{tab === '套利周期' ? '暂无套利周期' : tab === '委托与成交' ? '暂无委托与成交' : tab === '剩余持仓' ? '暂无持仓' : '暂无执行事件'}</b><span>当前标的 {code} · {date}</span></div></section>
  </>;
}
