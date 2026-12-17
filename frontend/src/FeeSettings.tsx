import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { show, type Row } from './real-data';
import './fees.css';
export const FEE_STORAGE = 'etf-replay-fees-v1';
const fields = [['stock_buy','买入股票佣金'],['stock_sell','卖出股票佣金'],['stamp','卖出股票印花税'],['etf_buy','买入 ETF 佣金'],['etf_sell','卖出 ETF 佣金'],['creation','申购 ETF 费用'],['redemption','赎回 ETF 费用']] as const;
export function savedFees(): string {
  try { const raw = localStorage.getItem(FEE_STORAGE); const value = raw ? JSON.parse(raw) : null; if (raw && value && fields.every(([key]) => Number.isFinite(value[key]) && value[key] >= 0)) return raw; } catch { /* No saved configuration. */ }
  return '';
}
export default function FeeSettings({ config, valuation, direction, onSave, onClose }: { config: string; valuation?: Row; direction: string; onSave: (value: string) => void; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [draft, setDraft] = useState<Record<string, string>>(() => {
    const value = config ? JSON.parse(config) : {};
    return Object.fromEntries([...fields.map(([key]) => [key, value[key] == null ? '' : String(value[key])]), ['creation_mode', value.creation_mode ?? 'rate'], ['redemption_mode', value.redemption_mode ?? 'rate']]);
  });
  useEffect(() => { const element = dialog.current!; element.showModal(); return () => element.close(); }, []);
  const relevant = direction === '申购' ? ['stock_buy','creation','etf_sell'] : ['etf_buy','redemption','stock_sell','stamp'];
  return createPortal(<dialog ref={dialog} className="fee-dialog" aria-label="费用设置" onCancel={e => { e.preventDefault(); onClose(); }}>
    <div className="fee-heading"><strong>费用设置</strong><button type="button" onClick={onClose} aria-label="关闭费用设置">关闭 ×</button></div>
    <form onSubmit={e => { e.preventDefault(); const value = { ...draft, ...Object.fromEntries(fields.map(([key]) => [key, Number(draft[key])])) }; onSave(JSON.stringify(value)); onClose(); }}>
      <div className="fee-fields">{fields.map(([key, label]) => <label key={key}><span>{label}</span><input aria-label={label} type="number" required min="0" step="any" value={draft[key]} onChange={e => setDraft({...draft, [key]:e.target.value})}/>{key === 'creation' || key === 'redemption' ? <select aria-label={label + '计费方式'} value={draft[key + '_mode']} onChange={e => setDraft({...draft, [key + '_mode']:e.target.value})}><option value="rate">万分之</option><option value="unit">元／申赎单位</option></select> : <span>万分之</span>}</label>)}</div>
      <div className="fee-basis">股票按实物篮子最新价估值；ETF 买入按卖一、卖出按买一；申赎费率按 IOPV × 份数。佣金按比例计算，不含最低收费。</div>
      {config && <div className="fee-breakdown"><strong>当前配置估算 · {direction === '申购' ? '溢价申购' : '折价赎回'}</strong>{relevant.map(key => <div key={key}><span>{fields.find(([field]) => field === key)?.[1]}</span><b>{show(valuation?.['fee_' + key], 2)} 元</b></div>)}<div className="fee-total"><span>全周期预估费用</span><b>{show(valuation?.[direction === '申购' ? 'order_premium_fees' : 'order_discount_fees'], 2)} 元</b></div></div>}
      <div className="fee-actions"><button type="button" onClick={onClose}>取消</button><button className="primary" type="submit">保存</button></div>
    </form>
  </dialog>, document.body);
}
