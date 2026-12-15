import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Button } from "@ui-sdk/react/button";
import { Drawer, DrawerTrigger } from "@ui-sdk/react/drawer";
import { useShortcut, useShortcutHint } from "@ui-sdk/react/shortcuts";
import { createToggleGroupController, Toggle, ToggleGroup } from "@ui-sdk/react/toggle";
import { useConversation, type Conversation } from "../application/useConversation";
import { useCaptureSession } from "../application/useCaptureSession";
import type { Settings } from "../domain/settings";
import { preferences } from "../infrastructure/settings";
import { SettingsPage, type SettingsSection } from "./SettingsPage";
import type { ReadingPosition } from "../application/useReadingPosition";
import { needsOriginChoice, type Addition, type Library, type Meeting, type NewMeeting, type Summary } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { tauriCapture } from "../infrastructure/tauriCapture";
import { WindowBar } from "./WindowBar";
import { MeetingSearch } from "./MeetingSearch";
import { BrandMark, Icon } from "./Marks";
import { Sidebar } from "./Sidebar";
import { ConfirmDraft, copyWithOrigin } from "./Paste";
import { Notebook, emptyEntry } from "./Notebook";
import { StartMeeting } from "./StartMeeting";
import { Chat } from "./Chat";
import { Dialog } from "./Dialog";
import { Studio } from "./Studio";
import { phaseName } from "./format";

type Navigate = (action: () => void) => void;
type MeetingView = "chat" | "transcript" | "notes";

const meetingsKeys = "ctrl+shift+l ctrl+shift+д";
const notesKeys = "ctrl+shift+n ctrl+shift+т";
const drawerWidth = "(max-width: 1050px)";
const notesTabWidth = "(max-width: 780px)";

