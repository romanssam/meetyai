import { useState } from "react";
import type { Context, Library, NewMeeting } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { Dialog } from "./Dialog";
import { Icon } from "./Marks";
import { GroupField, LinkedChat } from "./MeetingFields";
import { useSharedPaste } from "./Paste";

export function Materials({ sources }: { sources: string[] }) {
  const [query, setQuery] = useState("");
  const results = sources.filter(source => source.toLowerCase().includes(query.trim().toLowerCase()));
  return <details className="materials">
    <summary><Icon name="folder"/>Материалы <span>{sources.length}</span><Icon name="chevron"/></summary>
    {sources.length > 6 && <input type="search" aria-label="Найти материал" placeholder="Найти по названию" value={query} onChange={e => setQuery(e.target.value)}/>}
    <ol>{results.map(source => <li key={source}>{source}</li>)}</ol>
    {!results.length && <small>{query ? "Совпадений нет" : "Пока нет материалов"}</small>}
  </details>;
}

function ContextEditor({ initial, sources, close, saved }: {
  initial: Context | null; sources: string[]; close: () => void; saved: (key: string) => Promise<void>;
}) {
  const [form, setForm] = useState<Context>(() => initial ?? { key: crypto.randomUUID(), name: "", goal: "", text: "", sources: [] });
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [filter, setFilter] = useState("");
  const transfer = useSharedPaste();
  function collect(field: "name" | "goal" | "text") {
    return (value: string) => {
      setForm(current => ({ ...current, [field]: value }));
    };
  }
  async function save() {
    if (!await transfer.verify(form.name, form.goal, form.text)) return;
    setBusy(true);
    try {
      await meetings.context({ ...form, name: form.name.trim() }, [
        ...transfer.confirmedValues(form.name).map(name => name.trim()),
        ...transfer.confirmedValues(form.goal, form.text),
      ]);
      await saved(form.key);
    } catch (cause) {
      setError(String(cause));
      setBusy(false);
    }
  }
  return <Dialog title={initial ? "Изменить набор" : "Новый набор"} close={close}>
    <form className="fields" onSubmit={e => { e.preventDefault(); void save(); }}>
      <p className="muted">Набор определяет, в каких материалах искать. Цель и повестка служат заготовкой. Чтобы использовать их, выберите «Вставить заготовку» в разделе «Текст».</p>
      <label>Название<input required value={form.name} onPaste={event => void transfer.paste(event, collect("name"))}
        onChange={e => setForm({ ...form, name: e.target.value })}/></label>
      <label>Цель<input placeholder="Что важно найти?" value={form.goal} onPaste={event => void transfer.paste(event, collect("goal"))}
        onChange={e => setForm({ ...form, goal: e.target.value })}/></label>
      <label>Повестка<textarea value={form.text} onPaste={event => void transfer.paste(event, collect("text"))}
        onChange={e => setForm({ ...form, text: e.target.value })}/></label>
      <label>Материалы · выбрано {form.sources.length}<input type="search" value={filter} placeholder="Поиск по базе" onChange={e => setFilter(e.target.value)}/></label>
      <div className="source-picker">
        {sources.filter(id => id.toLowerCase().includes(filter.toLowerCase())).map(id => <label key={id}>
          <input type="checkbox" checked={form.sources.includes(id)} onChange={e => setForm({ ...form, sources: e.target.checked
            ? [...form.sources, id] : form.sources.filter(s => s !== id) })}/>{id}
        </label>)}
      </div>
      {error && <p role="alert">{error}</p>}
      <button className="primary" disabled={busy || transfer.busy || !form.name.trim()}>Сохранить набор</button>
    </form>
    {transfer.dialog}
  </Dialog>;
}

