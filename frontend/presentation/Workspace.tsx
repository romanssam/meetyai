import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useConversation, type Conversation } from "../application/useConversation";
import { useCaptureSession } from "../application/useCaptureSession";
import type { Settings } from "../domain/settings";
import { preferences } from "../infrastructure/settings";
import { SettingsPage, type SettingsSection } from "./SettingsPage";
import type { ReadingPosition } from "../application/useReadingPosition";
import { needsOriginChoice, type Addition, type Library, type Meeting, type NewMeeting, type Summary } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { tauriCapture } from "../infrastructure/tauriCapture";
import { Icon } from "./Marks";
import { Sidebar } from "./Sidebar";
import { ConfirmDraft, copyWithOrigin } from "./Paste";
import { Notebook, emptyEntry } from "./Notebook";
import { StartMeeting } from "./StartMeeting";
import { Chat } from "./Chat";
import { Dialog } from "./Dialog";
import { Studio } from "./Studio";
import { phaseName } from "./format";

type Navigate = (action: () => void) => void;

function Room({ meeting, sources, update, register, unlink, chat, loading, position, settings, editing, setCapturing, openMcp, openProfile }: {
  meeting: Meeting; sources: string[]; update: (room: Meeting) => void;
  register: (guard: Navigate | null) => void; unlink: () => Promise<void>;
  chat: Conversation; loading: boolean; openMcp: () => void;
  position: ReadingPosition;
  settings: Settings; editing: boolean; setCapturing: (active: boolean) => void; openProfile: () => void;
}) {
  const [draft, change] = useState(emptyEntry);
  const [unconfirmed, ask] = useState<Addition>();
  const [view, setView] = useState<"chat" | "transcript" | "notes">("chat");
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [leave, setLeave] = useState<(() => void) | null>(null);
  const capture = useCaptureSession(tauriCapture, meeting.key, settings.audio);
  const busy = !!chat.pending || loading;
  const changed = !!draft.text.trim();
  const dirty = useRef(false);
  dirty.current = changed || saving;
  useEffect(() => {
    setCapturing(capture.busy);
    return () => setCapturing(false);
  }, [capture.busy, setCapturing]);

  useEffect(() => {
    if (editing) return;
    const app = getCurrentWindow();
    const listening = app.onCloseRequested(event => {
      if (!dirty.current) return;
      event.preventDefault();
      setLeave(() => () => void app.destroy());
    });
    return () => { void listening.then(remove => remove()); };
  }, [editing]);

  useEffect(() => {
    if (!capture.busy && !saving && !changed) return;
    register(action => {
      if (capture.busy || saving) {
        setError("Перед сменой встречи остановите захват и дождитесь сохранения.");
        return;
      }
      setLeave(() => action);
    });
    return () => register(null);
  });

  async function refresh() {
    try { update(await meetings.open(meeting.key)); }
    catch (cause) {
      update({ ...meeting, entries: [], messages: [], goal: "", sources: [] });
      setError(String(cause));
    }
  }

  async function save(source?: string, separate?: Addition) {
    if (saving || busy) return false;
    setSaving(true);
    setError("");
    try {
      update(await meetings.save(meeting.key, separate ?? (!source && changed ? draft : undefined), source));
      if (!source && !separate) change(emptyEntry());
      return true;
    } catch (cause) {
      if (!source && !separate && needsOriginChoice(cause, draft)) ask(draft);
      else setError(String(cause));
      return false;
    } finally {
      setSaving(false);
    }
  }

  return <section className="room">
    <header className="room-head">
      <div><h1 title={meeting.name}>{meeting.name}</h1>
        <span className="mode"><Icon name={meeting.contextKey ? "folder" : "search"}/>{meeting.contextName || "Автопоиск"}</span>
      </div>
      <span className={`status ${capture.session.phase}`}><i/>{phaseName[capture.session.phase]}</span>
    </header>
    {meeting.linkedKey && <div className="linked-meeting">
      <Icon name="chain"/><span>Связан с чатом «{meeting.linkedName}»</span>
      <button type="button" className="link" disabled={saving || loading} onClick={() => void unlink()}>Снять связь</button>
    </div>}
    <nav className="tabs">
      <button aria-pressed={view === "chat"} onClick={() => setView("chat")}><Icon name="transcript"/>Чат</button>
      <button aria-pressed={view === "transcript"} onClick={() => setView("transcript")}><Icon name="wave"/>Расшифровка</button>
      <button className="note-tab" aria-pressed={view === "notes"} onClick={() => setView("notes")}><Icon name="notes"/>Заметки</button>
      <button className="link save-room" disabled={busy || saving} onClick={() => void save()}>
        <Icon name="check"/>{saving ? "Сохраняем…" : changed ? "Сохранить встречу" : "Сохранено"}
      </button>
    </nav>
    {error && <div className="room-error" role="alert">{error}<button className="icon-button" onClick={() => setError("")}><Icon name="close"/></button></div>}
    <div className={`room-body view-${view}`}>
      <Chat meetingKey={meeting.key} meetingName={meeting.name} chat={chat} position={position} settings={settings}
        refresh={refresh} saving={saving || loading || chat.blocked} openMcp={openMcp} openProfile={openProfile}/>
      <Notebook meeting={meeting} draft={draft} origins={chat.origins} available={chat.available}
        change={change} sources={sources} save={save} disabled={saving || busy}/>
      {view === "transcript" && <Studio capture={capture} embedded disabled={busy || saving || chat.blocked}
        send={clip => { setView("chat"); void chat.send(clip); }}/>}
    </div>
    {leave && <Dialog title="Сохранить изменения встречи?" close={() => setLeave(null)}>
      <p>{draft.kind === "note" ? "Заметка" : "Материал"} останется в этой встрече.</p>
      {error && <p role="alert">{error}</p>}
      <div className="dialog-actions">
        <button className="small-action" onClick={leave} disabled={saving}>Без сохранения</button>
        <button className="primary" disabled={busy || saving} onClick={async () => { if (await save()) leave(); }}>Сохранить встречу</button>
      </div>
    </Dialog>}
    {unconfirmed === draft && <ConfirmDraft text={draft.text} close={() => ask(undefined)}
      confirm={() => change({ ...draft, confirmedIndependent: true })}/>}
  </section>;
}

