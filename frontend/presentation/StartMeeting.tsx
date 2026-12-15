import { useEffect, useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Checkbox, CheckboxIndicator } from "@ui-sdk/react/checkbox";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import { Textarea } from "@ui-sdk/react/textarea";
import type { Context, Library, NewMeeting } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { Choice } from "./Choice";
import { Dialog } from "./Dialog";
import { Icon } from "./Marks";
import { GroupField, LinkedChat, uniqueName } from "./MeetingFields";
import { useSharedPaste } from "./Paste";
import "../start.css";

export function Materials({ sources }: { sources: string[] }) {
  const [query, setQuery] = useState("");
  const results = sources.filter(source => source.toLowerCase().includes(query.trim().toLowerCase()));
  return <Collapsible className="materials">
    <CollapsibleTrigger><Icon name="folder"/>Материалы <span>{sources.length}</span><Icon name="chevron"/></CollapsibleTrigger>
    <CollapsiblePanel>
      {sources.length > 6 && <Input type="search" aria-label="Найти материал" placeholder="Найти по названию" value={query} onValueChange={setQuery}/>}
      <ol>{results.map(source => <li key={source}>{source}</li>)}</ol>
      {!results.length && <small>{query ? "Совпадений нет" : "Пока нет материалов"}</small>}
    </CollapsiblePanel>
  </Collapsible>;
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
      <p className="muted">Набор определяет, в каких материалах искать. Чтобы добавить цель и повестку в новую встречу, выберите «Вставить заготовку» рядом с повесткой.</p>
      <Field>
        <FieldLabel>Название</FieldLabel>
        <Input required value={form.name} onPaste={event => transfer.paste(event, collect("name"))} onValueChange={collect("name")}/>
      </Field>
      <Field>
        <FieldLabel>Цель</FieldLabel>
        <Input placeholder="Что важно найти?" value={form.goal} onPaste={event => transfer.paste(event, collect("goal"))}
          onValueChange={collect("goal")}/>
      </Field>
      <Field>
        <FieldLabel>Повестка</FieldLabel>
        <Textarea value={form.text} onPaste={event => transfer.paste(event, collect("text"))} onValueChange={collect("text")}/>
      </Field>
      <Field>
        <FieldLabel>Материалы · выбрано {form.sources.length}</FieldLabel>
        <Input type="search" value={filter} placeholder="Поиск по базе" onValueChange={setFilter}/>
      </Field>
      <div className="source-picker">
        {sources.filter(id => id.toLowerCase().includes(filter.toLowerCase())).map(id => <label key={id}>
          <Checkbox checked={form.sources.includes(id)} onCheckedChange={checked => setForm({ ...form, sources: checked === true
            ? [...form.sources, id] : form.sources.filter(s => s !== id) })}><CheckboxIndicator/></Checkbox>{id}
        </label>)}
      </div>
      {error && <p role="alert">{error}</p>}
      <Button type="submit" className="primary" data-agent-confirm="Сохранить набор материалов" disabled={busy || transfer.busy || !form.name.trim()}>Сохранить набор</Button>
    </form>
    {transfer.dialog}
  </Dialog>;
}

