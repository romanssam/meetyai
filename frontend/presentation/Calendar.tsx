import { useCallback, useEffect, useMemo, useRef, useState, type ClipboardEvent } from "react";
import type { CalendarRef } from "@fullcalendar/react";
import { Button } from "@ui-sdk/react/button";
import { Drawer, DrawerClose, DrawerContent, DrawerTitle } from "@ui-sdk/react/drawer";
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from "@ui-sdk/react/popover";
import { Toggle, ToggleGroup } from "@ui-sdk/react/toggle";
import { useCalendar, type CalendarChanges } from "../application/useCalendar";
import type { CalendarInput, CalendarItem, Library } from "../domain/meeting";
import { localTime, readSlot, selectedTimes, timesFor, visibleTimes, zoneCaption, type CalendarTimes } from "../domain/calendarTime";
import { meetings } from "../infrastructure/meetings";
import { CalendarDetails, phaseLabel } from "./CalendarDetails";
import { CalendarEditor } from "./CalendarEditor";
import { CalendarGrid, type CalendarRange, type CalendarView, type GridFocus } from "./CalendarGrid";
import { Dialog } from "./Dialog";
import { Icon } from "./Marks";
import { copyWithOrigin } from "./Paste";
import "../calendar.css";

type Selection = { id: string; key?: string; editing: boolean; seed?: CalendarTimes };
type Props = {
  library: Library; visible: boolean; target?: { key: string; undated?: boolean }; busy: boolean;
  changed: () => Promise<void>; open: (key: string) => void;
  start: (item: CalendarItem) => void; finish: (item: CalendarItem) => void;
  remove: (item: CalendarItem) => Promise<void>; removed?: string;
  register: (guard: ((action: () => void) => void) | null) => void;
};

function previewSlot(times?: CalendarTimes) {
  try { return times ? readSlot(times) : undefined; } catch { return undefined; }
}

