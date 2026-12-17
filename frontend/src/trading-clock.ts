// Exchange-local milliseconds; replay advances only through the two trading sessions.
export const OPEN = 34_200_000;
export const MORNING_CLOSE = 41_400_000;
export const AFTERNOON_OPEN = 46_800_000;
export const CLOSE = 54_000_000;
const SESSION = MORNING_CLOSE - OPEN;

export function tradingTime(time: number): number {
  const bounded = Math.max(OPEN, Math.min(CLOSE, time));
  return bounded > MORNING_CLOSE && bounded < AFTERNOON_OPEN ? AFTERNOON_OPEN : bounded;
}
export function tradingElapsed(time: number): number {
  const value = tradingTime(time);
  return value <= MORNING_CLOSE ? value - OPEN : SESSION + value - AFTERNOON_OPEN;
}
export function tradingClock(elapsed: number): number {
  const value = Math.max(0, Math.min(SESSION * 2, elapsed));
  return value < SESSION ? OPEN + value : AFTERNOON_OPEN + value - SESSION;
}
export function advanceTradingClock(time: number, elapsed: number): number {
  return tradingClock(tradingElapsed(time) + elapsed);
}
