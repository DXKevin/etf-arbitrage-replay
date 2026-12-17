import { useEffect, useState } from 'react';

type QuoteRule = { mode: 'latest' | 'fixed' | 'book'; price: string; side: 'bid' | 'ask'; level: number };
type QuoteSettings = { etf: QuoteRule; stock: QuoteRule };

export default function ExecutionQuotes({ code, direction }: { code: string; direction: string }) {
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
  function update(asset: keyof QuoteSettings, patch: Partial<QuoteRule>) {
    setSettings(current => ({ ...current, [asset]: { ...current[asset], ...patch } }));
  }
  return <div className="execution-quotes">{(['etf', 'stock'] as const).map(asset => {
    const rule = settings[asset];
    const label = asset === 'etf' ? 'ETF' : '股票';
    const buy = asset === 'etf' ? direction === '赎回' : direction === '申购';
    return <div className="execution-quote" key={asset}>
      <label htmlFor={`quote-${asset}`}>{label} {buy ? '买入' : '卖出'}</label>
      <select id={`quote-${asset}`} aria-label={`${label}报价方式`} value={rule.mode} onChange={e => update(asset, { mode: e.target.value as QuoteRule['mode'] })}>
        <option value="fixed">固定价格</option><option value="latest">最新价</option><option value="book">盘口档位</option>
      </select>
      {rule.mode === 'fixed' && <input aria-label={`${label}固定价格`} type="number" min="0" step="0.001" placeholder="价格 / 元" value={rule.price} onChange={e => update(asset, { price: e.target.value })}/>}
      {rule.mode === 'book' && <>
        <select aria-label={`${label}盘口方向`} value={rule.side} onChange={e => update(asset, { side: e.target.value as QuoteRule['side'] })}><option value="bid">买盘</option><option value="ask">卖盘</option></select>
        <select aria-label={`${label}盘口档位`} value={rule.level} onChange={e => update(asset, { level: Number(e.target.value) })}>{Array.from({ length: 10 }, (_, i) => <option key={i + 1} value={i + 1}>{i + 1} 档</option>)}</select>
      </>}
    </div>;
  })}</div>;
}
