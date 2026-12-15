import { useLayoutEffect, useRef, useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import { Textarea } from "@ui-sdk/react/textarea";
import type { Addition, Entry, Meeting } from "../domain/meeting";
import { Choice } from "./Choice";
import { Dialog } from "./Dialog";
import { usePaste } from "./Paste";
import { Icon } from "./Marks";
import { Materials } from "./PreparationFields";
import { meetings } from "../infrastructure/meetings";
import { time } from "./format";

export function emptyEntry(kind: Addition["kind"] = "note"): Addition {
  return { key: crypto.randomUUID(), kind, text: "", timeMs: null, anchorSource: null };
}

export function Notebook({ meeting, sources, draft, change, save, disabled, origins, available }: {
  meeting: Meeting; sources: string[]; draft: Addition; change: (entry: Addition) => void;
  save: (source?: string, separate?: Addition) => Promise<boolean>; disabled: boolean; origins: Map<number, string>;
  available: (id: number) => boolean;
}) {
  const [source, choose] = useState("");
  const [linkError, setLinkError] = useState("");
  const preparation = meeting.preparation;
  const details = [
    ["Цель", preparation.goal], ["Описание", preparation.description],
    ["Повестка", preparation.agenda], ["Вопросы", preparation.questions],
  ].filter(([, text]) => text);
  const [expanded, toggle] = useState(false);
  const [separate, split] = useState<Addition>();
  const transfer = usePaste(meeting.key, available);
  const [editingKey, setEditingKey] = useState<string>();
  const input = useRef<HTMLTextAreaElement>(null);
  const editing = draft.key === editingKey;
  useLayoutEffect(() => {
    if ((editing && !meeting.entries.some(entry => entry.key === draft.key)) || (draft.origin && !available(draft.origin))) {
      change(emptyEntry(draft.kind));
    }
    if (separate?.origin && !available(separate.origin)) split(undefined);
  }, [available, change, draft, editing, meeting.entries, separate]);
  const notes = meeting.entries.filter(entry => entry.kind === "note");
  const materials = meeting.entries.filter(entry => entry.kind !== "note");
  const isNote = draft.kind === "note";
  function editor(entry: Entry) {
    if (entry.kind === "prepared") return;
    setEditingKey(entry.key);
    change({ key: entry.key, kind: entry.kind, text: entry.quote, timeMs: entry.timeMs, anchorSource: entry.anchorSource, origin: entry.origin });
    toggle(Boolean(entry.anchorSource || entry.timeMs != null));
    input.current?.focus();
  }
  function item(entry: Entry) {
    return <li key={entry.key}>
      <div className="note-meta">
        {entry.timeMs != null && <small>{time(entry.timeMs)}</small>}
        {entry.origin && <small>Связано с источником</small>}
        {entry.anchorSource && <small>{entry.anchorSource}</small>}
        {entry.kind !== "prepared" && <Button className="icon-button" aria-label="Изменить" title="Изменить"
          disabled={!!draft.text || disabled} onClick={() => editor(entry)}><Icon name="edit" size={15}/></Button>}
      </div>
      <p data-origin={entry.kind === "prepared" ? 0 : entry.origin ?? (entry.anchorSource ? 0 : undefined)}>{entry.quote}</p>
    </li>;
  }
  return <aside className="notebook">
    <div className="section-heading"><h2>Заметки</h2>
      <Button className="icon-button" aria-label="К полю заметки" title="К полю заметки" disabled={!isNote}
        onClick={() => input.current?.focus()}><Icon name="add" size={18}/></Button>
    </div>
    <ul className="notes">{notes.map(item)}</ul>
    <form className="fields" data-active={!!draft.text || !isNote || expanded || editing || !!draft.origin}
      onSubmit={e => { e.preventDefault(); void save(); }}>
      <Textarea ref={input} rows={1} aria-label={isNote ? "Текст заметки" : "Текст материала"} value={draft.text} data-origin={draft.origin ?? (draft.anchorSource ? 0 : undefined)}
        placeholder={isNote ? "Добавить заметку…" : "Вставьте текст материала…"}
        onPaste={event => void transfer.paste(event, (text, confirmed, pasted) => {
          if (draft.origin) split({ ...emptyEntry(draft.kind), ...pasted });
          else change({ ...draft, text, confirmedIndependent: confirmed });
        }, (text, origin) => {
          if (editing || draft.text) split({ ...emptyEntry(draft.kind), text, origin });
          else change({ ...draft, text, origin });
        })}
        onValueChange={text => change({ ...draft, text, confirmedIndependent: false })}/>
      {draft.origin ? <small>Правка сохранит связь с источником.</small>
        : !editing && origins.size > 0 && <Field>
          <FieldLabel>Источник пересказа</FieldLabel>
          <Choice label="Источник пересказа" value="" onValueChange={value => change({ ...draft, origin: Number(value) || null })}
            items={[{ value: "", label: "Самостоятельная запись" }, ...Array.from(origins, ([id, label]) => ({ value: String(id), label }))]}/>
        </Field>}
      {isNote && <Collapsible open={expanded} onOpenChange={toggle}>
        <CollapsibleTrigger>Источник или таймкод</CollapsibleTrigger>
        <CollapsiblePanel>
          <Choice label="Привязать к материалу" value={draft.anchorSource ?? ""}
            onValueChange={value => change({ ...draft, anchorSource: value || null })}
            items={[{ value: "", label: "Без привязки" }, ...(meeting.contextKey ? meeting.sources : sources).map(key => ({ value: key, label: key }))]}/>
          <Field>
            <FieldLabel>Момент встречи в секундах</FieldLabel>
            <Input key={draft.key} type="number" min={0} step={0.001}
              defaultValue={draft.timeMs == null ? "" : String(draft.timeMs / 1000)}
              onValueChange={seconds => change({ ...draft, timeMs: seconds ? Math.round(Number(seconds) * 1000) : null })}/>
          </Field>
        </CollapsiblePanel>
      </Collapsible>}
      <Button type="submit" className="small-action" disabled={disabled || transfer.busy || !draft.text.trim()}
        data-agent-confirm={isNote ? "Сохранит заметку во встрече" : "Сохранит материал во встрече"}>
        {isNote ? "Сохранить заметку" : "Сохранить материал"}
      </Button>
      {draft.text || !isNote
        ? <Button className="link" data-agent-confirm="Сбросит несохранённую правку" onClick={() => change(emptyEntry())}>Отменить правку</Button>
        : <Button className="link" onClick={() => change(emptyEntry("text"))}><Icon name="add"/>Добавить текст</Button>}
    </form>
    {transfer.dialog}
    {separate && <Dialog title="Сохранить вставку отдельно?" close={() => split(undefined)}>
      <p>Текущая запись и её черновик останутся без изменений. {separate.origin
        ? "Новая запись сохранит связь с источником." : "Новая запись будет самостоятельной."}</p>
      <blockquote data-origin={separate.origin}>{separate.text}</blockquote>
      <div className="dialog-actions">
        <Button className="small-action" onClick={() => split(undefined)}>Отмена</Button>
        <Button className="primary" disabled={disabled} data-agent-confirm="Сохранит вставку как отдельную запись"
          pendingAnnouncement="Сохраняем запись" onClick={async () => {
            if (await save(undefined, separate)) split(undefined);
          }}>Сохранить отдельно</Button>
      </div>
    </Dialog>}
    <Collapsible className="meeting-info" defaultOpen={!!(details.length || preparation.links.length)}>
      <CollapsibleTrigger>Контекст встречи<Icon name="chevron" size={14}/></CollapsibleTrigger>
      <CollapsiblePanel>
      {details.map(([label, text]) => <p key={label} data-origin={0}><strong>{label}</strong><br/>{text}</p>)}
      {preparation.links.map((url, index) => <p key={url} data-origin={0}><Button className="link"
        data-agent-confirm="Перейти к материалу в браузере" onClick={async () => {
          setLinkError("");
          try { await meetings.link(meeting, index); } catch { setLinkError("Не удалось открыть материал."); }
        }}><Icon name="open" size={14}/>{url}</Button></p>)}
      {linkError && <p role="alert">{linkError}</p>}
      {meeting.linkedKey ? <>
        <p>Чат «{meeting.linkedName}»</p>
        {meeting.goal && <Collapsible>
          <CollapsibleTrigger>Прежняя цель · вне запроса</CollapsibleTrigger>
          <CollapsiblePanel><p data-origin={0}>{meeting.goal}</p></CollapsiblePanel>
        </Collapsible>}
      </> : <p data-origin={meeting.goal ? 0 : undefined}>{meeting.goal || (details.length || preparation.links.length ? "" : "Без дополнительного контекста")}</p>}
      <ul className="notes">{materials.map(item)}</ul>
      <Materials sources={meeting.sources}/>
      <Collapsible>
        <CollapsibleTrigger>Добавить источник</CollapsibleTrigger>
        <CollapsiblePanel>
          <Choice label="Доступный источник" value={source} onValueChange={choose}
            items={[{ value: "", label: "Выберите из базы" }, ...sources.filter(id => !meeting.sources.includes(id)).map(id => ({ value: id, label: id }))]}/>
          <Button className="small-action" disabled={disabled || !source} data-agent-confirm="Добавит источник в контекст встречи"
            pendingAnnouncement="Добавляем источник" onClick={async () => { if (await save(source)) choose(""); }}>Добавить</Button>
        </CollapsiblePanel>
      </Collapsible>
      </CollapsiblePanel>
    </Collapsible>
  </aside>;
}
