import { useCallback, useEffect, useRef, useState } from 'react';
import type { QuoteRule, QuoteSettings } from './ExecutionQuotes';

export type Order = { id: number; batch: number; etf: string; code: string; side: string; time: number; quantity: number; filled: number; remaining: number; requeues: number; limit: number | null; average: number | null; amount: number; status: string; reason: string; cancelable: boolean; retryable: boolean };
export type Fill = { id: number; order: number; code: string; side: string; time: number; snapshot_time: number; price: number; quantity: number; amount: number; level: number };
type Conversion = { date: string; id: number; time: number; code: string; direction: string; units: number; quantity: number; cash_component: number; substitution_cash: number; fee: number; cash_flow: number; status: string; reason: string };
type Cycle = { id: number; code: string; direction: string; units: number; phase: number; status: string; message: string; started: number; updated: number };
type CashSubstitution = { id: string; origin_date: string; due_date: string; etf: string; code: string; direction: string; quantity: number; base: number; margin: number; prepaid: number; frozen_margin?: boolean; close: number | null; final_amount: number | null; adjustment: number | null; status: string };
type Account = { cash_substitutions: CashSubstitution[]; pending_substitution_value: number; initial_capital: number; cash_balance: number; frozen_cash: number; available_cash: number; market_value: number | null; equity: number | null; pnl: number | null; missing_prices: number; configurable: boolean; pending_settlements: { date: string; id: number; time: number; code: string; direction: string; units: number; estimated_cash_component: number; final_cash_component: number | null; cash_adjustment: number | null; reason?: string | null; status: string }[] };
type ExecutionState = { close_settlement_status?: '已结算' | '待结算' | null; automation?: { code: string; direction: string; units: number; threshold: number; rounds: number; signal: number | null; error: string | null } | null; orders_signature?: string; orders_unchanged?: boolean; history_mode?: 'append' | 'replace'; history_revision?: number; pnl_series: { time: number; pnl: number | null }[]; account: Account; cycles: Cycle[]; conversions: Conversion[]; time: number; orders: Order[]; fills: Fill[]; positions: { code: string; quantity: number; frozen: number; available: number }[]; logs: { time: number; message: string }[]; spent: number; received: number; cash_flow: number };
const uniqueId = () => `${Date.now()}-${Array.from(crypto.getRandomValues(new Uint32Array(3))).join('-')}`;

export function useExecution(date: string, clock: number, ready = true) {
  const [session] = useState(() => {
    const saved = sessionStorage.getItem('etf-execution-session');
    if (saved) return saved;
    const value = uniqueId(); sessionStorage.setItem('etf-execution-session', value); return value;
  });
  const latest = useRef({ date, clock, ready }); latest.current = { date, clock, ready };
  const [result, setResult] = useState<{ date: string; data: ExecutionState } | null>(null);
  const history = useRef<{date: string; data: ExecutionState} | null>(null);
  const [actionError, setActionError] = useState('');
  const [syncError, setSyncError] = useState('');
  const [busy, setBusy] = useState(false);
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const inFlight = useRef(false);
  const lastTime = useRef(-1);
  const send = useCallback((action: string, fields: Record<string, unknown> = {}) => {
    const time = Math.floor(latest.current.clock);
    const request = { session, date, action, ...fields, request_id: uniqueId() };
    const run = async () => {
      if (latest.current.date !== date) return false;
      inFlight.current = true;
      try {
        const previous = history.current?.date === date ? history.current.data : null;
        const cursor = previous ? { revision: previous.history_revision, time: previous.time, fills: previous.fills.length, logs: previous.logs.length, conversions: previous.conversions.length, orders: previous.orders_signature } : {};
        const response = await fetch('/api/execution', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ...request, time, history: cursor }) });
        const body = await response.json();
        if (!response.ok) throw new Error(body.error || response.statusText);
        if (latest.current.date === date && time <= latest.current.clock) {
          if (body.orders_unchanged && previous) body.orders = previous.orders;
          if (body.history_mode === 'append' && previous) {
            for (const key of ['fills', 'logs', 'conversions'] as const) body[key] = body[key].length ? [...body[key], ...previous[key]] : previous[key];
          }
          history.current = {date, data: body};
          setResult({ date, data: body }); setSyncError('');
          if (action !== 'advance') setActionError('');
          lastTime.current = time; }
        return true;
      } catch (e) { if (latest.current.date === date) {
          if (action === 'advance') setSyncError(String(e));
          else setActionError(String(e));
        } return false; }
      finally { inFlight.current = false; }
    };
    const task = queue.current.then(run, run); queue.current = task; return task;
  }, [date, session]);
  useEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    lastTime.current = -1; setActionError(''); setSyncError('');
    async function poll() {
      if (latest.current.ready && !inFlight.current && Math.floor(latest.current.clock) !== lastTime.current) await send('advance');
      if (!stopped) timer = setTimeout(poll, 250);
    }
    void poll();
    return () => { stopped = true; clearTimeout(timer); };
  }, [send]);
  const action = useCallback(async (kind: string, fields: Record<string, unknown> = {}) => {
    setBusy(true); setActionError(''); try { return await send(kind, fields); } finally { setBusy(false); }
  }, [send]);
  return {
    data: result?.date === date ? result.data : null,
    busy: !ready || busy || (result?.date === date && result.data.time > clock), error: actionError || syncError,
    submit: (code: string, units: number, direction: string, asset: 'etf' | 'stock', rule: QuoteRule) => action('submit', { code, units, direction, asset, rule }),
    convert: (code: string, units: number, direction: string, fees: string | null) => action('convert', { code, units, direction, fees }),
    startCycle: (code: string, units: number, direction: string, quotes: QuoteSettings, fees: string | null) => action('start_cycle', { code, units, direction, quotes, fees }),
    configureAutomation: (code: string, units: number, direction: string, threshold: number, quotes: QuoteSettings, fees: string | null) => action('configure_automation', { code, units, direction, threshold, quotes, fees }),
    disableAutomation: () => action('disable_automation'),
    stopCycle: (cycle_id: number) => action('stop_cycle', { cycle_id }),
    retry: (order_id: number) => action('retry', { order_id }),
    cancel: (order_id: number) => action('cancel', { order_id }),
    configureAccount: (initial_capital: number) => action('configure_account', { initial_capital }),
    settleClose: () => action('settle_close'),
    reset: () => action('reset'),
  };
}
export type Execution = ReturnType<typeof useExecution>;
