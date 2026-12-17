import { useState } from 'react';
import { Star } from 'lucide-react';
import { funds, quote, money } from './simulation';

type SortKey = 'code' | 'bid' | 'ask' | 'nav' | 'premium' | 'discount' | 'unit' | 'count';
const columns: { key: SortKey; label: string }[] = [
  { key: 'code', label: '代码' }, { key: 'premium', label: '申购净利/元' },
  { key: 'discount', label: '赎回净利/元' }, { key: 'bid', label: '买一' },
  { key: 'ask', label: '卖一' }, { key: 'nav', label: '篮子净值*' },
  { key: 'unit', label: '申赎单位/份' }, { key: 'count', label: '成分数' },
];
export default function FundTable({ tick, selected, onSelect }: { tick: number; selected: number; onSelect: (index: number) => void }) {
  const [search, setSearch] = useState('');
  const [favorites, setFavorites] = useState([0, 1]);
  const [onlyFavorites, setOnlyFavorites] = useState(false);
  const [sort, setSort] = useState<SortKey>('premium');
  const [descending, setDescending] = useState(true);
  const rows = funds.map((f, index) => ({ ...f, ...quote(index, tick), index }))
    .filter(f => (!onlyFavorites || favorites.includes(f.index)) && (f.code + f.name).toLowerCase().includes(search.toLowerCase()))
    .sort((a, b) => (typeof a[sort] === 'string' ? String(a[sort]).localeCompare(String(b[sort])) : Number(a[sort]) - Number(b[sort])) * (descending ? -1 : 1));
  function toggleSort(key: SortKey) { if (key === sort) setDescending(!descending); else { setSort(key); setDescending(key !== 'code'); } }
  return <section className="panel market-panel">
    <div className="market-toolbar"><h2>ETF 行情</h2><button className={!onlyFavorites ? 'active' : ''} onClick={() => setOnlyFavorites(false)}>全部</button><button className={onlyFavorites ? 'active' : ''} onClick={() => setOnlyFavorites(true)}>自选</button><input aria-label="搜索 ETF" placeholder="代码 / 名称" value={search} onChange={e => setSearch(e.target.value)}/><span>{rows.length} / {funds.length}</span></div>
    <div className="market-scroll"><table className="market-table"><thead><tr><th>☆</th><th>#</th>{columns.map((column, i) => [
      <th key={column.key} aria-sort={sort === column.key ? descending ? 'descending' : 'ascending' : 'none'}><button onClick={() => toggleSort(column.key)}>{column.label}{sort === column.key ? descending ? ' ↓' : ' ↑' : ''}</button></th>,
      i === 0 ? <th key="name">名称</th> : null,
    ])}</tr></thead><tbody>{rows.map((f, i) => <tr key={f.code} className={selected === f.index ? 'selected' : ''} onClick={() => onSelect(f.index)} aria-selected={selected === f.index}>
      <td><button className="favorite-button" aria-label={'自选 ' + f.code} aria-pressed={favorites.includes(f.index)} onClick={e => { e.stopPropagation(); setFavorites(old => old.includes(f.index) ? old.filter(v => v !== f.index) : [...old, f.index]); }}><Star size={11} fill={favorites.includes(f.index) ? 'currentColor' : 'none'}/></button></td>
      <td className="row-number">{i + 1}</td><td><button className="symbol-button" onClick={e => { e.stopPropagation(); onSelect(f.index); }}>{f.code}</button></td><td className="fund-name">{f.name}</td>
      <td className={f.premium >= 0 ? 'positive' : 'negative'}>{money(f.premium)}</td><td className={f.discount >= 0 ? 'positive' : 'negative'}>{money(f.discount)}</td>
      <td>{f.bid.toFixed(3)}</td><td>{f.ask.toFixed(3)}</td><td>{f.nav.toFixed(4)}</td><td>{f.unit.toLocaleString()}</td><td>{f.count}</td>
    </tr>)}</tbody></table>{!rows.length && <div className="empty">没有匹配的 ETF</div>}</div>
    <div className="market-status">每申赎单位净利 · 已扣演示费用 <span>*模拟篮子净值，非真实 IOPV · 更多列可横向滚动</span></div>
  </section>;
}
