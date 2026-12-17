import { memo, useLayoutEffect, useRef, useState } from 'react';
import { show, type Row } from './real-data';

const ROW_HEIGHT = 28;
const HEADER_HEIGHT = 28;
const BUFFER = 6;
const columns = [
  ['ts_code', '代码'], ['csname', '名称'], ['creation_redemption_unit', '申赎单位/份'],
  ['nav', 'PCF 净值'], ['estimated_cash_component', '预估现金差额'],
  ['creation_redemption', '申赎状态'], ['ann_date', '披露日期'], ['trade_date', 'PCF 交易日期'],
];
type Props = {
  rows: Row[]; selected: string; loading: boolean; sort: string; descending: boolean;
  onSelect: (code: string) => void; onSort: (key: string) => void;
};

export default memo(function VirtualEtfTable({ rows, selected, loading, sort, descending, onSelect, onSort }: Props) {
  const viewport = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(0);
  useLayoutEffect(() => {
    const element = viewport.current!;
    const observer = new ResizeObserver(() => setHeight(element.clientHeight));
    observer.observe(element);
    setHeight(element.clientHeight);
    return () => observer.disconnect();
  }, []);
  useLayoutEffect(() => {
    viewport.current!.scrollTop = 0;
    setScrollTop(0);
  }, [rows]);
  const start = Math.min(rows.length, Math.max(0, Math.floor(Math.max(0, scrollTop - HEADER_HEIGHT) / ROW_HEIGHT) - BUFFER));
  const end = Math.min(rows.length, start + Math.ceil(height / ROW_HEIGHT) + BUFFER * 2 + 1);
  return <div ref={viewport} className="market-scroll" onScroll={e => setScrollTop(e.currentTarget.scrollTop)}>
    <table className="market-table virtual-etf-table" aria-rowcount={rows.length + 1}>
      <thead><tr aria-rowindex={1}>{columns.map(([key, label]) => <th key={key}
        aria-sort={sort === key ? descending ? 'descending' : 'ascending' : 'none'}>
        <button onClick={() => onSort(key)}>{label}{sort === key ? descending ? ' ↓' : ' ↑' : ''}</button>
      </th>)}<th>申购净利</th><th>赎回净利</th></tr></thead>
      <tbody>
        {start > 0 && <tr className="virtual-spacer" aria-hidden="true"><td colSpan={10} style={{ height: start * ROW_HEIGHT }}/></tr>}
        {rows.slice(start, end).map((row, index) => <tr key={String(row.ts_code)} data-etf-row
          aria-rowindex={start + index + 2} aria-selected={row.ts_code === selected}
          className={(row.ts_code === selected ? 'selected ' : '') + ((start + index) % 2 ? 'stripe' : '')}
          onClick={() => onSelect(String(row.ts_code))}>
          <td><button className="symbol-button" onClick={e => { e.stopPropagation(); onSelect(String(row.ts_code)); }}>{show(row.ts_code)}</button></td>
          <td className="fund-name" title={show(row.csname ?? row.etf_name)}>{show(row.csname ?? row.etf_name)}</td>
          {columns.slice(2).map(([key]) => <td key={key} title={show(row[key])}>{show(row[key])}</td>)}
          <td>待计算</td><td>待计算</td>
        </tr>)}
        {end < rows.length && <tr className="virtual-spacer" aria-hidden="true"><td colSpan={10} style={{ height: (rows.length - end) * ROW_HEIGHT }}/></tr>}
      </tbody>
    </table>
    {!loading && !rows.length && <div className="empty">无匹配数据</div>}
  </div>;
});
