export const funds = [
  { code: '510300.SH', name: '沪深300 ETF', price: 3.982, unit: 900000, count: 300 },
  { code: '510050.SH', name: '上证50 ETF', price: 2.716, unit: 1000000, count: 50 },
  { code: '510500.SH', name: '中证500 ETF', price: 5.923, unit: 500000, count: 500 },
  { code: '159915.SZ', name: '创业板 ETF', price: 2.156, unit: 1000000, count: 100 },
  { code: '588000.SH', name: '科创50 ETF', price: 1.032, unit: 1000000, count: 50 },
  { code: '512100.SH', name: '中证1000 ETF', price: 2.471, unit: 1000000, count: 1000 },
  { code: '159919.SZ', name: '沪深300 ETF', price: 4.103, unit: 900000, count: 300 },
  { code: '512880.SH', name: '证券 ETF', price: 1.128, unit: 1000000, count: 50 },
  // Display fixtures only: all prices, unit sizes and constituent counts are illustrative.
  ...[
    ['512000.SH', '券商 ETF'], ['512010.SH', '医药 ETF'], ['512070.SH', '证券保险 ETF'],
    ['512170.SH', '医疗 ETF'], ['512200.SH', '房地产 ETF'], ['512400.SH', '有色金属 ETF'],
    ['512480.SH', '半导体 ETF'], ['512660.SH', '军工 ETF'], ['512690.SH', '酒 ETF'],
    ['512710.SH', '军工龙头 ETF'], ['512760.SH', '芯片 ETF'], ['512800.SH', '银行 ETF'],
    ['512980.SH', '传媒 ETF'], ['513050.SH', '中概互联网 ETF'], ['515000.SH', '科技 ETF'],
    ['515030.SH', '新能源车 ETF'], ['515050.SH', '5G ETF'], ['515180.SH', '红利 ETF'],
    ['515700.SH', '新能车 ETF'], ['515790.SH', '光伏 ETF'], ['516160.SH', '新能源 ETF'],
    ['516510.SH', '云计算 ETF'], ['159995.SZ', '芯片 ETF'], ['159928.SZ', '消费 ETF'],
  ].map(([code, name], i) => ({ code, name, price: 1.05 + i * .071, unit: 1000000, count: 50 })),
];
export type Direction = '申购' | '赎回';
export const legs = { 申购: ['买入股票篮子', '申购 ETF', '卖出 ETF'], 赎回: ['买入 ETF', '赎回股票', '卖出股票篮子'] };
export const money = (n: number) => n.toLocaleString('zh-CN', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
export const time = (tick: number) => { const s = 34200 + tick; return [Math.floor(s / 3600), Math.floor(s / 60) % 60, s % 60].map(x => String(x).padStart(2, '0')).join(':'); };
export function quote(index: number, tick: number, units = 1) {
  const f = funds[index], nav = f.price * (1 + Math.sin(tick / 150 + index) * .001);
  const mid = nav * (1 + Math.sin(tick / 45 + index * 1.9 + 1) * .0018);
  const bid = Math.floor(mid * 1000) / 1000, ask = bid + .001, quantity = f.unit * units;
  const cash = 1200 * units, fees = 450 * units;
  const basketBuy = nav * quantity * 1.00015 - cash, basketSell = nav * quantity * .99985 - cash;
  return { nav, bid, ask, quantity, cash, fees, basketBuy, basketSell, premium: bid * quantity - basketBuy - cash - fees, discount: basketSell + cash - ask * quantity - fees };
}
export type Cycle = { id: number; index: number; units: number; direction: Direction; auto: boolean; stage: number; pending: boolean; due: number; started: number; spent: number; received: number; fees: number; records: { stage: number; tick: number; amount: number }[] };
export function advance(c: Cycle, tick: number): Cycle {
  if (!c.pending || tick < c.due) return c;
  const q = quote(c.index, tick, c.units), stage = c.stage;
  const amount = stage === 0 ? (c.direction === '申购' ? q.basketBuy : q.ask * q.quantity) : stage === 1 ? q.cash : (c.direction === '申购' ? q.bid * q.quantity : q.basketSell);
  return { ...c, stage: stage + 1, spent: c.spent + (stage === 0 || (stage === 1 && c.direction === '申购') ? amount : 0),
    received: c.received + (stage === 2 || (stage === 1 && c.direction === '赎回') ? amount : 0),
    pending: stage < 2 && c.auto, due: tick + 3, records: [...c.records, { stage, tick, amount }] };
}
