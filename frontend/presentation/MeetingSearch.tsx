import { useState } from "react";
import { Command, CommandEmpty, CommandInput, CommandItem, CommandList } from "@ui-sdk/react/command";
import { Dialog, DialogClose, DialogContent, DialogTrigger } from "@ui-sdk/react/dialog";
import type { Library } from "../domain/meeting";
import { Icon } from "./Marks";
import { uniqueName } from "./MeetingFields";
import "../meeting-search.css";

export function MeetingSearch({ library, activeKey, go, disabled }: {
  library: Library; activeKey?: string; go: (key: string) => void; disabled: boolean;
}) {
  const [open, setOpen] = useState(false);
  const { groups, meetings } = library;

  return <Dialog open={open} onOpenChange={setOpen}>
    <DialogTrigger className="meeting-search" aria-label="Поиск встреч" disabled={disabled}
      shortcut={disabled ? undefined : "ctrl+k"}>
      <Icon name="search" size={17}/><span>Поиск встреч</span><kbd aria-hidden="true">Ctrl K</kbd>
    </DialogTrigger>
    <DialogContent className="meeting-finder" aria-label="Поиск встреч" initialFocus='[data-slot="command-input"]'>
      <Command filter="contains" autoHighlight onAction={key => {
        setOpen(false);
        if (!disabled && key !== activeKey) go(key);
      }}>
        <div className="finder-input">
          <Icon name="search" size={20}/>
          <CommandInput aria-label="Название встречи или группы" placeholder="Название встречи или группы"/>
          <DialogClose className="icon-button" aria-label="Закрыть поиск"><Icon name="close" size={19}/></DialogClose>
        </div>
        <CommandEmpty>{meetings.length ? "Совпадений нет. Попробуйте другое название." : "Пока нет сохранённых встреч."}</CommandEmpty>
        <CommandList aria-label="Результаты поиска">
          {open && meetings.map(room => {
            const title = uniqueName(room, meetings);
            const group = groups.find(item => item.key === room.groupKey);
            const folder = group ? uniqueName(group, groups) : "Без группы";
            return <CommandItem key={room.key} value={room.key} label={title} keywords={[folder]}>
              <Icon name={room.linkedKey ? "chain" : "transcript"} size={18}/>
              <span>{title}<small>{folder}</small></span>
              {room.key === activeKey && <small>Открыта</small>}
            </CommandItem>;
          })}
        </CommandList>
      </Command>
      <footer><kbd>↑</kbd><kbd>↓</kbd> Выбрать <kbd>Enter</kbd> Открыть</footer>
    </DialogContent>
  </Dialog>;
}
