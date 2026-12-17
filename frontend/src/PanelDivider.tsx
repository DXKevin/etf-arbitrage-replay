import { useState, type PointerEvent } from 'react';

export default function PanelDivider({ value, onChange }: { value: number; onChange: (value: number) => void }) {
  const [dragging, setDragging] = useState(false);
  const clamp = (n: number) => Math.min(80, Math.max(20, n));
  function move(event: PointerEvent<HTMLDivElement>) {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
    const rect = event.currentTarget.parentElement!.getBoundingClientRect();
    onChange(clamp((event.clientX - rect.left - 4) / (rect.width - 8) * 100));
  }
  return <div className={'panel-divider' + (dragging ? ' dragging' : '')}
    role="separator" aria-label="调整左右面板宽度" aria-orientation="vertical"
    aria-valuemin={20} aria-valuemax={80} aria-valuenow={Math.round(value)} tabIndex={0}
    title="左右拖动调整宽度，双击恢复默认"
    onPointerDown={event => {
      if (event.button !== 0) return;
      event.preventDefault();
      event.currentTarget.setPointerCapture(event.pointerId);
      setDragging(true);
    }}
    onPointerMove={move}
    onPointerUp={event => {
      if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
      setDragging(false);
    }}
    onLostPointerCapture={() => setDragging(false)}
    onDoubleClick={() => onChange(55)}
    onKeyDown={event => {
      if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
        event.preventDefault();
        onChange(clamp(value + (event.key === 'ArrowRight' ? 2 : -2)));
      }
      if (event.key === 'Home') { event.preventDefault(); onChange(55); }
    }}
  />;
}
