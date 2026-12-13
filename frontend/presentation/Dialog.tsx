import { useEffect, useRef, type ReactNode } from "react";
import { Icon } from "./Marks";

export function Dialog({ title, close, children }: { title: string; close: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    const previous = document.activeElement;
    dialog.showModal();
    return () => {
      dialog.close();
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus({ preventScroll: true });
    };
  }, []);
  return <dialog className="sheet" ref={ref} onCancel={event => { event.stopPropagation(); event.preventDefault(); close(); }}
    onClick={event => { if (event.target === ref.current) close(); }} aria-label={title}>
    <div className="sheet-body">
      <header><h2>{title}</h2><button className="icon-button" aria-label="Закрыть" onClick={close}><Icon name="close" size={20}/></button></header>
      {children}
    </div>
  </dialog>;
}
