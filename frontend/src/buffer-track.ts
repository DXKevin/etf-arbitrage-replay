import type { CSSProperties } from 'react';
import { tradingElapsed } from './trading-clock';
export function bufferTrackStyle(clock: number, bufferedUntil: number): CSSProperties {
  const played = tradingElapsed(clock) / 144000;
  const buffered = tradingElapsed(bufferedUntil) / 144000;
  return { background: `linear-gradient(to right, #087a54 0%, #087a54 ${played}%, #8bb8cd ${played}%, #8bb8cd ${Math.max(played, buffered)}%, #e3e8e5 ${Math.max(played, buffered)}%, #e3e8e5 100%)` };
}
