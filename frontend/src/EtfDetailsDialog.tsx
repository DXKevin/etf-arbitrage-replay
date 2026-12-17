import { useEffect, useRef } from 'react';
import { createPortal } from 'react-dom';
import EtfDetails from './EtfDetails';

export default function EtfDetailsDialog({ code, date, onClose }: {
  code: string; date: string; onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);
  return createPortal(
    <dialog ref={dialog} className="etf-dialog" aria-label={code + ' ETF 详情'}
      onCancel={event => { event.preventDefault(); onClose(); }}>
      <div className="etf-dialog-bar"><strong>ETF 详情 · {code}</strong><button autoFocus aria-label="关闭 ETF 详情" onClick={onClose}>关闭 ×</button></div>
      <div className="etf-dialog-content"><EtfDetails code={code} date={date} embedded/></div>
    </dialog>, document.body);
}
