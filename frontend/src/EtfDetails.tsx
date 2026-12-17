import { useEffect, useState } from 'react';
import { dataset, read, show, type Row } from './real-data';

export default function EtfDetails({ code, date, embedded = false }: { code: string; date: string; embedded?: boolean }) {
  const [basic, setBasic] = useState<Row[]>([]), [pcfs, setPcfs] = useState<Row[]>([]), [basket, setBasket] = useState<Row[]>([]);
  const [loading, setLoading] = useState(true), [errors, setErrors] = useState<string[]>([]);
  const [tab, setTab] = useState('申赎篮子');
  useEffect(() => {
    const controller = new AbortController();
    const market = code.endsWith('SH') ? 'sh' : 'sz';
    const params = { start: date, end: date, ts_code: code };
    setLoading(true); setErrors([]);
    Promise.allSettled([
      read(dataset.basic, { ts_code: code }, controller.signal),
      read(dataset.pcf(market), params, controller.signal),
      read(dataset.basket(market), params, controller.signal),
    ]).then(results => {
      if (controller.signal.aborted) return;
      [setBasic, setPcfs, setBasket].forEach((setter, i) => setter(results[i].status === 'fulfilled' ? results[i].value : []));
      setErrors(results.flatMap((r, i) => r.status === 'rejected' ? [['基础信息', 'PCF', '篮子'][i] + '：' + String(r.reason)] : []));
      setLoading(false);
    });
    return () => controller.abort();
  }, [code, date]);
  const pcf = [...pcfs].sort((a, b) => String(b.trade_date).localeCompare(String(a.trade_date)))[0];
  return <div className="etf-details"><header><div><span className="eyebrow">ETF 详情 · 真实数据</span><h1>{show(basic[0]?.csname ?? pcf?.etf_name ?? code)} <small>{code}</small></h1></div>{!embedded && <a className="detail-link" href={'/?etf=' + encodeURIComponent(code) + '&date=' + date}>打开交易工作台</a>}</header>
    <section className="clockbar"><b>资料日期：{date}</b><span>{loading ? '加载中…' : 'PCF ' + pcfs.length + ' 条 · 篮子 ' + basket.length + ' 条'}</span><span className="real-data-note">PCF 按披露日期、篮子按交易日期读取；基础信息为当前快照</span></section>
    {errors.map(e => <div className="data-error" role="alert" key={e}>{e}</div>)}
    <section className="panel"><div className="panel-heading"><h2>申赎清单</h2><span>{code}</span></div><dl className="pcf-fields">{[['披露日期','ann_date'],['PCF 交易日期','trade_date'],['最小申赎单位','creation_redemption_unit'],['申赎允许情况','creation_redemption'],['份额净值','nav'],['预估现金差额','estimated_cash_component'],['前日现金差额（原文）','pre_cash_component'],['单位净值（原文）','navpercu'],['现金替代上限 %','max_cash_ratio'],['申购上限','creation_limit'],['赎回上限','redemption_limit']].map(([label,key]) => <div key={key}><dt>{label}</dt><dd>{show(pcf?.[key])}</dd></div>)}</dl>{!loading && !pcf && <p className="model-note">该披露日期没有此 ETF 的 PCF 记录。</p>}</section>
    <section className="panel real-basket"><div className="records-header"><div className="tabs">{['申赎篮子','PCF 原始记录','基础信息'].map(t => <button key={t} className={tab===t?'active':''} onClick={()=>setTab(t)}>{t}</button>)}</div><span>{basket.length} 条篮子记录</span></div><div className="table-scroll">{tab === '申赎篮子' ? <><table><thead><tr>{['成分代码','名称','数量','交易所','替代标志','申购溢价/保证金','赎回折价/保证金','替代金额','申购替代金额','赎回替代金额'].map(v => <th key={v}>{v}</th>)}</tr></thead><tbody>{basket.map((r,i)=><tr key={i}>{['con_code','con_name','qty','exchange','sub_flag','cpr','rdr','sca','sub_cc','red_cc'].map(k=><td key={k}>{show(r[k])}</td>)}</tr>)}</tbody></table>{!loading && !basket.length && <div className="empty">该日期无篮子记录</div>}</> : <pre>{JSON.stringify(tab === 'PCF 原始记录' ? pcfs : basic, null, 2)}</pre>}</div><p className="model-note">现金替代标志与金额保留原值；PCF 净值不等同于实时 IOPV。</p></section>
  </div>;
}
