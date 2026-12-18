import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import VirtualRows from './VirtualRows';
import { show, type Row } from './real-data';
import { clockText } from './replay-clock';
export default function BasketLimitsDialog({ code, date, clock, kind, onClose }: { code: string; date: string; clock: number; kind: string; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [time] = useState(Math.floor(clock));
  const [rows, setRows] = useState<Row[] | null>(null);
  const [error, setError] = useState('');
  const title = kind === 'up' ? '涨停' : kind === 'down' ? '跌停' : kind === 'suspended' ? '停牌' : '未知';
  useEffect(() => { const d = dialog.current!; d.showModal(); return () => d.close(); }, []);
  useEffect(() => {
    const controller = new AbortController();
    fetch('/api/iopv?' + new URLSearchParams({ code, date, time: String(time), limits: kind }), { signal: controller.signal }).then(async r => {const b = await r.json(); if (!r.ok) throw new Error(b.error || r.statusText); return b;}).then(b => setRows(b.rows)).catch(e => {if (!controller.signal.aborted) setError(String(e));});
    return () => controller.abort();
  }, [code, date, time, kind]);
  return createPortal(<dialog ref={dialog} className="etf-dialog basket-limits-dialog" aria-label="篮子涨跌停明细" onCancel={e => {e.preventDefault(); onClose();}}><div className="etf-dialog-bar"><strong>{code} · {title} · {clockText(time)} · {rows?.length ?? '—'} 只</strong><button autoFocus onClick={onClose}>关闭 ×</button></div><div className="basket-limits-content">{error ? <div role="alert">{error}</div> : !rows ? <div>加载中…</div> : <VirtualRows count={rows.length} label="篮子涨跌停明细" headers={['代码','名称','篮子数量',kind === 'suspended' ? '除权昨收' : '最新价','涨停价','跌停价','替代标志','替代金额','申购替代金额','赎回替代金额','申购保证金','赎回保证金','原因']} renderRow={i => <tr key={i}>{['con_code','con_name','qty',kind === 'suspended' ? 'reference' : 'last','up_limit','down_limit','sub_flag','sca','sub_cc','red_cc','cpr','rdr','reason'].map(k => <td key={k}>{show(rows[i][k])}</td>)}</tr>}/>}</div></dialog>, document.body);
}
