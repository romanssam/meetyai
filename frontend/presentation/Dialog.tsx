import type { ReactNode } from "react";
import { Dialog as Modal, DialogClose, DialogContent, DialogTitle } from "@ui-sdk/react/dialog";
import { Icon } from "./Marks";

export function Dialog({ title, close, children }: { title: string; close: () => void; children: ReactNode }) {
  return <Modal open onOpenChange={open => { if (!open) close(); }}>
    <DialogContent className="sheet">
      <header>
        <DialogTitle>{title}</DialogTitle>
        <DialogClose className="icon-button" aria-label="Закрыть"><Icon name="close" size={20}/></DialogClose>
      </header>
      {children}
    </DialogContent>
  </Modal>;
}
