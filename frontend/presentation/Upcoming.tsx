import { useEffect, useState } from "react";
import { Button } from "@ui-sdk/react/button";
import type { CalendarItem, Library } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { Icon } from "./Marks";

function dayLabel(value: number) {
  const now = new Date();
  const date = new Date(value);
  if (date.toDateString() === now.toDateString()) return "Сегодня";
  now.setDate(now.getDate() + 1);
  if (date.toDateString() === now.toDateString()) return "Завтра";
  return date.toLocaleDateString("ru", { weekday: "short", day: "numeric", month: "short" });
}

export function localTime(value: number) {
  return new Date(value).toLocaleTimeString("ru", { hour: "2-digit", minute: "2-digit" });
}

export function Upcoming({ calendar, library, busy }: {
  calendar: (key?: string) => void; library: Library; busy: boolean;
}) {
  const [items, setItems] = useState<CalendarItem[]>([]);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let current = 0;
    let timer: ReturnType<typeof setTimeout>;
    async function load() {
      const id = ++current;
      clearTimeout(timer);
      try {
        const next = await meetings.upcoming();
        if (id !== current) return;
        setItems(next);
        setError("");
      } catch (cause) {
        if (id !== current) return;
        setItems([]);
        setError(String(cause));
      }
      timer = setTimeout(load, 60000 - Date.now() % 60000);
    }
    void load();
    window.addEventListener("focus", load);
    return () => {
      current++;
      window.removeEventListener("focus", load);
      clearTimeout(timer);
    };
  }, [library, retry]);

  return <section className="upcoming" aria-label="Ближайшие встречи" data-filled={items.length > 0}>
    <div className="section-heading">
      {items.length > 0 && <h2>Ближайшие встречи</h2>}
      <Button className="upcoming-all" onClick={() => calendar()} disabled={busy}>
        <Icon name="calendar"/>Открыть календарь<Icon name="next" size={14}/>
      </Button>
    </div>
    {error && <div role="alert">Не удалось загрузить встречи. <Button className="link" onClick={() => setRetry(retry + 1)}>Повторить</Button></div>}
    {items.length > 0 && <div className="upcoming-list">{items.map(item => {
      const start = item.planStartMs!;
      const end = item.planEndMs!;
      const overnight = new Date(start).toDateString() !== new Date(end).toDateString();
      return <Button key={item.key} className="upcoming-item" data-color={item.color} disabled={busy}
        onClick={() => calendar(item.key)} title={item.name}>
        <span className="upcoming-date">{dayLabel(start)}<Icon name="open" size={14}/></span>
        <span className="upcoming-time">{localTime(start)}<span>– {localTime(end)}</span>
          {overnight && <small>{dayLabel(end)}</small>}
        </span>
        <strong>{item.name}</strong>
      </Button>;
    })}</div>}
  </section>;
}
