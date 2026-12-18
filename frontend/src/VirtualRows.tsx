import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import './virtual-rows.css';

const ROW = 30, BUFFER = 6;
export default function VirtualRows({ count, headers, renderRow, label = '记录' }: { count: number; headers: string[]; renderRow: (index: number) => ReactNode; label?: string }) {
  const host = useRef<HTMLDivElement>(null);
  const [viewport, setViewport] = useState({ top: 0, height: 300 });
  const frame = useRef<number | null>(null);
  const measure = () => {
    if (frame.current !== null) return;
    frame.current = requestAnimationFrame(() => { frame.current = null; const e = host.current; if (e) setViewport({ top: e.scrollTop, height: e.clientHeight }); });
  };
  useLayoutEffect(() => {
    const e = host.current!; const observer = new ResizeObserver(measure); observer.observe(e); measure();
    return () => { observer.disconnect(); if (frame.current !== null) cancelAnimationFrame(frame.current); frame.current = null; };
  }, []);
  useLayoutEffect(() => { const e = host.current!; const max = Math.max(0, (count + 1) * ROW - e.clientHeight); if (e.scrollTop > max) e.scrollTop = max; measure(); }, [count]);
  const start = Math.max(0, Math.min(Math.max(0, count - 1), Math.floor(Math.max(0, viewport.top - ROW) / ROW) - BUFFER));
  const end = Math.min(count, start + Math.ceil(viewport.height / ROW) + BUFFER * 2 + 1);
  return <div className="execution-scroll virtual-records" ref={host} onScroll={measure} aria-label={label}>
    <table aria-rowcount={count + 1}><thead><tr>{headers.map(h => <th key={h}>{h}</th>)}</tr></thead><tbody>
      {start > 0 && <tr className="row-spacer" aria-hidden="true"><td colSpan={headers.length} style={{ height: start * ROW }}/></tr>}
      {Array.from({ length: end - start }, (_, i) => renderRow(start + i))}
      {end < count && <tr className="row-spacer" aria-hidden="true"><td colSpan={headers.length} style={{ height: (count - end) * ROW }}/></tr>}
      {!count && <tr><td colSpan={headers.length} className="account-empty">暂无记录</td></tr>}
    </tbody></table>
  </div>;
}
