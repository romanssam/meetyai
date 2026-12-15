import { useEffect, useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import type { CalendarDetail, CalendarItem, Library, Track } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { Dialog } from "./Dialog";
import { Icon } from "./Marks";
import { Materials } from "./PreparationFields";

function TranscriptTrack({ itemKey, source }: { itemKey: string; source: Track }) {
  const [page, setPage] = useState({ text: "", next: 0 as number | null, version: undefined as string | undefined });
  const [error, setError] = useState(false);
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    if (!loading || page.next == null) return;
    let current = true;
    meetings.transcript(itemKey, source.session, source.track, page.next, page.version).then(result => {
      if (!current) return;
      if (page.version && result.version !== page.version) throw new Error();
      setPage({ ...result, text: page.text + result.text });
      setLoading(false);
    }).catch(() => {
      if (!current) return;
      setError(true);
      setLoading(false);
    });
    return () => { current = false; };
  }, [itemKey, source, page, loading]);
  if (error) return <p role="alert">Дорожка недоступна или изменилась. Откройте её заново.</p>;
  return <>
    <p data-origin={0} className="calendar-transcript">{page.text}</p>
    {loading ? <span>Читаем расшифровку…</span> : page.next != null
      ? <Button className="link" onClick={() => setLoading(true)}>Читать дальше</Button>
      : !page.text && <p>В этой дорожке нет текста.</p>}
  </>;
}

function RecordingHistory({ itemKey }: { itemKey: string }) {
  const [tracks, setTracks] = useState<Track[]>();
  const [selected, setSelected] = useState<Track>();
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let current = true;
    meetings.tracks(itemKey).then(result => {
      if (current) setTracks(result);
    }, () => { if (current) setFailed(true); });
    return () => { current = false; };
  }, [itemKey]);
  if (failed) return <p role="alert">Не удалось получить список записей.</p>;
  if (!tracks) return <p>Проверяем записи…</p>;
  if (!tracks.length) return <p className="muted">Сохранённых расшифровок нет.</p>;
  const sessions = [...new Set(tracks.map(t => t.session))];
  return <>
    {tracks.map(track => {
      const text = track.track === "system" ? "Системный звук" : "Микрофон";
      return <Button className="link" key={track.session + track.track} aria-pressed={selected === track}
        onClick={() => setSelected(selected === track ? undefined : track)}>
        Сеанс {sessions.indexOf(track.session) + 1} · {text}
      </Button>;
    })}
    {selected && <TranscriptTrack key={selected.session + selected.track} itemKey={itemKey} source={selected}/>}
  </>;
}

function domain(link: string) {
  try { return new URL(link).hostname; } catch { return "Ссылка"; }
}

function date(ms: number) {
  const year = new Date().getFullYear() !== new Date(ms).getFullYear();
  return new Date(ms).toLocaleDateString("ru", {
    weekday: "long", day: "numeric", month: "long", year: year ? "numeric" : undefined,
  });
}

function interval(start: number, end: number | null, zone: string) {
  const clock = (ms: number) => new Date(ms).toLocaleTimeString("ru", { hour: "2-digit", minute: "2-digit", timeZone: zone });
  if (end == null) return clock(start) + " · Идёт";
  const cross = new Date(start).toDateString() !== new Date(end).toDateString();
  return clock(start) + " – " + (cross ? date(end) + ", " : "") + clock(end);
}

export function phaseLabel(item: CalendarItem, now: number) {
  if (item.phase === "planned") return (item.planEndMs ?? 0) <= now ? "Не начата" : "Запланирована";
  if (item.phase === "active") return "Идёт";
  return item.phase === "finished" ? "Завершена" : "Чат";
}

type Props = {
  item: CalendarDetail; library: Library; zone: string; version: number; busy: boolean; dirty: boolean;
  open: (key: string) => void; related: (key: string) => void;
  start: (item: CalendarItem) => void; finish: (item: CalendarItem) => void;
  unschedule: () => Promise<void>; remove: (item: CalendarItem) => Promise<void>;
  edit: (assign?: boolean) => void; refresh: () => void;
};