function OfflineStudio() {
  return <Studio capture={useCaptureSession(tauriCapture)}/>;
}

export function Workspace() {
  const [library, setLibrary] = useState<Library>();
  const [active, open] = useState<Meeting>();
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [menu, toggle] = useState(false);
  const [formId, setFormId] = useState(0);
  const [group, setGroup] = useState<string>();
  const [settings, configure] = useState<Settings>();
  const [editing, edit] = useState<{ initial: Settings; section: SettingsSection }>();
  const [capturing, setCapturing] = useState(false);
  const guard = useRef<Navigate | null>(null);
  const positions = useRef(new Map<string, ReadingPosition>());
  function position(key: string) {
    const existing = positions.current.get(key);
    if (existing) return existing;
    const next = { follow: true, offset: 0 };
    positions.current.set(key, next);
    return next;
  }
  const chat = useConversation(active, update);
  async function refresh() {
    setLibrary(await meetings.library());
    setError("");
  }
  async function initialize() {
    try {
      await refresh();
      configure(await preferences.read());
    } catch (cause) { setError(String(cause)); }
  }
  useEffect(() => { void initialize(); }, []);
  async function settingsPage(section: SettingsSection = "Codex") {
    toggle(false);
    if (capturing || chat.pending || chat.blocked) {
      setError("Перед изменением настроек остановите захват и дождитесь ответа или отмените его.");
      return;
    }
    setError("");
    setLoading(true);
    try {
      const current = await preferences.read();
      if (current.revision !== settings?.revision) configure(current);
      edit({ initial: current, section });
    }
    catch (cause) { setError(String(cause)); }
    finally { setLoading(false); }
  }
  async function finishSettings(next?: Settings) {
    if (active) {
      try { update(await meetings.open(active.key)); }
      catch (cause) {
        update({ ...active, messages: [], entries: [], sources: [], goal: "" });
        setError(String(cause));
      }
    }
    if (next) configure(next);
    edit(undefined);
  }
  async function exitFromSettings() {
    const destroy = () => void getCurrentWindow().destroy();
    if (!guard.current) return destroy();
    await finishSettings();
    if (guard.current) guard.current(destroy);
    else destroy();
  }
  useEffect(() => {
    if (!active || loading) return;
    let current = true;
    async function revalidate() {
      if (!active) return;
      try {
        const room = await meetings.open(active.key);
        if (!current) return;
        if (room.linkedKey !== active.linkedKey) chat.forget(active.key);
        update(room);
      } catch (cause) {
        if (!current) return;
        chat.forget(active.key);
        update({ ...active, messages: [], entries: [], goal: "", sources: [] });
        setError(String(cause));
      }
    }
    window.addEventListener("focus", revalidate);
    return () => {
      current = false;
      window.removeEventListener("focus", revalidate);
    };
  }, [active, loading]);
  async function navigate(key?: string, create?: NewMeeting, initialGroup?: string) {
    if (loading) return;
    toggle(false);
    setLoading(true);
    setError("");
    try {
      const room = create ? await meetings.create(create) : key ? await meetings.open(key) : undefined;
      open(room);
      setGroup(initialGroup);
      if (!room) setFormId(id => id + 1);
      await refresh();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setLoading(false);
    }
  }
  function go(key?: string, initialGroup?: string) {
    toggle(false);
    const action = () => void navigate(key, undefined, initialGroup);
    if (guard.current) guard.current(action);
    else action();
  }
  function update(room: Meeting) {
    open(current => current?.key === room.key ? room : current);
  }
  async function unlink() {
    if (!active || loading) return;
    setLoading(true);
    try {
      const room = await meetings.unlink(active.key);
      chat.forget(active.key);
      update(room);
      await refresh();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setLoading(false);
    }
  }
  async function remove(room: Summary) {
    if (loading) return;
    setLoading(true);
    try {
      const next = await meetings.remove(room.key);
      chat.forget(room.key, true);
      positions.current.delete(room.key);
      setLibrary(next);
      if (active?.key === room.key) open(undefined);
      else if (active?.linkedKey === room.key) {
        try { update(await meetings.open(active.key)); }
        catch (cause) { open(undefined); setError(String(cause)); }
      }
    } finally {
      setLoading(false);
    }
  }
  if (!library) return error ? <>
    <div className="room-error" role="alert">База встреч недоступна. {error}<button className="link" onClick={() => void initialize()}>Повторить</button></div>
    <OfflineStudio/>
  </> : <div className="feed-empty">Открываем встречи…</div>;
  if (!settings) return error ? <div className="room-error" role="alert">{error}<button className="link" onClick={() => void initialize()}>Повторить</button></div>
    : <div className="feed-empty">Открываем настройки…</div>;
  return <main className={`app ${menu ? "menu-open" : ""} ${editing ? "editing" : ""}`}
    onCopy={event => copyWithOrigin(event, active?.key ?? "")} onCut={event => copyWithOrigin(event, active?.key ?? "")}
    onDrop={event => { if (event.dataTransfer.types.includes("text/plain")) event.preventDefault(); }}>
    <button className="icon-button menu" aria-label="Встречи" onClick={() => toggle(!menu)}><Icon name="menu" size={19}/></button>
    {menu && <button className="shade" aria-label="Закрыть список" onClick={() => toggle(false)}/>}
    <Sidebar library={library} activeKey={active?.key} busy={loading || !!editing} go={go} change={setLibrary} remove={remove} settings={() => void settingsPage()}/>
    <div className="content" hidden={!!editing}>
      {error && <div role="alert" className="room-error">{error}<button className="icon-button" aria-label="Закрыть ошибку" onClick={() => setError("")}><Icon name="close"/></button></div>}
      {active ? <Room key={active.key} meeting={active} sources={library.sources} update={update} unlink={unlink}
        chat={chat} settings={settings} editing={!!editing} setCapturing={setCapturing} openMcp={() => void settingsPage("MCP-серверы")}
        openProfile={() => void settingsPage(settings.activeAgent === "codex" ? "Codex" : "Агенты")}
        position={position(active.key)} loading={loading} register={handler => { guard.current = handler; }}/>
        : <StartMeeting key={formId} initialGroup={group} library={library} refresh={refresh} busy={loading} start={data => void navigate(undefined, data)}/>}
    </div>
    {editing && <SettingsPage initial={editing.initial} initialSection={editing.section} close={() => void finishSettings()} exit={exitFromSettings} saved={finishSettings}/>}
  </main>;
}
