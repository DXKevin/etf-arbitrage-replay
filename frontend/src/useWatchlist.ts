import { useCallback, useEffect, useState } from 'react';

const KEY = 'etf-replay-watchlist';
type Watchlist = { codes: string[]; onlyFavorites: boolean };

function restore(): Watchlist {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    if (Array.isArray(saved?.codes)) {
      return { codes: saved.codes.filter((code: unknown): code is string => typeof code === 'string'), onlyFavorites: saved.onlyFavorites === true };
    }
  } catch { /* Start empty if browser storage is unavailable or invalid. */ }
  return { codes: [], onlyFavorites: false };
}

export function useWatchlist() {
  const [watchlist, setWatchlist] = useState(restore);
  useEffect(() => {
    localStorage.setItem(KEY, JSON.stringify(watchlist));
  }, [watchlist]);
  const toggleFavorite = useCallback((code: string) => {
    setWatchlist(current => ({ ...current, codes: current.codes.includes(code)
      ? current.codes.filter(item => item !== code) : [...current.codes, code] }));
  }, []);
  const setOnlyFavorites = useCallback((onlyFavorites: boolean) => {
    setWatchlist(current => ({ ...current, onlyFavorites }));
  }, []);
  return { ...watchlist, toggleFavorite, setOnlyFavorites };
}
