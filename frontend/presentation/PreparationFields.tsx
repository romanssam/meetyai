import { useId, useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Checkbox, CheckboxIndicator } from "@ui-sdk/react/checkbox";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import { Textarea } from "@ui-sdk/react/textarea";
import type { CardInput, Context, Library, Preparation } from "../domain/meeting";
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
    <form className="fields" onSubmit={e => { e.preventDefault(); e.stopPropagation(); void save(); }}>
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

export function PreparationFields({ value, change, library, refresh, locked, transfer, onLinking }: {
  value: CardInput; change: (patch: Partial<CardInput>) => void; library: Library; refresh: () => Promise<void>;
  locked: boolean; transfer: ReturnType<typeof useSharedPaste>; onLinking?: (linking: boolean) => void;
}) {
  const [linking, setLinking] = useState(!!value.linkedKey);
  const [editor, edit] = useState<Context | null | undefined>();
  const id = useId();
  const context = library.contexts.find(item => item.key === value.context);
  const templates = library.contexts.filter(item => item.goal.trim() || item.text.trim());
  const p = value.preparation;
  function prepare(patch: Partial<Preparation>) {
    change({ preparation: { ...p, ...patch } });
  }
  function textField(field: "goal" | "description" | "questions", label: string) {
    const set = (text: string) => prepare({ [field]: text });
    return <Field>
      <FieldLabel>{label}</FieldLabel>
      <Textarea rows={2} value={p[field]} data-origin={0}
        onPaste={event => transfer.paste(event, set)} onValueChange={set}/>
    </Field>;
  }
  function links(text: string) {
    prepare({ links: text ? text.split(/\r?\n/) : [] });
  }
  return <>
    <div className="meeting-options">
      <div className="meeting-parameter">
        <Icon name="folder" size={17}/>
        <GroupField groups={library.groups} value={value.groupKey} change={groupKey => change({ groupKey })}/>
      </div>
      <div className="meeting-parameter">
        <Icon name="layers" size={17}/>
        <Choice label="Где искать материалы" disabled={locked} value={value.context ?? ""} onValueChange={key => change({ context: key || null })}
          items={[
            { value: "", label: "Автопоиск", title: "Искать во всех материалах" },
            ...library.contexts.map(item => ({ value: item.key, label: uniqueName(item, library.contexts) })),
          ]}/>
        {!locked && <Button className="icon-button" title="Создать набор материалов" aria-label="Создать набор" onClick={() => edit(null)}>
          <Icon name="add"/>
        </Button>}
      </div>
      {!locked && <Button className="meeting-link" onClick={() => {
        if (linking) change({ linkedKey: null });
        setLinking(!linking);
        onLinking?.(!linking);
      }}>
        <Icon name={linking ? "close" : "chain"} size={17}/><span>{linking ? "Без связи с чатом" : "Связать с чатом"}</span>
      </Button>}
    </div>
    {context && !locked && <div className="context-info">
      <Materials key={context.key} sources={context.sources}/>
      <Button className="link" onClick={() => edit(context)}><Icon name="edit"/>Изменить набор</Button>
    </div>}
    {!locked && linking && <div className="meeting-chat">
      <LinkedChat rooms={library.meetings} value={value.linkedKey} change={linkedKey => change({ linkedKey })}/>
      <p>{library.meetings.length
        ? "Агенту доступны ваша повестка и разрешённые фрагменты выбранного чата."
        : "Пока нет чатов для связи. Выберите «Без связи с чатом»."}</p>
    </div>}
    <div className="meeting-agenda">
      <div className="section-heading">
        <label htmlFor={id}>Повестка</label>
        {templates.length > 0 && <Choice className="template-picker" value="" label="Вставить заготовку"
          items={[
            { value: "", label: "Вставить заготовку", disabled: true },
            ...templates.map(item => ({ value: item.key, label: uniqueName(item, templates) })),
          ]}
          onValueChange={key => {
            const template = templates.find(item => item.key === key);
            if (template) prepare({ agenda: [p.agenda, template.goal, template.text].filter(Boolean).join("\n\n") });
          }}/>}
      </div>
      <Textarea id={id} aria-label="Текст контекста" rows={4} data-origin={0}
        placeholder="Добавьте вопросы для обсуждения или важные детали…"
        value={p.agenda} onValueChange={agenda => prepare({ agenda })}
        onPaste={event => transfer.paste(event, agenda => prepare({ agenda }))}/>
    </div>
    <Collapsible className="more-preparation" defaultOpen={!!(p.goal || p.description || p.questions || p.links.length)}>
      <CollapsibleTrigger><Icon name="doc"/>Цель, детали и ссылки<Icon name="chevron" size={14}/></CollapsibleTrigger>
      <CollapsiblePanel className="fields">
        {textField("goal", "Цель встречи")}
        {textField("description", "Описание задачи")}
        {textField("questions", "Вопросы к обсуждению")}
        <Field>
          <FieldLabel>Ссылки на материалы</FieldLabel>
          <Textarea rows={2} data-origin={0} placeholder="По одному адресу https:// на строку" value={p.links.join("\n")}
            onPaste={event => transfer.paste(event, links)} onValueChange={links}/>
        </Field>
      </CollapsiblePanel>
    </Collapsible>
    {editor !== undefined && <ContextEditor initial={editor} sources={library.sources} close={() => edit(undefined)}
      saved={async key => { await refresh(); change({ context: key }); edit(undefined); }}/>}
  </>;
}

