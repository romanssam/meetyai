import { useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from "@ui-sdk/react/popover";
import type { CalendarItem, Summary } from "../domain/meeting";
import { Icon } from "./Marks";
import { localTime } from "./Upcoming";

export function Unfinished({ rooms, go, finish, busy }: {
  rooms: Summary[]; go: (key: string) => void; finish: (item: CalendarItem) => void; busy: boolean;
}) {
  const [open, show] = useState(false);
  const active = rooms.filter(item => item.phase === "active");
  if (!active.length) return null;
  return <Popover open={open} onOpenChange={show}>
    <PopoverTrigger className="unfinished" aria-label={`Незавершённые встречи · ${active.length}`} disabled={busy}>
      <Icon name="clock"/><span>Незавершённые</span><b>{active.length}</b>
    </PopoverTrigger>
    <PopoverContent className="unfinished-list" align="end" sideOffset={6}>
      <PopoverTitle>Незавершённые встречи</PopoverTitle>
      {active.map(item => <div key={item.key}>
        <strong>{item.name}</strong>
        <small>{new Date(item.startedMs!).toLocaleDateString("ru", { day: "numeric", month: "long" })} · с {localTime(item.startedMs!)}</small>
        <div>
          <Button className="link" onClick={() => { show(false); go(item.key); }}>Перейти</Button>
          <Button className="small-action" data-agent-confirm={`Завершить встречу «${item.name}»`}
            onClick={() => { show(false); finish(item); }}>Завершить</Button>
        </div>
      </div>)}
    </PopoverContent>
  </Popover>;
}