export function StartMeeting({ library, refresh, start, busy, initialGroup, register }: {
  register: (guard: ((action: () => void) => void) | null) => void;
  library: Library; refresh: () => Promise<void>; start: (meeting: NewMeeting) => void; busy: boolean; initialGroup?: string;
}) {
  const [name, setName] = useState("");
  const transfer = useSharedPaste();
  const [group, setGroup] = useState<string | null>(initialGroup ?? null);
  const [text, setText] = useState("");
  const [linking, setLinking] = useState(false);
  const [linkedKey, link] = useState<string | null>(null);
  const groupKey = library.groups.some(item => item.key === group) ? group : null;
  const [selected, select] = useState<string | null>(null);
  const [editor, edit] = useState<Context | null | undefined>();
  const context = library.contexts.find(item => item.key === selected);
  const [leave, setLeave] = useState<(() => void) | null>(null);
  const changed = !!(name.trim() || text.trim() || linkedKey || context || groupKey !== (initialGroup ?? null));
  const disabled = !name.trim() || busy || transfer.busy || (selected !== null && !context)
    || (linking && !library.meetings.some(item => item.key === linkedKey));
  const templates = library.contexts.filter(item => item.goal.trim() || item.text.trim());
  useEffect(() => {
    if (!changed) return;
    register(action => setLeave(() => action));
    return () => register(null);
  }, [changed, register]);
  return <section className="start-page">
    <header className="start-heading">
      <span>Встречи</span><span aria-hidden="true">/</span><h1>Новая встреча</h1>
    </header>
    <form className="start-form" onSubmit={async e => {
      e.preventDefault();
      if (disabled || (linking && !linkedKey)) return;
      const input = linking && linkedKey ? { text: null, linkedKey } : { text, linkedKey: null };
      if (!await transfer.verify(name, input.text ?? "")) return;
      const confirmedValues = [
        ...transfer.confirmedValues(name).map(value => value.trim()),
        ...transfer.confirmedValues(input.text ?? ""),
      ];
      start({ name: name.trim(), context: selected, groupKey, ...input, confirmedValues });
    }}>
      <Field className="meeting-title">
        <FieldLabel>Название встречи</FieldLabel>
        <Input autoFocus placeholder="О чём встреча?" required maxLength={150}
          onPaste={event => transfer.paste(event, setName)} value={name} onValueChange={setName}/>
      </Field>
      <div className="meeting-options">
        <div className="meeting-parameter">
          <Icon name="folder" size={17}/>
          <GroupField groups={library.groups} value={groupKey} change={setGroup}/>
        </div>
        <div className="meeting-parameter">
          <Icon name="layers" size={17}/>
          <Choice label="Где искать материалы" value={selected ?? ""} onValueChange={key => select(key || null)}
            items={[
              { value: "", label: "Автопоиск", title: "Искать во всех материалах" },
              ...library.contexts.map(item => ({ value: item.key, label: uniqueName(item, library.contexts) })),
            ]}/>
          <Button className="icon-button" title="Создать набор материалов" aria-label="Создать набор" onClick={() => edit(null)}>
            <Icon name="add"/>
          </Button>
        </div>
        <Button className="meeting-link" onClick={() => setLinking(!linking)}>
          <Icon name={linking ? "doc" : "transcript"} size={17}/><span>{linking ? "Вернуться к тексту" : "Связать с чатом"}</span>
        </Button>
      </div>
      {context && <div className="context-info">
        <Materials key={context.key} sources={context.sources}/>
        <Button className="link" onClick={() => edit(context)}><Icon name="edit"/>Изменить набор</Button>
      </div>}
      {linking ? <div className="meeting-chat">
        <LinkedChat rooms={library.meetings} value={linkedKey} change={link}/>
        <p>{library.meetings.length
          ? "В ответах будут доступны разрешённые фрагменты выбранного чата."
          : "Пока нет чатов для связи. Вернитесь к тексту, чтобы начать первую встречу."}</p>
        {text.trim() && <p>Черновик повестки можно вернуть до начала встречи. При запуске с чатом повестка не сохранится.</p>}
      </div> : <div className="meeting-agenda">
        <div className="section-heading">
          <label htmlFor="meeting-agenda">Повестка</label>
          {templates.length > 0 && <Choice className="template-picker" value="" label="Вставить заготовку"
            items={[
              { value: "", label: "Вставить заготовку", disabled: true },
              ...templates.map(item => ({ value: item.key, label: uniqueName(item, templates) })),
            ]}
            onValueChange={key => {
              const template = templates.find(item => item.key === key);
              if (template) setText(current => [current, template.goal, template.text].filter(Boolean).join("\n\n"));
            }}/>}
        </div>
        <Textarea id="meeting-agenda" aria-label="Текст контекста" rows={4}
          placeholder="Добавьте вопросы для обсуждения или важные детали…"
          value={text} onValueChange={setText} onPaste={event => transfer.paste(event, setText)}/>
      </div>}
      <div className="start-actions">
        <span><Icon name="micOff" size={17}/>Звук при старте выключен</span>
        <Button type="submit" className="primary" data-agent-confirm={`Создать встречу «${name.trim()}» в локальной базе.`}
          disabled={disabled}>Начать встречу <Icon name="next" size={16}/></Button>
      </div>
    </form>
    {transfer.dialog}
    {leave && <Dialog title="Оставить черновик встречи?" close={() => setLeave(null)}>
      <p>При выходе название и контекст новой встречи будут потеряны.</p>
      <div className="dialog-actions">
        <Button className="small-action" onClick={() => setLeave(null)}>Продолжить редактирование</Button>
        <Button className="cancel" data-agent-confirm="Выйти без сохранения новой встречи"
          onClick={() => { setLeave(null); leave(); }}>Выйти без сохранения</Button>
      </div>
    </Dialog>}
    {editor !== undefined && <ContextEditor initial={editor} sources={library.sources} close={() => edit(undefined)}
      saved={async key => { await refresh(); select(key); edit(undefined); }}/>}
  </section>;
}
