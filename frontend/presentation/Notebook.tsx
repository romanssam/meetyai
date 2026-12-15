import { useLayoutEffect, useState } from "react";
import type { Addition, Entry, Meeting } from "../domain/meeting";
import { Dialog } from "./Dialog";
import { usePaste } from "./Paste";
import { Icon } from "./Marks";
import { Materials } from "./StartMeeting";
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
  const [expanded, toggle] = useState(false);
  const [separate, split] = useState<Addition>();
  const transfer = usePaste(meeting.key, available);
  const [editingKey, setEditingKey] = useState<string>();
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
  }
  function item(entry: Entry) {
    return <li key={entry.key}>
      <p data-origin={entry.kind === "prepared" ? 0 : entry.origin}>{entry.quote}</p>
      {entry.origin && <small>Связано с источником </small>}
      {entry.timeMs != null && <small>{time(entry.timeMs)} </small>}
      {entry.anchorSource && <small>{entry.anchorSource}</small>}
      {entry.kind !== "prepared" && <button className="link" disabled={!!draft.text || disabled} onClick={() => editor(entry)}>Изменить</button>}
    </li>;
  }
  return <aside className="notebook">
    <div className="section-heading"><h2><Icon name="notes" size={19}/>Мои заметки</h2><span className="count">{notes.length}</span></div>
    <ul className="notes">{notes.map(item)}</ul>
    <form className="fields" onSubmit={e => { e.preventDefault(); void save(); }}>
      <textarea aria-label={isNote ? "Текст заметки" : "Текст материала"} value={draft.text} data-origin={draft.origin}
        placeholder={isNote ? "Запишите решение или важную деталь…" : "Вставьте текст материала…"}
        onPaste={event => void transfer.paste(event, (text, confirmed, pasted) => {
          if (draft.origin) split({ ...emptyEntry(draft.kind), ...pasted });
          else change({ ...draft, text, confirmedIndependent: confirmed });
        }, (text, origin) => {
          if (editing || draft.text) split({ ...emptyEntry(draft.kind), text, origin });
          else change({ ...draft, text, origin });
        })}
        onChange={e => change({ ...draft, text: e.target.value, confirmedIndependent: false })}/>
      {draft.origin ? <small>Правка сохранит связь с источником.</small>
        : !editing && origins.size > 0 && <label>Источник пересказа
          <select value="" onChange={event => change({ ...draft, origin: Number(event.target.value) || null })}>
            <option value="">Самостоятельная запись</option>
            {Array.from(origins, ([id, text]) => <option key={id} value={id}>{text}</option>)}
          </select>
        </label>}
      {isNote && <details open={expanded} onToggle={e => toggle(e.currentTarget.open)}>
        <summary>Источник или таймкод</summary>
        <select aria-label="Привязать к материалу" value={draft.anchorSource ?? ""} onChange={e => change({ ...draft, anchorSource: e.target.value || null })}>
          <option value="">Без привязки</option>
          {(meeting.contextKey ? meeting.sources : sources).map(key => <option key={key}>{key}</option>)}
        </select>
        <label>Момент встречи в секундах<input type="number" min="0" step="0.001" value={draft.timeMs == null ? "" : draft.timeMs / 1000}
          onChange={e => change({ ...draft, timeMs: e.target.value ? Math.round(Number(e.target.value) * 1000) : null })}/></label>
      </details>}
      <button className="small-action" disabled={disabled || transfer.busy || !draft.text.trim()}>{isNote ? "Сохранить заметку" : "Сохранить материал"}</button>
      {draft.text || !isNote
        ? <button type="button" className="link" onClick={() => change(emptyEntry())}>Отменить правку</button>
        : <button type="button" className="link" onClick={() => change(emptyEntry("text"))}><Icon name="add"/>Добавить текст</button>}
    </form>
    {transfer.dialog}
    {separate && <Dialog title="Сохранить вставку отдельно?" close={() => split(undefined)}>
      <p>Текущая запись и её черновик останутся без изменений. {separate.origin
        ? "Новая запись сохранит связь с источником." : "Новая запись будет самостоятельной."}</p>
      <blockquote data-origin={separate.origin}>{separate.text}</blockquote>
      <div className="dialog-actions">
        <button type="button" className="small-action" onClick={() => split(undefined)}>Отмена</button>
        <button type="button" className="primary" disabled={disabled} onClick={async () => {
          if (await save(undefined, separate)) split(undefined);
        }}>Сохранить отдельно</button>
      </div>
    </Dialog>}
    <div className="meeting-info">
      <h3>Контекст встречи</h3>
      {meeting.linkedKey ? <>
        <p>Чат «{meeting.linkedName}»</p>
        {meeting.goal && <details><summary>Прежняя цель · вне запроса</summary><p data-origin={0}>{meeting.goal}</p></details>}
      </> : <p data-origin={meeting.goal ? 0 : undefined}>{meeting.goal || "Без дополнительного контекста"}</p>}
      <ul className="notes">{materials.map(item)}</ul>
      <Materials sources={meeting.sources}/>
      <details>
        <summary>Добавить источник</summary>
        <select aria-label="Доступный источник" value={source} onChange={e => choose(e.target.value)}>
          <option value="">Выберите из базы</option>
          {sources.filter(id => !meeting.sources.includes(id)).map(id => <option key={id}>{id}</option>)}
        </select>
        <button className="small-action" disabled={disabled || !source} onClick={async () => { if (await save(source)) choose(""); }}>Добавить</button>
      </details>
    </div>
  </aside>;
}