export function StartMeeting({ library, refresh, start, busy, initialGroup }: {
  library: Library; refresh: () => Promise<void>; start: (meeting: NewMeeting) => void; busy: boolean; initialGroup?: string;
}) {
  const [name, setName] = useState("");
  const transfer = useSharedPaste();
  const [group, setGroup] = useState<string | null>(initialGroup ?? null);
  const [input, setInput] = useState<{ text: string; linkedKey: null } | { text: null; linkedKey: string }>({ text: "", linkedKey: null });
  const groupKey = library.groups.some(item => item.key === group) ? group : null;
  const [selected, select] = useState<string | null>(null);
  const [editor, edit] = useState<Context | null | undefined>();
  const context = library.contexts.find(item => item.key === selected);
  return <section className="start-page">
    <form className="start-form fields" onSubmit={async e => {
      e.preventDefault();
      if (input.text === null && !input.linkedKey) return;
      if (!await transfer.verify(name, input.text ?? "")) return;
      const confirmedValues = [
        ...transfer.confirmedValues(name).map(value => value.trim()),
        ...transfer.confirmedValues(input.text ?? ""),
      ];
      start({ name: name.trim(), context: selected, groupKey, ...input, confirmedValues });
    }}>
      <h1>Новая встреча</h1>
      <div className="meeting-fields">
        <label>Название встречи<input autoFocus placeholder="Например, обсуждение релиза" required maxLength={150}
          onPaste={event => transfer.paste(event, setName)}
          value={name} onChange={e => setName(e.target.value)}/></label>
        <GroupField groups={library.groups} value={groupKey} change={setGroup}/>
      </div>
      <section className="context-section">
        <div className="section-heading">
          <h3>Контекст</h3>
          <div className="segments" role="group" aria-label="Контекст встречи">
            <button type="button" aria-pressed={input.text !== null} onClick={() => {
              if (input.text === null) setInput({ text: "", linkedKey: null });
            }}><Icon name="doc"/>Текст</button>
            <button type="button" aria-pressed={input.text === null} onClick={() => {
              if (input.text !== null) setInput({ text: null, linkedKey: "" });
            }}><Icon name="chain"/>Чат</button>
          </div>
        </div>
        {input.text === null ? <>
          <LinkedChat rooms={library.meetings} value={input.linkedKey} change={key => setInput({ text: null, linkedKey: key ?? "" })}/>
          <small>В ответах можно будет использовать разрешённые фрагменты выбранного чата.</small>
        </> : <>
          <textarea aria-label="Текст контекста" rows={3} placeholder="Добавьте цель или повестку. Можно оставить пустым."
            value={input.text} onChange={event => setInput({ text: event.target.value, linkedKey: null })}
            onPaste={event => transfer.paste(event, text => setInput({ text, linkedKey: null }))}/>
          {library.contexts.length > 0 && <select className="template-picker" value="" aria-label="Вставить заготовку"
            onChange={event => {
              const template = library.contexts.find(item => item.key === event.target.value);
              if (template) setInput({ text: [template.goal, template.text].filter(Boolean).join("\n\n"), linkedKey: null });
            }}>
            <option value="" disabled>Вставить заготовку</option>
            {library.contexts.map(item => <option key={item.key} value={item.key}>{item.name}</option>)}
          </select>}
        </>}
      </section>
      <div>
        <div className="section-heading"><h3>Где искать материалы</h3>
          <button type="button" className="link" onClick={() => edit(null)}><Icon name="add"/>Создать набор</button>
        </div>
        <div className="choice-grid">
          <button type="button" aria-pressed={selected === null} onClick={() => select(null)}>
            <Icon name="search" size={21}/><span>Автопоиск<small>Вся рабочая область</small></span><i><Icon name="check"/></i>
          </button>
          {library.contexts.map(item => <button type="button" key={item.key} aria-pressed={selected === item.key} onClick={() => select(item.key)}>
            <Icon name="folder" size={21}/><span>{item.name}<small>Материалы · {item.sources.length}</small></span><i><Icon name="check"/></i>
          </button>)}
        </div>
        {context && <div className="context-info">
          <div className="section-heading"><strong>{context.name}</strong><button type="button" className="link" onClick={() => edit(context)}>Изменить набор</button></div>
          <Materials key={context.key} sources={context.sources}/>
        </div>}
      </div>
      <div className="start-actions">
        <span><Icon name="wave"/>Захват звука выключен</span>
        <button className="primary" disabled={!name.trim() || busy || transfer.busy || (selected !== null && !context)
          || (input.text === null && !library.meetings.some(item => item.key === input.linkedKey))}>Начать встречу <Icon name="play" /></button>
      </div>
    </form>
    {transfer.dialog}
    {editor !== undefined && <ContextEditor initial={editor} sources={library.sources} close={() => edit(undefined)}
      saved={async key => { await refresh(); select(key); edit(undefined); }}/>}
  </section>;
}
