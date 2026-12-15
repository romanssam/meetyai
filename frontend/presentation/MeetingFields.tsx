import { useState } from "react";
import {
  Combobox, ComboboxClear, ComboboxContent, ComboboxEmpty, ComboboxInput, ComboboxItem,
  ComboboxLabel, ComboboxList,
} from "@ui-sdk/react/combobox";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import type { Group, Summary } from "../domain/meeting";
import { Choice } from "./Choice";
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
  return <Field>
    <FieldLabel>{label}</FieldLabel>
    <Choice label={label} value={value ?? ""} onValueChange={key => change(key || null)} items={[
      { value: "", label: "Без группы" },
      ...groups.map(group => ({ value: group.key, label: uniqueName(group, groups) })),
    ]}/>
  </Field>;
}

export function LinkedChat({ rooms, value, change }: {
  rooms: Summary[]; value: string | null; change: (key: string | null) => void;
}) {
  const [expanded, expand] = useState(false);
  return <div className="link-field">
    <Combobox value={value || null} onValueChange={change} open={expanded} onOpenChange={expand}
      required autoHighlight="always" loop={false}
      onQueryChange={(_, details) => {
        if (value && details.reason === "input-change") change(null);
      }}
      announcement={event => event.type === "results" ? "Найдено чатов: " + event.count : null}>
      <ComboboxLabel>Связать с чатом</ComboboxLabel>
      <ComboboxInput placeholder="Выберите чат" onFocus={event => { event.target.select(); expand(true); }}/>
      <ComboboxClear className="icon-button" aria-label="Очистить выбор чата"><Icon name="close"/></ComboboxClear>
      <ComboboxContent>
        <ComboboxEmpty>Подходящих чатов нет</ComboboxEmpty>
        <ComboboxList aria-label="Доступные чаты">
          {rooms.map(room => {
            const title = uniqueName(room, rooms);
            return <ComboboxItem key={room.key} value={room.key} label={title}>
              <Icon name="transcript"/><span>{title}</span><small>{room.contextName || "Автопоиск"}</small>
            </ComboboxItem>;
          })}
        </ComboboxList>
      </ComboboxContent>
    </Combobox>
  </div>;
}
