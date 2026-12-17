import { useEffect, useState } from 'react';

export type QuoteRule = { mode: 'latest' | 'fixed' | 'book'; price: string; side: 'bid' | 'ask'; level: number };
export type QuoteSettings = { etf: QuoteRule; stock: QuoteRule };

export default function ExecutionQuotes({ code, direction, onChange, disabled = false }: { code: string; direction: string; disabled?: boolean; onChange: (settings: QuoteSettings) => void }) {
  const storageKey = `etf-replay-quotes:${code}:${direction}`;
  const [settings, setSettings] = useState<QuoteSettings>(() => {
    const defaults: QuoteSettings = {
      etf: { mode: 'latest', price: '', side: direction === '申购' ? 'bid' : 'ask', level: 1 },
      stock: { mode: 'latest', price: '', side: direction === '申购' ? 'ask' : 'bid', level: 1 },
    };
    try { return JSON.parse(localStorage.getItem(storageKey) ?? 'null') ?? defaults; }
    catch { return defaults; }
  });
  useEffect(() => { localStorage.setItem(storageKey, JSON.stringify(settings)); }, [settings, storageKey]);
  useEffect(() => { onChange(settings); }, [settings, onChange]);
  function update(asset: keyof QuoteSettings, patch: Partial<QuoteRule>) {
    setSettings(current => ({ ...current, [asset]: { ...current[asset], ...patch } }));
  }
  return <div className="execution-quotes">{(['etf', 'stock'] as const).map(asset => {
    const rule = settings[asset];
    const label = asset === 'etf' ? 'ETF' : '股票';
    const buy = asset === 'etf' ? direction === '赎回' : direction === '申购';
    return <div className="execution-quote" key={asset}>
      <label htmlFor={`quote-${asset}`}>{label} {buy ? '买入' : '卖出'}</label>
      <select disabled={disabled} id={`quote-${asset}`} aria-label={`${label}报价方式`} value={rule.mode === 'book' ? `${rule.side}-${rule.level}` : rule.mode} onChange={e => {
        const value = e.target.value;
        if (value === 'fixed' || value === 'latest') update(asset, { mode: value });
        else {
          const [side, level] = value.split('-');
          update(asset, { mode: 'book', side: side as QuoteRule['side'], level: Number(level) });
        }
      }}>
        <option value="fixed">固定价格</option><option value="latest">最新价</option>
        {(['bid', 'ask'] as const).flatMap(side => ['一', '二', '三', '四', '五', '六', '七', '八', '九', '十'].map((level, i) =>
          <option key={`${side}-${i + 1}`} value={`${side}-${i + 1}`}>{side === 'bid' ? '买' : '卖'}{level}</option>))}
      </select>
      {rule.mode === 'fixed' && <input disabled={disabled} aria-label={`${label}固定价格`} type="number" min="0" step="0.001" placeholder="价格 / 元" value={rule.price} onChange={e => update(asset, { price: e.target.value })}/>}
    </div>;
  })}</div>;
}
