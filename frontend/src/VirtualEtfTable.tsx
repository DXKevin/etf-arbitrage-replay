import { memo, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { show, type Row } from './real-data';

const ROW_HEIGHT = 28;
const HEADER_HEIGHT = 28;
const BUFFER = 6;
const DEFAULT_WIDTHS = [100, 128, 90, 100, 95, 120, 140, 150, 175, 150, 175];
const columns = [
  ['ts_code', '代码'], ['csname', '名称'],
  ['calculated_iopv', 'IOPV'], ['adjusted_iopv', '修正 IOPV'], ['premium_rate', '溢价率'],
  ['calculated_cash_component', '预估现金差额'], ['premarket_cash_component', '盘前预估现金差额'],
  ['premium_expected_profit', '溢价套利预期利润'], ['adjusted_premium_expected_profit', '修正溢价套利预期利润'],
  ['discount_expected_profit', '折价套利预期利润'], ['adjusted_discount_expected_profit', '修正折价套利预期利润'],
];
type Props = {
  rows: Row[]; selected: string; loading: boolean; sort: string; descending: boolean;
  onSelect: (code: string) => void; onSort: (key: string) => void;
  favorites: string[]; onToggleFavorite: (code: string) => void; emptyContent?: ReactNode;
};

export default memo(function VirtualEtfTable({ rows, selected, loading, sort, descending, onSelect, onSort, favorites, onToggleFavorite, emptyContent }: Props) {
  const viewport = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(0);
  const [viewportWidth, setViewportWidth] = useState(0);
  const [widths, setWidths] = useState(DEFAULT_WIDTHS);
  const drag = useRef<{ index: number; x: number; widths: number[] } | null>(null);
  const pendingFrame = useRef<number | null>(null);
  const nextWidths = useRef(widths);
  const totalWidth = widths.reduce((sum, width) => sum + width, 0);
  const displayedWidths = widths.map((width, index) => index === widths.length - 1 ? width + Math.max(0, viewportWidth - totalWidth) : width);
  function scheduleWidths(next: number[]) {
    nextWidths.current = next;
    if (pendingFrame.current !== null) return;
    pendingFrame.current = requestAnimationFrame(() => {
      pendingFrame.current = null;
      setWidths(nextWidths.current);
    });
  }
  useLayoutEffect(() => {
    const element = viewport.current!;
    const observer = new ResizeObserver(() => { setHeight(element.clientHeight); setViewportWidth(element.clientWidth); });
    observer.observe(element);
    setHeight(element.clientHeight);
    setViewportWidth(element.clientWidth);
    return () => { observer.disconnect(); if (pendingFrame.current !== null) cancelAnimationFrame(pendingFrame.current); };
  }, []);
  useLayoutEffect(() => {
    viewport.current!.scrollTop = 0;
    setScrollTop(0);
  }, [rows.length, sort, descending]);
  const start = Math.min(rows.length, Math.max(0, Math.floor(Math.max(0, scrollTop - HEADER_HEIGHT) / ROW_HEIGHT) - BUFFER));
  const end = Math.min(rows.length, start + Math.ceil(height / ROW_HEIGHT) + BUFFER * 2 + 1);
  return <div ref={viewport} className="market-scroll" onScroll={e => setScrollTop(e.currentTarget.scrollTop)}>
    <table className="market-table virtual-etf-table" aria-rowcount={rows.length + 1} style={{ width: Math.max(totalWidth, viewportWidth) }}>
      <colgroup>{displayedWidths.map((width, i) => <col key={columns[i][0]} style={{ width }}/>)}</colgroup>
      <thead><tr aria-rowindex={1}>{columns.map(([key, label], index) => <th key={key}
        className={index < 2 ? 'frozen-column' : undefined}
        style={index < 2 ? { left: index === 0 ? 0 : displayedWidths[0] } : undefined}
        aria-sort={sort === key ? descending ? 'descending' : 'ascending' : 'none'}>
        <button className="column-sort" title={key === 'premium_rate' ? '(ETF 最新成交价 / IOPV − 1) × 100%' : key.endsWith('expected_profit') ? `${label}：元 / 最小申赎单位，未扣费用` : label} onClick={() => onSort(key)}>{label}{sort === key ? descending ? ' ↓' : ' ↑' : ''}</button>
        <span className="column-resizer" role="separator" aria-label={'调整' + label + '列宽'}
          aria-orientation="vertical" aria-valuenow={Math.round(displayedWidths[index])} aria-valuemin={60} tabIndex={0}
          title="拖动调整列宽，双击恢复默认"
          onPointerDown={event => {
            if (event.button !== 0) return;
            event.preventDefault(); event.stopPropagation();
            drag.current = { index, x: event.clientX, widths: [...displayedWidths] };
            event.currentTarget.setPointerCapture(event.pointerId);
          }}
          onPointerMove={event => {
            if (!drag.current || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
            const next = [...drag.current.widths];
            next[index] = Math.max(60, next[index] + event.clientX - drag.current.x);
            scheduleWidths(next);
          }}
          onPointerUp={event => { drag.current = null; if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId); }}
          onLostPointerCapture={() => { drag.current = null; }}
          onDoubleClick={() => { const next = [...widths]; next[index] = DEFAULT_WIDTHS[index]; scheduleWidths(next); }}
          onKeyDown={event => {
            if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
            event.preventDefault();
            const next = [...displayedWidths];
            next[index] = Math.max(60, next[index] + (event.key === 'ArrowRight' ? 10 : -10));
            scheduleWidths(next);
          }}/>
      </th>)}</tr></thead>
      <tbody>
        {start > 0 && <tr className="virtual-spacer" aria-hidden="true"><td colSpan={columns.length} style={{ height: start * ROW_HEIGHT }}/></tr>}
        {rows.slice(start, end).map((row, index) => <tr key={String(row.ts_code)} data-etf-row
          aria-rowindex={start + index + 2} aria-selected={row.ts_code === selected}
          className={(row.ts_code === selected ? 'selected ' : '') + ((start + index) % 2 ? 'stripe' : '')}
          onClick={() => onSelect(String(row.ts_code))}>
          <td className="frozen-column" style={{ left: 0 }}><button className="watchlist-star" aria-pressed={favorites.includes(String(row.ts_code))}
            aria-label={`${favorites.includes(String(row.ts_code)) ? '移除自选' : '添加自选'} ${row.ts_code}`}
            title={favorites.includes(String(row.ts_code)) ? '移除自选' : '添加自选'}
            onClick={e => { e.stopPropagation(); onToggleFavorite(String(row.ts_code)); }}>{favorites.includes(String(row.ts_code)) ? '★' : '☆'}</button><button className="symbol-button" onClick={e => { e.stopPropagation(); onSelect(String(row.ts_code)); }}>{show(row.ts_code)}</button></td>
          <td className="fund-name frozen-column" style={{ left: displayedWidths[0] }} title={show(row.csname ?? row.etf_name)}>{show(row.csname ?? row.etf_name)}</td>
          {columns.slice(2).map(([key]) => <td key={key}
            className={(key.endsWith('expected_profit') || key === 'premium_rate') && typeof row[key] === 'number' ? row[key] > 0 ? 'profit-gain' : row[key] < 0 ? 'profit-loss' : undefined : undefined}
            title={key.endsWith('iopv') && row[key] == null ? String(row.iopv_status ?? '待计算') : show(row[key])}>{show(row[key], key.endsWith('iopv') ? 4 : 2)}{key === 'premium_rate' && typeof row[key] === 'number' ? '%' : ''}</td>)}
        </tr>)}
        {end < rows.length && <tr className="virtual-spacer" aria-hidden="true"><td colSpan={columns.length} style={{ height: (rows.length - end) * ROW_HEIGHT }}/></tr>}
      </tbody>
    </table>
    {!loading && !rows.length && <div className="empty">{emptyContent ?? '无匹配数据'}</div>}
  </div>;
});