function Room({ meeting, sources, update, register, unlink, chat, loading, position, settings, editing, setCapturing, openMcp, openProfile }: {
  meeting: Meeting; sources: string[]; update: (room: Meeting) => void;
  register: (guard: Navigate | null) => void; unlink: () => Promise<void>;
  chat: Conversation; loading: boolean; openMcp: () => void;
  position: ReadingPosition;
  settings: Settings; editing: boolean; setCapturing: (active: boolean) => void; openProfile: () => void;
}) {
  const [draft, change] = useState(emptyEntry);
  const [unconfirmed, ask] = useState<Addition>();
  const [showNotes, setShowNotes] = useState(true);
  const [view, setView] = useState<MeetingView>("chat");
  const [tabs] = useState(createToggleGroupController<MeetingView>);
  const previousView = useRef<"chat" | "transcript">("chat");
  const notesSwitch = useRef<HTMLButtonElement>(null);
  const notesHint = useShortcutHint(notesKeys);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const [leave, setLeave] = useState<(() => void) | null>(null);
  const capture = useCaptureSession(tauriCapture, meeting.key, settings.audio);
  const busy = !!chat.pending || loading;
  const changed = !!draft.text.trim();
  const dirty = useRef(false);
  dirty.current = changed || saving;
  function selectView(next: MeetingView) {
    if (next === "notes" && view !== "notes") {
      previousView.current = view;
      setShowNotes(true);
    }
    setView(next);
  }
  useShortcut(editing ? null : notesKeys, event => {
    if (event.isComposing) return;
    if (window.matchMedia(notesTabWidth).matches) {
      const next = view === "notes" ? previousView.current : "notes";
      selectView(next);
      tabs.focus(next);
    } else if (view === "transcript") {
      setShowNotes(true);
      setView("chat");
      tabs.focus("chat");
    } else {
      if (showNotes && document.activeElement?.closest(".notebook")) notesSwitch.current?.focus();
      setShowNotes(!showNotes);
    }
  }, { description: "Показать или скрыть заметки" });
  useEffect(() => {
    const compact = window.matchMedia(notesTabWidth);
    const expandChat = () => {
      if (!compact.matches) setView(current => current === "notes" ? "chat" : current);
    };
    compact.addEventListener("change", expandChat);
    return () => compact.removeEventListener("change", expandChat);
  }, []);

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
    if (!source && !separate && changed && draft.timeMs != null && draft.timeMs < 0) {
      setError("Момент встречи не может быть отрицательным.");
      return false;
    }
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
        {meeting.contextName && <span className="mode"><Icon name="layers"/>{meeting.contextName}</span>}
      </div>
      {view !== "transcript" && <Button className={`status ${capture.session.phase}`} title="Открыть управление звуком"
        onClick={() => setView("transcript")}><Icon name={capture.busy ? "wave" : "micOff"}/>{phaseName[capture.session.phase]}</Button>}
    </header>
    {meeting.linkedKey && <div className="linked-meeting">
      <Icon name="chain"/><span>Связан с чатом «{meeting.linkedName}»</span>
      <Button className="link" data-agent-confirm="Снять связь с другим чатом" disabled={saving || loading} onClick={unlink}>Снять связь</Button>
    </div>}
    <nav className="tabs">
      <ToggleGroup controller={tabs} aria-label="Вид встречи" value={[view]} deselectable={false} onValueChange={([next], details) => {
        if (!next) return details.cancel();
        selectView(next);
      }}>
        <Toggle value="chat"><Icon name="transcript"/>Чат</Toggle>
        <Toggle value="transcript"><Icon name="wave"/>Расшифровка</Toggle>
        <Toggle className="note-tab" value="notes" aria-keyshortcuts={notesHint.ariaKeyshortcuts}
          title={`Заметки (${notesHint.text})`}><Icon name="notes"/>Заметки</Toggle>
      </ToggleGroup>
      {(changed || saving) && <Button className="link save-room" data-agent-confirm="Сохранить изменения встречи" disabled={busy || saving} onClick={() => void save()}>
        <Icon name="check"/>{saving ? "Сохраняем…" : "Сохранить встречу"}
      </Button>}
      {view === "chat" && <Toggle ref={notesSwitch} className="notebook-switch" pressed={showNotes} onPressedChange={setShowNotes}
        aria-keyshortcuts={notesHint.ariaKeyshortcuts}
        title={`${showNotes ? "Скрыть заметки" : "Открыть заметки"} (${notesHint.text})`}><Icon name="notes"/>Заметки</Toggle>}
    </nav>
    {error && <div className="room-error" role="alert">{error}<Button className="icon-button" aria-label="Закрыть ошибку" onClick={() => setError("")}><Icon name="close"/></Button></div>}
    <div className={`room-body view-${view}`} data-notes={showNotes}>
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
        <Button className="small-action" data-agent-confirm="Закрыть встречу без сохранения черновика" onClick={leave} disabled={saving}>Без сохранения</Button>
        <Button className="primary" data-agent-confirm="Сохранить изменения и закрыть встречу" disabled={busy || saving} onClick={async () => { if (await save()) leave(); }}>Сохранить встречу</Button>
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
  const [collapsed, collapse] = useState(false);
  const [menu, toggle] = useState(false);
  const [formId, setFormId] = useState(0);
  const [group, setGroup] = useState<string>();
  const [settings, configure] = useState<Settings>();
  const [editing, edit] = useState<{ initial: Settings; section: SettingsSection }>();
  const [capturing, setCapturing] = useState(false);
  const meetingsButton = useRef<HTMLButtonElement>(null);
  const meetingsHint = useShortcutHint(meetingsKeys);
  const meetingsLabel = collapsed ? "Показать встречи" : "Скрыть встречи";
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
  useShortcut(library && settings && !editing ? meetingsKeys : null, event => {
    if (event.isComposing) return;
    if (window.matchMedia(drawerWidth).matches) {
      toggle(!menu);
    } else {
      if (!collapsed && document.activeElement?.closest(".sidebar")) meetingsButton.current?.focus();
      collapse(!collapsed);
    }
  }, {
    description: "Показать или скрыть встречи",
    layer: menu ? () => document.querySelector(".meeting-drawer") : undefined,
  });
  useEffect(() => {
    const narrow = window.matchMedia(drawerWidth);
    const closeMenu = () => { if (!narrow.matches) toggle(false); };
    narrow.addEventListener("change", closeMenu);
    return () => narrow.removeEventListener("change", closeMenu);
  }, []);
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
  useEffect(() => {
    if (active || editing || !settings) return;
    const app = getCurrentWindow();
    const listening = app.onCloseRequested(event => {
      if (!guard.current) return;
      event.preventDefault();
      guard.current(() => void app.destroy());
    });
    return () => { void listening.then(remove => remove()); };
  }, [settings, active, editing]);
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
        update({ ...active, linkedKey: null, linkedName: null, messages: [], entries: active.entries.filter(entry => !entry.origin) });
        try { update(await meetings.open(active.key)); }
        catch (cause) { open(undefined); setError(String(cause)); }
      }
    } finally {
      setLoading(false);
    }
  }
  const bar = <WindowBar>
    <div className="window-brand">
      <div className="wordmark"><BrandMark/><span>Meety<span className="wordmark-ai">AI</span></span></div>
      {library && settings && <>
        <Button ref={meetingsButton} className="icon-button collapse" aria-expanded={!collapsed}
          aria-keyshortcuts={meetingsHint.ariaKeyshortcuts} title={`${meetingsLabel} (${meetingsHint.text})`}
          aria-label={meetingsLabel} onClick={() => collapse(!collapsed)}>
          <Icon name="menu" size={19}/>
        </Button>
        <DrawerTrigger className="icon-button menu" aria-label="Встречи" aria-keyshortcuts={meetingsHint.ariaKeyshortcuts}
          title={`Встречи (${meetingsHint.text})`}><Icon name="menu" size={19}/></DrawerTrigger>
      </>}
    </div>
    {library && settings && <MeetingSearch library={library} activeKey={active?.key} go={go} disabled={loading || !!editing}/>}
  </WindowBar>;
  if (!library || !settings) return <main className="startup">
    {bar}
    {error ? <>
      <div className="room-error" role="alert">{!library && "База встреч недоступна. "}{error}
        <Button className="link" onClick={() => void initialize()}>Повторить</Button>
      </div>
      {!library && <OfflineStudio/>}
    </> : <div className="feed-empty">{library ? "Открываем настройки…" : "Открываем встречи…"}</div>}
  </main>;
  return <main className={`app ${editing ? "editing" : ""}`} data-collapsed={collapsed}
    onCopy={event => copyWithOrigin(event, active?.key ?? "")} onCut={event => copyWithOrigin(event, active?.key ?? "")}
    onDrop={event => { if (event.dataTransfer.types.includes("text/plain")) event.preventDefault(); }}>
    <Drawer side="left" open={menu} onOpenChange={toggle}>
      {bar}
      <Sidebar inDrawer={menu} library={library} activeKey={active?.key} busy={loading || !!editing} go={go}
        change={setLibrary} remove={remove} settings={() => void settingsPage()}/>
    </Drawer>
    <div className="content" hidden={!!editing}>
      {error && <div role="alert" className="room-error">{error}<Button className="icon-button" aria-label="Закрыть ошибку" onClick={() => setError("")}><Icon name="close"/></Button></div>}
      {active ? <Room key={active.key} meeting={active} sources={library.sources} update={update} unlink={unlink}
        chat={chat} settings={settings} editing={!!editing} setCapturing={setCapturing} openMcp={() => void settingsPage("MCP-серверы")}
        openProfile={() => void settingsPage(settings.activeAgent === "codex" ? "Codex" : "Агенты")}
        position={position(active.key)} loading={loading} register={handler => { guard.current = handler; }}/>
        : <StartMeeting key={formId} initialGroup={group} register={handler => { guard.current = handler; }} library={library} refresh={refresh} busy={loading} start={data => void navigate(undefined, data)}/>}
    </div>
    {editing && <SettingsPage initial={editing.initial} initialSection={editing.section} close={() => void finishSettings()} exit={exitFromSettings} saved={finishSettings}/>}
  </main>;
}
