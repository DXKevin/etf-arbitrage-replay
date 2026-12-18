import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { CalendarDays } from 'lucide-react';

export default function ReplayDatePicker({ date, onDate }: { date: string; onDate: (date: string) => void }) {
  const button = useRef<HTMLButtonElement>(null), panel = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [year, setYear] = useState(date.slice(0, 4));
  const [month, setMonth] = useState(Number(date.slice(5, 7)));
  const [position, setPosition] = useState({ left: 0, top: 0 });
  const validYear = /^\d{4}$/.test(year) && +year >= 1000 && +year <= 9999;
  const days = validYear ? new Date(+year, month, 0).getDate() : 0;
  const offset = validYear ? (new Date(+year, month - 1, 1).getDay() + 6) % 7 : 0;
  const close = () => { setOpen(false); button.current?.focus(); };
  useEffect(() => {
    if (!open) return;
    const outside = (e: PointerEvent) => { if (!panel.current?.contains(e.target as Node) && !button.current?.contains(e.target as Node)) setOpen(false); };
    const escape = (e: KeyboardEvent) => { if (e.key === 'Escape') { setOpen(false); button.current?.focus(); } };
    const resize = () => setOpen(false);
    document.addEventListener('pointerdown', outside); document.addEventListener('keydown', escape); window.addEventListener('resize', resize);
    panel.current?.querySelector<HTMLButtonElement>('[aria-pressed="true"]')?.focus();
    return () => {document.removeEventListener('pointerdown', outside); document.removeEventListener('keydown', escape); window.removeEventListener('resize', resize);};
  }, [open]);
  useLayoutEffect(() => {
    if (!open || !button.current || !panel.current) return;
    const anchor = button.current.getBoundingClientRect();
    const box = panel.current.getBoundingClientRect();
    const top = anchor.top >= box.height + 14 ? anchor.top - box.height - 6 : anchor.bottom + 6;
    setPosition({
      left: Math.max(8, Math.min(anchor.right - box.width, window.innerWidth - box.width - 8)),
      top: Math.max(8, Math.min(top, window.innerHeight - box.height - 8)),
    });
  }, [open, year, month]);
  function move(delta: number) { const d = new Date(+year, month - 1 + delta, 1); setYear(String(d.getFullYear())); setMonth(d.getMonth() + 1); }
  return <><button ref={button} type="button" className="replay-date-button" aria-label="回放日期" aria-haspopup="dialog" aria-expanded={open} onClick={() => {
    if (open) {close(); return;}
    setYear(date.slice(0, 4)); setMonth(Number(date.slice(5, 7)));
    setOpen(true);
  }}>{date.replaceAll('-', '/')}<CalendarDays size={13}/></button>{open && createPortal(<div ref={panel} className="replay-calendar" role="dialog" aria-label="选择回放日期" style={position}>
    <div className="calendar-heading"><button aria-label="上个月" disabled={!validYear || (+year === 1000 && month === 1)} onClick={() => move(-1)}>‹</button><input type="number" aria-label="年份" min="1000" max="9999" value={year} onChange={e => setYear(e.target.value)}/><select aria-label="月份" value={month} onChange={e => setMonth(+e.target.value)}>{Array.from({length:12},(_,i)=><option key={i} value={i+1}>{i+1} 月</option>)}</select><button aria-label="下个月" disabled={!validYear || (+year === 9999 && month === 12)} onClick={() => move(1)}>›</button></div>
    <div className="calendar-days">{['一','二','三','四','五','六','日'].map(d=><span key={d}>{d}</span>)}{Array.from({length:offset},(_,i)=><span key={'blank'+i}/>)}{Array.from({length:days},(_,i)=>{const value = `${year}-${String(month).padStart(2,'0')}-${String(i+1).padStart(2,'0')}`;return <button key={value} aria-label={value} aria-pressed={value===date} onClick={()=>{close();onDate(value);}}>{i+1}</button>;})}</div>
    <button className="calendar-cancel" onClick={close}>取消</button>
  </div>, document.body)}</>;
}
