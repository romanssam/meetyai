import { useId, useState } from "react";
import type { Group, Summary } from "../domain/meeting";
import { Icon } from "./Marks";

export function uniqueName(item: { key: string; name: string }, items: { key: string; name: string }[]) {
  const matches = items.filter(other => other.name === item.name && other.key !== item.key);
  if (!matches.length) return item.name;
  let length = 6;
  while (length < item.key.length && matches.some(other => other.key.slice(-length) === item.key.slice(-length))) length++;
  return item.name + " · " + item.key.slice(-length);
}

export function GroupField({ groups, value, change, label = "Группа" }: {
  groups: Group[]; value: string | null; change: (key: string | null) => void; label?: string;
}) {
  return <label>{label}
    <select aria-label={label} value={value ?? ""} onChange={event => change(event.target.value || null)}>
      <option value="">Без группы</option>
      {groups.map(group => <option key={group.key} value={group.key}>{uniqueName(group, groups)}</option>)}
    </select>
  </label>;
}

export function LinkedChat({ rooms, value, change }: {
  rooms: Summary[]; value: string | null; change: (key: string | null) => void;
}) {
  const list = useId();
  const [query, setQuery] = useState("");
  const [expanded, expand] = useState(false);
  const [index, move] = useState(0);
  const selected = rooms.find(room => room.key === value);
  const matches = rooms.filter(room => room.name.toLowerCase().includes(query.trim().toLowerCase()));
  function select(room?: Summary) {
    change(room?.key ?? null);
    setQuery("");
    move(0);
    expand(false);
  }
  return <div className="link-field" onBlur={event => {
    if (!event.currentTarget.contains(event.relatedTarget)) expand(false);
  }}>
    <label>Связать с чатом
      <input role="combobox" autoComplete="off" aria-controls={list} aria-expanded={expanded}
        aria-activedescendant={expanded && matches[index] ? list + index : undefined}
        placeholder="Независимый чат" value={selected ? uniqueName(selected, rooms) : query}
        onFocus={event => { event.target.select(); expand(true); }} onClick={() => expand(true)}
        onKeyDown={event => {
          if (event.key === "Escape") expand(false);
          if (event.key === "Enter" && expanded) {
            event.preventDefault();
            if (matches[index]) select(matches[index]);
          }
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            const next = Math.max(0, Math.min(matches.length - 1, index + (event.key === "ArrowDown" ? 1 : -1)));
            expand(true);
            move(next);
            document.getElementById(list + next)?.scrollIntoView({ block: "nearest" });
          }
        }}
        onChange={event => { setQuery(event.target.value); change(null); move(0); expand(true); }}/>
    </label>
    {(selected || query) && <button type="button" className="icon-button" aria-label="Очистить выбор чата" onClick={() => select()}><Icon name="close"/></button>}
    {expanded && <div role="listbox" id={list} aria-label="Доступные чаты">
      {matches.map((room, i) => <button type="button" key={room.key} role="option" id={list + i}
        tabIndex={-1} aria-selected={value === room.key} className={index === i ? "highlight" : ""}
        onMouseDown={event => event.preventDefault()} onClick={() => select(room)}>
        <Icon name="transcript"/><span>{uniqueName(room, rooms)}</span><small>{room.contextName || "Автопоиск"}</small>
      </button>)}
      {!matches.length && <small>Подходящих чатов нет</small>}
    </div>}
    {query && !expanded && <small>Чат не выбран. Встреча будет независимой.</small>}
  </div>;
}
