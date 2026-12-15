import { useId, useRef, useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { DatePicker, DatePickerInput, DatePickerTrigger, DatePickerContent } from "@ui-sdk/react/date-picker";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import { Radio, RadioGroup } from "@ui-sdk/react/radio";
import { Textarea } from "@ui-sdk/react/textarea";
import { TimeInput } from "@ui-sdk/react/time-input";
import type { CalendarChanges } from "../application/useCalendar";
import {
  emptyCard, preparationValues, type Addition, type CalendarDetail, type CalendarInput, type CardInput,
  type Color, type Library, type Preparation,
} from "../domain/meeting";
import { changeStart, possibleOffsets, readSlot, timesFor, type CalendarTimes, type LocalTime } from "../domain/calendarTime";
import { Choice } from "./Choice";
import { emptyEntry } from "./Notebook";
import { useSharedPaste } from "./Paste";
import { PreparationFields } from "./PreparationFields";

const colors: Record<Color, string> = {
  lilac: "Сиреневый", mint: "Зелёный", blue: "Синий", peach: "Оранжевый", rose: "Розовый",
};

function Boundary({ start, value, change, zone }: {
  start: boolean; value: LocalTime; zone: string; change: (value: LocalTime) => void;
}) {
  const label = start ? "начала" : "окончания";
  const offsets = possibleOffsets(value, zone);
  return <div className="calendar-boundary">
    <Field>
      <FieldLabel>Дата {label}</FieldLabel>
      <DatePicker value={value.date || null} required locale="ru" weekStartsOn={1}
        onValueChange={date => change({ ...value, date: typeof date === "string" ? date : "", offset: undefined })}>
        <div className="calendar-date">
          <DatePickerInput aria-label={"Дата " + label}/>
          <DatePickerTrigger data-variant="ghost" aria-label={"Выбрать дату " + label}/>
        </div>
        <DatePickerContent/>
      </DatePicker>
    </Field>
    <Field>
      <FieldLabel>{start ? "Начало" : "Конец"}</FieldLabel>
      <TimeInput locale="ru" hourCycle={24} required value={value.time || null}
        onValueChange={time => change({ date: value.date, time: time ?? "" })}/>
    </Field>
    {offsets.length > 1 && <Choice label={"Смещение " + label} value={value.offset ?? ""}
      onValueChange={offset => change({ ...value, offset })}
      items={[{ value: "", label: "Смещение UTC", disabled: true },
        ...offsets.map(offset => ({ value: offset, label: "UTC" + offset }))]}/>}
  </div>;
}

function cardValues(detail?: CalendarDetail): CardInput {
  if (!detail) return emptyCard();
  const { name, groupKey, linkedKey, color, callUrl, preparation, contextKey } = detail;
  return { name, groupKey, linkedKey, color, callUrl, preparation, context: contextKey, entries: [], confirmedValues: [] };
}

function additions(detail: CalendarDetail | undefined, changes: Addition[]) {
  const all = new Map<string, Addition>();
  for (const entry of detail?.entries ?? []) {
    if (entry.kind === "prepared" || entry.origin != null) continue;
    const { key, kind, quote, timeMs, anchorSource } = entry;
    all.set(key, { key, kind, text: quote, timeMs, anchorSource });
  }
  for (const change of changes) all.set(change.key, change);
  return Array.from(all.values());
}

type Props = {
  detail?: CalendarDetail; edits: CalendarChanges; times?: CalendarTimes;
  library: Library; busy: boolean; refresh: () => Promise<void>;
  update: (edits: CalendarChanges) => void; cancel: () => void; assign: () => void;
  setWriting: (id?: string) => void; save: (input: CalendarInput) => Promise<void>; review: () => void;
};

export function CalendarEditor({ detail, edits, times, library, busy, refresh, update, cancel, assign, setWriting, save, review }: Props) {
  const [error, setError] = useState("");
  const transfer = useSharedPaste();
  const form = useId();
  const base = cardValues(detail);
  const locked = !!detail && detail.phase !== "planned";
  const stale = edits.revision !== undefined && edits.revision !== detail?.revision;
  const value = { ...base, ...edits.changes, preparation: { ...base.preparation, ...edits.preparation } };
  const [linking, setLinking] = useState(!!value.linkedKey);
  const [blank] = useState(() => [emptyEntry(), emptyEntry("text")]);
  const entries = additions(detail, value.entries);
  const submitting = useRef(false);
  const disabled = busy || transfer.busy || stale;

  function change({ preparation, ...other }: Partial<CardInput>) {
    const changes = { ...edits.changes, ...other };
    for (const field of Object.keys(changes) as (keyof typeof changes)[]) {
      if (changes[field] === base[field] || field === "entries" && !changes.entries?.length) delete changes[field];
    }
    const fields: Partial<Preparation> = preparation ? { ...preparation } : edits.preparation;
    if (preparation) {
      for (const key of Object.keys(fields) as (keyof Preparation)[]) {
        if (JSON.stringify(fields[key]) === JSON.stringify(base.preparation[key])) delete fields[key];
      }
    }
    setError("");
    update({ ...edits, changes, preparation: fields });
  }

  function entryField(entry: Addition, title: string) {
    function write(text: string) {
      const other = value.entries.filter(item => item.key !== entry.key);
      const saved = detail?.entries.find(item => item.key === entry.key);
      if (text !== (saved?.quote ?? "")) other.push({ ...entry, text });
      change({ entries: other });
    }
    return <Field key={entry.key}>
      <FieldLabel>{title}</FieldLabel>
      <Textarea rows={2} value={entry.text} data-origin={0} onValueChange={write}
        onPaste={event => transfer.paste(event, write)}/>
    </Field>;
  }

  async function submit() {
    if (submitting.current || disabled) return;
    if (!value.name.trim()) return setError("Укажите название встречи.");
    if (value.context && value.context !== base.context && !library.contexts.some(c => c.key === value.context)) {
      return setError("Набор недоступен. Выберите другой набор.");
    }
    if (!locked && linking && !library.meetings.some(m => m.key === value.linkedKey)) {
      return setError("Выберите доступный чат или снимите связь.");
    }
    const preparation = { ...value.preparation, links: value.preparation.links.map(s => s.trim()).filter(Boolean) };
    const text = preparationValues(preparation);
    if (new TextEncoder().encode(text.join("")).length > 32_768) return setError("Подготовка превышает 32 768 байт.");
    submitting.current = true;
    setWriting(edits.id);
    setError("");
    try {
      const slot = detail?.planStartMs != null && detail.planEndMs != null && !edits.times && detail.zone
        ? readSlot(timesFor(detail.planStartMs, detail.planEndMs, detail.zone))
        : times ? readSlot(times) : null;
      const changed = [
        edits.changes.name?.trim(), edits.changes.callUrl?.trim(),
        ...value.entries.map(entry => entry.text),
      ].filter((s): s is string => !!s);
      const changes = preparationValues({
        ...emptyCard().preparation, ...edits.preparation, links: edits.preparation.links ? preparation.links : [],
      });
      if (!await transfer.verifyPreparation(detail?.key, ...changes)) return;
      if (!await transfer.verify(...changed)) return;
      await save({
        ...value, name: value.name.trim(), callUrl: value.callUrl?.trim() || null, preparation,
        groupKey: library.groups.some(group => group.key === value.groupKey) ? value.groupKey : null,
        key: edits.key ?? null, requestId: edits.key ? null : edits.id, expectedRevision: detail?.revision ?? null,
        slot, confirmedValues: transfer.confirmedValues(...changed, ...changes),
        entries: value.entries.map(entry => ({
          ...entry, confirmedIndependent: transfer.confirmedValues(entry.text).length > 0,
        })),
      });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      submitting.current = false;
      setWriting();
    }
  }

  function merge() {
    const changes = { ...edits.changes };
    if (locked) {
      delete changes.context;
      delete changes.linkedKey;
    }
    update({ ...edits, changes, revision: detail?.revision });
    setError("");
  }

  return <>
    <div className="calendar-scroll calendar-edit" inert={busy}>
      <form id={form} className="fields" onSubmit={event => { event.preventDefault(); void submit(); }}>
        <Field>
          <FieldLabel>Название встречи</FieldLabel>
          <Input autoFocus maxLength={150} placeholder="О чём встреча?" value={value.name}
            onValueChange={name => change({ name })} onPaste={event => transfer.paste(event, name => change({ name }))}/>
        </Field>
        {times ? <div className="calendar-times">
          <Boundary start value={times.start} zone={times.zone} change={start => update({ ...edits, times: changeStart(times, start) })}/>
          <Boundary start={false} value={times.end} zone={times.zone} change={end => update({ ...edits, times: { ...times, end, moveDurationMs: undefined } })}/>
        </div> : <Button className="small-action" onClick={assign}>Назначить время</Button>}
        <RadioGroup aria-label="Цвет встречи" className="calendar-colors" value={value.color}
          onValueChange={color => { if (color) change({ color: color as Color }); }}>
          {Object.entries(colors).map(([color, label]) =>
            <Radio key={color} className={"calendar-" + color} value={color} aria-label={label} title={label}/>)}
        </RadioGroup>
        <Field>
          <FieldLabel>Ссылка на созвон</FieldLabel>
          <Input value={value.callUrl ?? ""} placeholder="https://" autoComplete="off" data-origin={0}
            onValueChange={callUrl => change({ callUrl: callUrl || null })}
            onPaste={event => transfer.paste(event, callUrl => change({ callUrl: callUrl || null }))}/>
        </Field>
      </form>
      <PreparationFields value={value} change={change} library={library} refresh={refresh} locked={locked}
        transfer={transfer} onLinking={setLinking}/>
      {locked && <p className="muted">Набор и предыдущий чат закреплены за историей. Связь можно снять в чате.</p>}
      <div className="fields calendar-entries">
        {entries.filter(e => !blank.some(b => b.key === e.key)).map(entry =>
          entryField(entry, entry.kind === "note" ? "Заметка" : "Текстовый материал"))}
        {blank.map(entry => entryField(entries.find(item => item.key === entry.key) ?? entry,
          entry.kind === "note" ? "Новая заметка" : "Новый текстовый материал"))}
        <p className="muted">Заметки и тексты могут быть доступны следующей встрече по явной связи.</p>
      </div>
    </div>
    {stale && <div className="calendar-conflict">
      <p role="alert">Встреча изменилась. Проверьте её перед сохранением.</p>
      <Button className="link" onClick={review}>Посмотреть текущую версию</Button>
      <Button className="link" onClick={merge}>Перенести мои правки</Button>
    </div>}
    {error && !stale && <p className="calendar-error" role="alert">{error}</p>}
    <div className="calendar-actions">
      <Button className="small-action" disabled={busy} onClick={cancel}>Отмена</Button>
      <Button type="submit" form={form} className="primary" data-agent-confirm="Сохранить встречу в календаре"
        disabled={disabled}>Сохранить</Button>
    </div>
    {transfer.dialog}
  </>;
}
