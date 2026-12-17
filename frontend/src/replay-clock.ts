import { snapshotTime, type Row } from './real-data';

// Local exchange time, independent of the browser timezone.
export function snapshotMillis(row: Row): number {
  const match = snapshotTime(row).match(/ (\d{2}):(\d{2}):(\d{2})(?:\.(\d+))?/);
  if (!match) return NaN;
  return (+match[1] * 3600 + +match[2] * 60 + +match[3]) * 1000 + Number((match[4] ?? '').padEnd(3, '0').slice(0, 3));
}
export function latestSnapshot(times: number[], clock: number): number {
  let low = 0, high = times.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (times[mid] <= clock) low = mid + 1;
    else high = mid;
  }
  return low - 1;
}
export function clockText(ms: number): string {
  const seconds = Math.floor(ms / 1000);
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60].map(n => String(n).padStart(2, '0')).join(':');
}
