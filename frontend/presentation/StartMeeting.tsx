import { useEffect, useRef, useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import { emptyCard, preparationValues, type CardInput, type Library, type NewMeeting } from "../domain/meeting";
import { Dialog } from "./Dialog";
import { Icon } from "./Marks";
import { useSharedPaste } from "./Paste";
import { PreparationFields } from "./PreparationFields";
import { Upcoming } from "./Upcoming";
import "../start.css";

export function StartMeeting({ library, refresh, start, busy, initialGroup, register, calendar }: {
  register: (guard: ((action: () => void) => void) | null) => void;
  library: Library; refresh: () => Promise<void>; start: (meeting: NewMeeting) => void; busy: boolean;
  initialGroup?: string; calendar: (key?: string) => void;
}) {
  const [form, setForm] = useState(() => ({ ...emptyCard(), groupKey: initialGroup ?? null }));
  const [linking, setLinking] = useState(false);
  const [leave, setLeave] = useState<(() => void) | null>(null);
  const transfer = useSharedPaste();
  const request = useRef<{ snapshot: string; id: string } | null>(null);
  const groupKey = library.groups.some(item => item.key === form.groupKey) ? form.groupKey : null;
  const changed = !!(form.name.trim() || preparationValues(form.preparation).some(Boolean) || form.linkedKey
    || form.context || groupKey !== (initialGroup ?? null));
  const oversized = new TextEncoder().encode(preparationValues(form.preparation).join("")).length > 32_768;
  const disabled = !form.name.trim() || oversized || busy || transfer.busy
    || (form.context !== null && !library.contexts.some(item => item.key === form.context))
    || (linking && !library.meetings.some(item => item.key === form.linkedKey));
  useEffect(() => {
    if (!changed) return;
    register(action => setLeave(() => action));
    return () => register(null);
  }, [changed, register]);

  function change(patch: Partial<CardInput>) {
    setForm(current => ({ ...current, ...patch }));
  }

  async function submit(intent: NewMeeting["intent"]) {
    if (disabled) return;
    const preparation = { ...form.preparation, links: form.preparation.links.map(s => s.trim()).filter(Boolean) };
    const values = preparationValues(preparation);
    if (!await transfer.verify(form.name, ...values)) return;
    const input = {
      ...form, groupKey, name: form.name.trim(), intent, zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
      preparation,
      confirmedValues: [
        ...transfer.confirmedValues(form.name).map(name => name.trim()),
        ...transfer.confirmedValues(...values),
      ],
    };
    const snapshot = JSON.stringify(input);
    if (request.current?.snapshot !== snapshot) request.current = { snapshot, id: crypto.randomUUID() };
    start({ ...input, requestId: request.current.id });
  }

  return <section className="start-page">
    <header className="start-heading">
      <span>Встречи</span><span aria-hidden="true">/</span><h1>Новая встреча</h1>
    </header>
    <Upcoming calendar={calendar} library={library} busy={busy}/>
    <form className="start-form" onSubmit={event => { event.preventDefault(); void submit("start"); }}>
      <Field className="meeting-title">
        <FieldLabel>Название встречи</FieldLabel>
        <Input autoFocus placeholder="О чём встреча?" required maxLength={150}
          onPaste={event => transfer.paste(event, name => change({ name }))}
          value={form.name} onValueChange={name => change({ name })}/>
      </Field>
      <PreparationFields library={library} refresh={refresh} value={form} change={change}
        locked={false} transfer={transfer} onLinking={setLinking}/>
      {oversized && <p role="alert">Подготовка превышает 32 768 байт. Сократите текст или список ссылок.</p>}
      <div className="start-actions">
        <span><Icon name="micOff" size={17}/>Звук при старте выключен</span>
        <div>
          <Button type="button" className="small-action" data-agent-confirm="Создать локальный чат без даты"
            onClick={() => void submit("chat")} disabled={disabled}>Открыть чат</Button>
          <Button type="submit" className="primary" data-agent-confirm={`Создать встречу «${form.name.trim()}» в локальной базе.`}
            disabled={disabled}>Начать встречу <Icon name="next" size={16}/></Button>
        </div>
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
  </section>;
}