export function CalendarDetails({ item, library, zone, version, busy, dirty, open, related, start, finish, unschedule, remove, edit, refresh }: Props) {
  const [deleting, setDeleting] = useState<CalendarItem>();
  const [working, setWorking] = useState(false);
  const [history, setHistory] = useState(false);
  const [error, setError] = useState("");
  const group = library.groups.find(g => g.key === item.groupKey);
  const planned = item.phase === "planned";
  const timed = item.placement === "timed";
  const disabled = busy || working;
  const p = item.preparation;
  const notes = item.entries.filter(entry => entry.kind === "note");
  const materials = item.entries.filter(entry => entry.kind !== "note");
  const deleteTitle = planned ? "Удалить план" : "Удалить встречу и чат";

  async function run(action: () => Promise<void>, link = false) {
    if (disabled) return;
    setWorking(true);
    setError("");
    try {
      await action();
    } catch (error) {
      setError(link ? "Не удалось открыть ссылку. Проверьте адрес и повторите действие." : String(error));
      refresh();
    } finally {
      setDeleting(undefined);
      setWorking(false);
    }
  }

  function timeRows(start: number, end: number | null, fact: boolean) {
    return <div className="calendar-info">
      <span><Icon name="calendar"/><span>{fact ? "Факт · " : ""}{date(start)}</span></span>
      <span><Icon name="clock"/>{interval(start, end, zone)}</span>
      {item.zone && item.zone !== zone && <small>Исходный часовой пояс · {item.zone}</small>}
    </div>;
  }

  return <>
    <div className="calendar-scroll calendar-details">
      <h2>{item.name}</h2>
      {item.planStartMs != null && timeRows(item.planStartMs, item.planEndMs, false)}
      {item.startedMs != null && timeRows(item.startedMs, item.finishedMs, true)}
      {!timed && <Button className="small-action" onClick={() => edit(true)}>Назначить дату</Button>}
      {group && <div className="calendar-info"><span><Icon name="folder"/>{group.name}</span></div>}
      {item.callUrl && <div className="calendar-info"><span><Icon name="video"/>{domain(item.callUrl)}</span></div>}
      {[
        ["Повестка", p.agenda], ["Цель встречи", p.goal], ["Описание задачи", p.description], ["Вопросы", p.questions],
      ].map(([label, text]) => text && <section key={label}>
        <h3>{label}</h3><p data-origin={0}>{text}</p>
      </section>)}
      <section>
        <h3><Icon name="layers"/>База знаний</h3>
        <p className="muted">{item.contextKey ? "Набор «" + (item.contextName ?? "Недоступен") + "»" : "Автопоиск"}</p>
        {item.sources.length > 0 && <Materials sources={item.sources}/>}
        {item.linkedKey && <>
          <h3><Icon name="chain"/>Предыдущий чат</h3>
          <Button className="link" onClick={() => related(item.linkedKey!)}>{item.linkedName ?? "Открыть предыдущую встречу"}</Button>
        </>}
        {item.related.length > 0 && <>
          <h3><Icon name="chain"/>Связанные встречи</h3>
          {item.related.map(record => <Button className="link" key={record.key} onClick={() => related(record.key)}>
            {record.name}
          </Button>)}
        </>}
        {!!notes.length && <h3><Icon name="notes"/>Заметки</h3>}
        {notes.map(entry => <p key={entry.key} data-origin={entry.origin ?? (entry.anchorSource ? 0 : undefined)}>{entry.quote}</p>)}
        {(!!materials.length || !!p.links.length) && <h3><Icon name="doc"/>Материалы встречи</h3>}
        {materials.map(entry => <p key={entry.key} data-origin={entry.kind === "prepared" ? 0 : entry.origin ?? (entry.anchorSource ? 0 : undefined)}>{entry.quote}</p>)}
        {p.links.map((link, index) => <Button key={link} className="link" disabled={disabled}
          data-agent-confirm="Открыть сохранённую ссылку в браузере"
          onClick={() => void run(() => meetings.link(item, index), true)}>
          <Icon name="open"/>{domain(link)} · {index + 1}
        </Button>)}
      </section>
      {!planned && <Collapsible className="more-preparation" open={history} onOpenChange={setHistory}>
        <CollapsibleTrigger><Icon name="wave"/>Расшифровка<Icon name="chevron"/></CollapsibleTrigger>
        <CollapsiblePanel>
          {history && <RecordingHistory key={item.key + ":" + item.revision + ":" + version} itemKey={item.key}/>}
        </CollapsiblePanel>
      </Collapsible>}
      <section className="calendar-manage">
        {!planned && timed && <Button className="link" disabled={disabled || dirty} data-agent-confirm="Убрать дату, сохранив чат и историю"
          onClick={() => void run(unschedule)}>Убрать из расписания</Button>}
        {item.phase === "active" && <Button className="link" disabled={disabled || dirty} data-agent-confirm="Завершить встречу"
          onClick={() => finish(item)}>Завершить встречу</Button>}
        <Button className="link" disabled={disabled || dirty} onClick={() => setDeleting(item)}><Icon name="trash"/>{deleteTitle}</Button>
      </section>
    </div>
    {error && <p className="calendar-error" role="alert">{error}</p>}
    <div className="calendar-launch">
      {dirty ? <Button className="primary" onClick={() => edit()}>Вернуться к правкам</Button> : <>
        {(planned || item.phase === "chat") && <span><Icon name="micOff"/>Звук при старте выключен</span>}
        {item.callUrl && <Button className="small-action" disabled={disabled} data-agent-confirm="Открыть ссылку созвона в браузере"
          onClick={() => void run(() => meetings.link(item, null), true)}><Icon name="video"/>Перейти на созвон</Button>}
        {!planned && <Button className={item.phase === "chat" ? "small-action" : "primary"}
          disabled={disabled} onClick={() => open(item.key)}>Открыть чат<Icon name="next"/></Button>}
        {(planned || item.phase === "chat") &&
          <Button className="primary" disabled={disabled} data-agent-confirm="Начать встречу и открыть чат"
            onClick={() => start(item)}>Начать встречу<Icon name="next"/></Button>}
      </>}
    </div>
    {deleting && <Dialog title={deleting.phase === "planned" ? "Удалить план?" : "Удалить встречу и чат?"}
      close={() => { if (!working) setDeleting(undefined); }}>
      <p>«{deleting.name}»</p>
      {deleting.phase === "planned" ? <p>Исчезнут план, его подготовка и заметки. Предыдущий чат и общие материалы сохранятся.</p>
        : <p>Остановятся ответ и запись. Удалятся встреча, переписка, заметки, материалы, связи, зависимые ответы,
          история инструментов, файлы звука и расшифровки этого чата.</p>}
      <p>Отменить удаление нельзя.</p>
      <div className="dialog-actions">
        <Button autoFocus className="small-action" disabled={disabled} onClick={() => setDeleting(undefined)}>Отмена</Button>
        <Button className="danger" disabled={disabled} data-agent-confirm="Удалить встречу со всеми её данными"
          onClick={() => void run(() => remove(deleting))}>Удалить</Button>
      </div>
    </Dialog>}
  </>;
}
