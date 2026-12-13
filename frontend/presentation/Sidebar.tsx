import { useState } from "react";
import type { Group, Library, Summary } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { Dialog } from "./Dialog";
import { BrandMark, Icon } from "./Marks";
import { GroupField, uniqueName } from "./MeetingFields";
import { useSharedPaste } from "./Paste";

type Menu = { type: "group" | "rename"; group?: Group } | { type: "chat" | "delete"; room: Summary };

export function Sidebar({ library, activeKey, busy, go, change, remove, settings }: {
  library: Library; activeKey?: string; busy: boolean; go: (key?: string, group?: string) => void;
  change: (library: Library) => void; remove: (room: Summary) => Promise<void>;
  settings: () => void;
}) {
  const [menu, setMenu] = useState<Menu>();
  const [name, setName] = useState("");
  const [groupKey, setGroup] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);
  const transfer = useSharedPaste();
  const { groups, meetings: rooms, cleanup } = library;
  const disabled = busy || saving;
  function close() {
    setMenu(undefined);
    setError("");
  }
  async function run(action: () => Promise<Library | void>) {
    if (disabled) return;
    setSaving(true);
    setError("");
    try {
      const updated = await action();
      if (updated) change(updated);
      close();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setSaving(false);
    }
  }
  function groupMenu(group?: Group) {
    transfer.reset();
    setName(group?.name ?? "");
    setMenu({ type: group ? "group" : "rename", group });
  }
  function row(room: Summary) {
    const title = uniqueName(room, rooms);
    return <div className="chat-row" key={room.key}>
      <button aria-current={activeKey === room.key} onClick={() => go(room.key)} disabled={disabled || activeKey === room.key}>
        <Icon name={room.linkedKey ? "chain" : "transcript"} size={17}/>
        <span>{title}<small>{room.contextName || "Автопоиск"}</small></span>
      </button>
      <button aria-label={"Меню чата " + title} disabled={disabled} onClick={() => {
        setGroup(room.groupKey);
        setMenu({ type: "chat", room });
      }}><Icon name="more" size={18}/></button>
    </div>;
  }
  function section(group: Group) {
    const title = uniqueName(group, groups);
    const items = rooms.filter(item => item.groupKey === group.key);
    return <section className="meeting-group" key={group.key}>
      <div className="group-row">
        <button aria-expanded={!group.collapsed} aria-label={(group.collapsed ? "Развернуть" : "Свернуть") + " группу " + title}
          disabled={disabled} onClick={() => void run(() => meetings.group(group.key, group.name, !group.collapsed))}>
          <Icon name="chevron" size={15}/><span>{title}</span><small>{items.length}</small>
        </button>
        <button aria-label={"Новая встреча в группе " + title} disabled={disabled} onClick={() => go(undefined, group.key)}><Icon name="add"/></button>
        <button aria-label={"Меню группы " + title} disabled={disabled} onClick={() => groupMenu(group)}><Icon name="more" size={18}/></button>
      </div>
      <div className="group-items" inert={group.collapsed} aria-hidden={group.collapsed}><div>{items.map(row)}</div></div>
    </section>;
  }
  const group = menu && "group" in menu ? menu.group : undefined;
  const room = menu && "room" in menu ? menu.room : undefined;
  return <>
    <aside className="sidebar">
      <div className="wordmark"><BrandMark/><span>Meety<span className="wordmark-ai">AI</span></span></div>
      <button className="primary" onClick={() => go()} disabled={disabled}><Icon name="add" size={20}/>Новая встреча</button>
      <div className="section-heading">
        <h2>Сохранённые встречи</h2>
        <button className="icon-button" title="Создать группу" aria-label="Создать группу" disabled={disabled} onClick={() => groupMenu()}><Icon name="folder" size={18}/></button>
      </div>
      <nav aria-label="Сохранённые встречи">
        {groups.map(section)}
        <h3>Без группы</h3>
        {rooms.filter(item => !item.groupKey).map(row)}
      </nav>
      {error && !menu && <p role="alert">{error}</p>}
      <button className="open-settings" disabled={disabled} onClick={settings}><Icon name="settings" size={18}/>Настройки</button>
      <footer><Icon name="database" size={17}/><span>Локальная база<small>accountingsystemfrontend</small></span></footer>
    </aside>
    {(cleanup.pending > 0 || cleanup.retryable || cleanup.warnings.length > 0) && <div className="cleanup" role="status">
      <div>{cleanup.warnings.map(warning => <p key={warning}>{warning}</p>)}
        {cleanup.pending > 0 && <p>Не удалось удалить все файлы. Осталось заданий · {cleanup.pending}</p>}
      </div>
      {(cleanup.pending > 0 || cleanup.retryable) && <button className="small-action" disabled={disabled} onClick={() => void run(meetings.retryCleanup)}>Повторить очистку</button>}
      {!cleanup.pending && !cleanup.retryable && <button className="icon-button" aria-label="Скрыть предупреждение"
        onClick={() => change({ ...library, cleanup: { ...cleanup, warnings: [] } })}><Icon name="close"/></button>}
    </div>}
    {menu && <Dialog close={() => { if (!saving) close(); }}
      title={menu.type === "delete" ? "Удалить чат?" : room ? uniqueName(room, rooms)
        : menu.type === "rename" ? (group ? "Переименовать группу" : "Новая группа") : name}>
      {menu.type === "rename" && <form className="fields" onSubmit={async event => {
        event.preventDefault();
        if (!await transfer.verify(name)) return;
        void run(() => meetings.group(group?.key ?? null, name.trim(), group?.collapsed ?? false,
          transfer.confirmedValues(name).map(value => value.trim())));
      }}>
        <label>Название группы<input autoFocus required maxLength={150} value={name} onChange={event => setName(event.target.value)}
          onPaste={event => transfer.paste(event, setName)}/></label>
        <button className="primary" disabled={disabled || transfer.busy || !name.trim()}>{group ? "Сохранить" : "Создать"}</button>
      </form>}
      {menu.type === "group" && group && <>
        <p>При удалении группы все её чаты перейдут в «Без группы».</p>
        <div className="dialog-actions">
          <button className="small-action" disabled={disabled} onClick={() => setMenu({ type: "rename", group })}>Переименовать</button>
          <button className="cancel" disabled={disabled} onClick={() => void run(() => meetings.removeGroup(group.key))}><Icon name="trash"/>Удалить группу</button>
        </div>
      </>}
      {menu.type === "chat" && room && <div className="fields">
        <GroupField groups={groups} label="Переместить в группу" value={groupKey} change={setGroup}/>
        <div className="dialog-actions">
          <button className="cancel" disabled={disabled} onClick={() => setMenu({ type: "delete", room })}><Icon name="trash"/>Удалить чат</button>
          <button className="primary" disabled={disabled || room.groupKey === groupKey} onClick={() => void run(() => meetings.move(room.key, groupKey))}>Переместить</button>
        </div>
      </div>}
      {menu.type === "delete" && room && <>
        <p>В чате <strong>«{uniqueName(room, rooms)}»</strong> остановятся ответ и запись. Отменить удаление нельзя.</p>
        <ul className="deletion-list">
          <li>Карточка, переписка, частичные ответы и отправленные фрагменты речи</li>
          <li>Заметки, несохранённые правки и материалы этой встречи</li>
          <li>Связи, цитаты, зависимые ответы, история инструментов и поисковые индексы</li>
          <li>Файлы звука и расшифровки, которые принадлежат чату</li>
        </ul>
        <div className="dialog-actions">
          <button className="small-action" autoFocus disabled={disabled} onClick={close}>Отмена</button>
          <button className="danger" disabled={disabled} onClick={() => void run(() => remove(room))}>{saving ? "Удаляем…" : "Удалить чат"}</button>
        </div>
      </>}
      {error && <p role="alert">{error}</p>}
      {transfer.dialog}
    </Dialog>}
  </>;
}
