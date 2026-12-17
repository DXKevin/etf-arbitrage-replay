import { useEffect, useRef } from 'react';

export default function PanelDivider() {
  const element = useRef<HTMLDivElement>(null);
  const value = useRef(55);
  const bounds = useRef({ left: 0, width: 1 });
  const pending = useRef<number | null>(null);
  const clamp = (n: number) => Math.min(80, Math.max(20, n));
  function apply() {
    const handle = element.current;
    if (!handle) return;
    const grid = handle.parentElement!;
    grid.style.setProperty('--left-width', value.current + 'fr');
    grid.style.setProperty('--right-width', (100 - value.current) + 'fr');
    handle.setAttribute('aria-valuenow', String(Math.round(value.current)));
  }
  function schedule(n: number) {
    value.current = clamp(n);
    if (pending.current !== null) return;
    pending.current = requestAnimationFrame(() => { pending.current = null; apply(); });
  }
  useEffect(() => () => { if (pending.current !== null) cancelAnimationFrame(pending.current); }, []);
  return <div ref={element} className="panel-divider"
    role="separator" aria-label="调整左右面板宽度" aria-orientation="vertical"
    aria-valuemin={20} aria-valuemax={80} aria-valuenow={55} tabIndex={0}
    title="左右拖动调整宽度，双击恢复默认"
    onPointerDown={event => {
      if (event.button !== 0) return;
      event.preventDefault();
      const rect = event.currentTarget.parentElement!.getBoundingClientRect();
      bounds.current = { left: rect.left, width: rect.width - 8 };
      event.currentTarget.setPointerCapture(event.pointerId);
      event.currentTarget.classList.add('dragging');
    }}
    onPointerMove={event => {
      if (event.currentTarget.hasPointerCapture(event.pointerId))
        schedule((event.clientX - bounds.current.left - 4) / bounds.current.width * 100);
    }}
    onPointerUp={event => {
      if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
      event.currentTarget.classList.remove('dragging');
    }}
    onLostPointerCapture={event => event.currentTarget.classList.remove('dragging')}
    onDoubleClick={() => schedule(55)}
    onKeyDown={event => {
      if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
        event.preventDefault(); schedule(value.current + (event.key === 'ArrowRight' ? 2 : -2));
      }
      if (event.key === 'Home') { event.preventDefault(); schedule(55); }
    }}
  />;
}
