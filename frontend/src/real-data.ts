export type Row = Record<string, string | number | null>;
export const dataset = {
  basic: 'tushare.cn.etf.etf_basic',
  pcf: (market: string) => 'tushare.cn.etf.etf_bs_' + market + '_detail',
  basket: (market: string) => 'tushare.cn.etf.etf_' + market + '_cons',
  depth: (market: string) => 'zhongtai.cn.etf.l2_depth.' + market,
};
export async function api<T>(id: string, operation: string, params: Record<string, string> = {}, signal?: AbortSignal): Promise<T> {
  const response = await fetch('/api/data/' + id + '/' + operation + '?' + new URLSearchParams(params), { signal });
  const body = await response.json();
  if (!response.ok) throw new Error(body.error || 'HTTP ' + response.status);
  return body;
}
export async function read(id: string, params: Record<string, string> = {}, signal?: AbortSignal): Promise<Row[]> {
  return (await api<{rows: Row[]}>(id, 'read', params, signal)).rows;
}
export function show(value: unknown, digits?: number): string {
  if (value === null || value === undefined || value === '') return '—';
  return typeof value === 'number' ? value.toLocaleString('zh-CN', { maximumFractionDigits: digits ?? 6, minimumFractionDigits: digits ?? 0 }) : String(value);
}
export function snapshotTime(row: Row): string {
  if (row.snapshot_time != null) {
    const s = String(row.snapshot_time);
    return s.slice(0, 4) + '-' + s.slice(4, 6) + '-' + s.slice(6, 8) + ' ' + s.slice(8, 10) + ':' + s.slice(10, 12) + ':' + s.slice(12, 14);
  }
  return String(row.send_time ?? row.generated_time ?? '').replace('T', ' ');
}

export function isMissingData(error: unknown): boolean {
  return /尚无已发布数据|文件缺失|文件不存在|No such file or directory|缺少当日 PCF|缺少当日申赎/.test(String(error));
}