export function Calendar({ library, target, visible, changed, open, start, finish, remove, removed, register, busy }: Props) {
  const api = useRef<CalendarRef>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const returnTo = useRef<HTMLElement | null>(null);
  const requested = useRef<string | undefined>(undefined);
  const [period, setPeriod] = useState<CalendarRange>();
  const [selection, select] = useState<Selection>();
  const [current, setCurrent] = useState<CalendarChanges>();
  const [focus, setFocus] = useState<GridFocus>();
  const [notice, notify] = useState("");
  const [writing, setWriting] = useState<string>();
  const [discard, setDiscard] = useState<() => void>();
  const [list, setList] = useState(false);
  const data = useCalendar(visible, library, selection?.key);
  const { detail, zone, setRange } = data;
  const view = period?.view ?? "timeGridWeek";
  const blocked = busy || !!writing;
  const stored = useMemo(() => {
    if (!current?.changes.entries || !detail) return current;
    const entries = current.changes.entries.filter(entry => !current.originals?.includes(entry.key) ||
      detail.entries.some(live => live.key === entry.key && live.origin == null && live.anchorSource === entry.anchorSource));
    return entries.length === current.changes.entries.length ? current : { ...current, changes: { ...current.changes, entries } };
  }, [current, detail]);
  const edits: CalendarChanges | undefined = selection && (stored ?? {
    id: selection.id, key: selection.key, revision: detail?.revision, changes: {}, preparation: {},
  });
  const slot = useMemo(() => previewSlot(stored?.times ?? selection?.seed), [stored?.times, selection?.seed]);
  const zoneLabel = zoneCaption(zone, data.now);

  useEffect(() => {
    if (current && stored && current !== stored) {
      setCurrent(stored);
      notify("Часть заметок больше недоступна. Правки к ним сброшены.");
    }
  }, [current, stored]);

  const changeRange = useCallback((next: CalendarRange) => {
    setPeriod(next);
    setRange(next);
  }, [setRange]);

  function leave(action: () => void) {
    if (writing) return notify("Дождитесь сохранения встречи.");
    if (current) setDiscard(() => action);
    else action();
  }

  useEffect(() => {
    if (!current && !writing) return;
    register(leave);
    return () => register(null);
  }, [current, writing, register]);

  useEffect(() => {
    if (!removed || removed !== selection?.key) return;
    setCurrent(undefined);
    setDiscard(undefined);
    select(undefined);
  }, [removed, selection?.key]);

  useEffect(() => {
    if (!visible) setList(false);
  }, [visible]);

  function defaultTimes() {
    const date = api.current?.getApi().getDate() ?? new Date();
    return selectedTimes(localTime(date.getTime(), zone).date, null, zone);
  }

  function show(next: Selection) {
    if (!selection && document.activeElement instanceof HTMLElement) returnTo.current = document.activeElement;
    notify("");
    setList(false);
    setCurrent(undefined);
    select(next);
  }

  function showItem(key: string, assign = false, locate = false) {
    if (blocked || (selection?.key === key && selection.editing && !locate)) return;
    setList(false);
    leave(() => {
      const seed = assign ? defaultTimes() : undefined;
      requested.current = locate && !assign ? key : undefined;
      show({ id: key, key, editing: assign, seed });
      if (seed) setFocus({ ms: readSlot(seed).planStartMs });
    });
  }

  useEffect(() => {
    if (target) showItem(target.key, !!target.undated, true);
  }, [target]);

  useEffect(() => {
    if (!detail || requested.current !== detail.key) return;
    requested.current = undefined;
    const { start } = visibleTimes(detail);
    if (detail.placement === "timed" && start != null) setFocus({ ms: start, week: true });
  }, [detail]);

  const initialTimes = selection?.seed ?? (detail?.planStartMs != null && detail.planEndMs != null
    ? timesFor(detail.planStartMs, detail.planEndMs, zone) : undefined);

  function update(next: CalendarChanges) {
    let times = next.times;
    if (times && initialTimes && times.zone === initialTimes.zone) {
      const input = previewSlot(times);
      const initial = previewSlot(initialTimes);
      if (input && initial && input.planStartMs === initial.planStartMs && input.planEndMs === initial.planEndMs) times = undefined;
    }
    if (!times && !Object.keys(next.changes).length && !Object.keys(next.preparation).length) {
      setCurrent(undefined);
      return;
    }
    const originals = detail?.key === next.key ? detail?.entries.map(e => e.key) : next.originals;
    setCurrent({ ...next, times, originals });
  }

  function create(times: CalendarTimes) {
    if (blocked) return;
    leave(() => show({ id: crypto.randomUUID(), editing: true, seed: times }));
  }

  function adjust(item: CalendarItem, times: CalendarTimes, message: string) {
    leave(() => {
      show({ id: item.key, key: item.key, editing: true });
      notify(message);
      setCurrent({ id: item.key, key: item.key, revision: item.revision, changes: {}, preparation: {}, times });
    });
  }

  function edit(assign = false) {
    if (!selection || blocked) return;
    const seed = assign ? defaultTimes() : undefined;
    select({ ...selection, editing: true, seed });
    if (seed) setFocus({ ms: readSlot(seed).planStartMs });
  }

  function close() {
    if (writing) return;
    select(undefined);
    requested.current = undefined;
    requestAnimationFrame(() => {
      const origin = returnTo.current;
      if (origin?.isConnected && origin !== document.body) origin.focus({ preventScroll: true });
      else trigger.current?.focus({ preventScroll: true });
    });
  }

  async function refresh() {
    try { await changed(); }
    catch { notify("Не удалось обновить список встреч."); }
    data.refresh();
  }

  async function save(input: CalendarInput) {
    if (!selection || busy) return;
    try {
      const saved = await meetings.saveCalendar(input);
      data.setDetail(saved);
      show({ id: saved.key, key: saved.key, editing: false });
      if (saved.planStartMs != null) setFocus({ ms: saved.planStartMs });
    } finally {
      await refresh();
    }
  }

  function copy(event: ClipboardEvent<HTMLElement>) {
    event.stopPropagation();
    copyWithOrigin(event, selection?.key ?? "");
  }

  const title = selection?.editing ? (selection.key ? "Изменить встречу" : "Новая встреча")
    : detail ? phaseLabel(detail, data.now) : "Встреча";
  const times = stored?.times ?? initialTimes;
  const message = data.rangeError || data.undatedError || notice;
  return <>
    <section className="calendar-screen" hidden={!visible} data-panel={!!selection} aria-label="Календарь встреч">
      <header className="calendar-toolbar">
        <h1 aria-live="polite">{period?.title}</h1>
        <Button className="icon-button calendar-back" aria-label="Предыдущий период" onClick={() => api.current?.getApi().prev()}>
          <Icon name="chevron"/>
        </Button>
        <Button className="icon-button calendar-forward" aria-label="Следующий период" onClick={() => api.current?.getApi().next()}>
          <Icon name="chevron"/>
        </Button>
        <Button className="small-action" onClick={() => {
          api.current?.getApi().today();
          setFocus({ ms: Date.now() });
        }}>Сегодня</Button>
        <ToggleGroup aria-label="Вид календаря" value={[view]} deselectable={false}
          onValueChange={([name]) => { if (name) api.current?.getApi().changeView(name); }}>
          <Toggle value="timeGridDay">День</Toggle>
          <Toggle value="timeGridWeek">Неделя</Toggle>
          <Toggle value="dayGridMonth">Месяц</Toggle>
        </ToggleGroup>
        <Button ref={trigger} className="primary" disabled={blocked} aria-label="Создать встречу"
          onClick={() => create(defaultTimes())}><Icon name="add"/><span>Создать</span></Button>
      </header>
      <div className="calendar-body">
        {view !== "dayGridMonth" && <span className="calendar-offset" title={zone}>{localTime(data.now, zone).offset?.replace(/:00$/, "")}</span>}
        <CalendarGrid api={api} view={view} zone={zone} visible={visible} focus={focus} items={data.items}
          selected={selection?.id} preview={selection?.editing ? slot : undefined} busy={blocked} changed={refresh}
          onRange={changeRange} onOpen={key => showItem(key)} onCreate={create} onAdjust={adjust}
          onNotice={notify} onMoving={setWriting}/>
        {message && <div role="alert" className="calendar-notice">
          <span>{message}</span>
          {data.rangeError || data.undatedError ? <Button className="link" onClick={data.refresh}>Повторить</Button>
            : <Button className="icon-button" aria-label="Закрыть уведомление" onClick={() => notify("")}><Icon name="close"/></Button>}
        </div>}
        {visible && selection && edits && <Drawer side="right" open modal={false} closeOnOutsidePress={false}
          onOpenChange={(value, details) => {
            if (value) return;
            if (current || writing) details.cancel();
            leave(close);
          }}>
          <DrawerContent className="calendar-panel" initialFocus={selection.editing ? ".calendar-edit input" : "content"}
            onCopy={copy} onCut={copy}>
            <header className="calendar-panel-head">
              <DrawerTitle className={selection.editing ? "" : "calendar-status calendar-" + detail?.color}>{title}</DrawerTitle>
              {!selection.editing && detail && <Button className="icon-button" disabled={blocked} aria-label="Изменить встречу"
                title="Изменить встречу" onClick={() => edit()}><Icon name="edit"/></Button>}
              <DrawerClose className="icon-button" aria-label="Закрыть панель"><Icon name="close" size={18}/></DrawerClose>
            </header>
            {selection.key && !detail ? <div className="calendar-scroll">
              {data.detailsError ? <>
                <p role="alert">{data.detailsError}</p><Button className="link" onClick={data.refresh}>Повторить</Button>
              </> : <span>Открываем встречу…</span>}
            </div> : selection.editing
              ? <CalendarEditor key={selection.id} detail={detail} edits={edits} times={times} library={library}
                busy={blocked} refresh={refresh} setWriting={setWriting} save={save} update={update} assign={() => edit(true)}
                review={() => select({ ...selection, editing: false })}
                cancel={() => leave(() => {
                  if (detail) select({ ...selection, seed: undefined, editing: false });
                  else close();
                })}/>
              : detail && <CalendarDetails key={detail.key} item={detail} library={library} zone={zone} version={data.version}
                busy={blocked} dirty={!!stored} open={open} related={key => showItem(key, false, true)}
                start={start} finish={finish} remove={remove} refresh={data.refresh} edit={edit}
                unschedule={async () => {
                  await meetings.unschedule(detail);
                  close();
                  await refresh();
                }}/>}
          </DrawerContent>
        </Drawer>}
      </div>
      <footer className="calendar-footer">
        <Popover open={list} onOpenChange={setList}>
          <PopoverTrigger><Icon name="clock" size={14}/>Без даты · {data.page * 50 + data.undated.length}{data.more && "+"}</PopoverTrigger>
          <PopoverContent side="top" align="start" className="calendar-list">
            <PopoverTitle>Без даты</PopoverTitle>
            {!data.undated.length && <p className="muted">Встреч без даты нет.</p>}
            {data.undated.map(item => <Button key={item.key} disabled={blocked} onClick={() => showItem(item.key)}>
              {item.name}
            </Button>)}
            {(data.more || data.page > 0) && <div className="calendar-actions">
              <Button className="link" disabled={!data.page} onClick={() => data.setPage(data.page - 1)}>Назад</Button>
              <Button className="link" disabled={!data.more} onClick={() => data.setPage(data.page + 1)}>Далее</Button>
            </div>}
          </PopoverContent>
        </Popover>
        <span title={zone}>{zoneLabel}</span>
      </footer>
    </section>
    {discard && <Dialog title="Отменить изменения?" close={() => setDiscard(undefined)}>
      <p>Несохранённые изменения этой встречи будут потеряны.</p>
      <div className="dialog-actions">
        <Button className="small-action" autoFocus onClick={() => setDiscard(undefined)}>Продолжить редактирование</Button>
        <Button className="cancel" disabled={!!writing} data-agent-confirm="Отменить несохранённые изменения встречи"
          onClick={() => {
            setCurrent(undefined);
            setDiscard(undefined);
            discard();
          }}>Отменить изменения</Button>
      </div>
    </Dialog>}
  </>;
}
