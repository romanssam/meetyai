import { useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import { DrawerBackdrop, DrawerClose, DrawerContent } from "@ui-sdk/react/drawer";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import type { Group, Library, Summary } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { Dialog } from "./Dialog";
import { BrandMark, Icon } from "./Marks";
import { GroupField, uniqueName } from "./MeetingFields";
import { useSharedPaste } from "./Paste";

type Menu = { type: "group" | "rename"; group?: Group } | { type: "chat" | "delete"; room: Summary };

export function Sidebar({ library, activeKey, busy, go, change, remove, settings, inDrawer, calendar, calendarActive, start }: {
  library: Library; activeKey?: string; busy: boolean; go: (key?: string, group?: string) => void;
  change: (library: Library) => void; remove: (room: Summary) => Promise<void>;
  settings: () => void; inDrawer: boolean;
  calendar: (key?: string, undated?: boolean) => void; calendarActive: boolean; start: (item: Summary) => void;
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
      <Button aria-current={activeKey === room.key} onClick={() => go(room.key)} disabled={disabled || activeKey === room.key}>
        <Icon name={room.linkedKey ? "chain" : "transcript"} size={17}/>
        <span title={room.contextName ? title + " · " + room.contextName : title}>{title}</span>
      </Button>
      <Button aria-label={"Меню чата " + title} disabled={disabled} onClick={() => {
        setGroup(room.groupKey);
        setMenu({ type: "chat", room });
      }}><Icon name="more" size={18}/></Button>
    </div>;
  }
  function section(group: Group) {
    const title = uniqueName(group, groups);
    const items = rooms.filter(item => item.groupKey === group.key);
    return <Collapsible className="meeting-group" render={<section/>} key={group.key} open={!group.collapsed} disabled={disabled}
      onOpenChange={(open, details) => {
        details.cancel();
        void run(() => meetings.group(group.key, group.name, !open));
      }}>
      <div className="group-row">
        <CollapsibleTrigger aria-label={(group.collapsed ? "Развернуть" : "Свернуть") + " группу " + title}>
          <Icon name="folder" size={17}/><span>{title}</span><small>{items.length}</small>
        </CollapsibleTrigger>
        <Button aria-label={"Новая встреча в группе " + title} disabled={disabled} onClick={() => go(undefined, group.key)}><Icon name="add"/></Button>
        <Button aria-label={"Меню группы " + title} disabled={disabled} onClick={() => groupMenu(group)}><Icon name="more" size={18}/></Button>
      </div>
      <CollapsiblePanel className="group-items"><div>{items.map(row)}</div></CollapsiblePanel>
    </Collapsible>;
  }
  const group = menu && "group" in menu ? menu.group : undefined;
  const room = menu && "room" in menu ? menu.room : undefined;
  const sidebar = <aside className="sidebar">
    {inDrawer && <div className="wordmark">
      <BrandMark/><span>Meety<span className="wordmark-ai">AI</span></span>
      <DrawerClose className="icon-button" aria-label="Закрыть список"><Icon name="close"/></DrawerClose>
    </div>}
    <Button className="new-meeting" onClick={() => go()} disabled={disabled}><Icon name="edit"/>Новая встреча<Icon name="add" size={18}/></Button>
    <Button className="calendar-navigation" onClick={() => calendar()} disabled={disabled} aria-current={calendarActive ? "page" : undefined}>
      <Icon name="calendar"/>Календарь
    </Button>
    <div className="section-heading">
      <h2>Встречи</h2>
      <Button className="icon-button" title="Создать группу" aria-label="Создать группу" disabled={disabled} onClick={() => groupMenu()}><Icon name="folderAdd" size={18}/></Button>
    </div>
    <nav aria-label="Сохранённые встречи">
      {rooms.filter(item => !item.groupKey).map(row)}
      {!rooms.length && <p className="no-meetings">Здесь появятся ваши встречи</p>}
      {groups.length > 0 && <h3>Группы</h3>}
      {groups.map(section)}
    </nav>
    {error && !menu && <p role="alert">{error}</p>}
    <Button className="open-settings" disabled={disabled} onClick={settings}><Icon name="settings" size={18}/>Настройки</Button>
  </aside>;
  return <>
    {inDrawer ? <>
      <DrawerBackdrop/>
      <DrawerContent className="meeting-drawer" aria-label="Встречи">{sidebar}</DrawerContent>
    </> : sidebar}
    {(cleanup.pending > 0 || cleanup.retryable || cleanup.warnings.length > 0) && <div className="cleanup" role="status">
      <div>{cleanup.warnings.map(warning => <p key={warning}>{warning}</p>)}
        {cleanup.pending > 0 && <p>Не удалось удалить все файлы. Осталось заданий · {cleanup.pending}</p>}
      </div>
      {(cleanup.pending > 0 || cleanup.retryable) && <Button className="small-action" disabled={disabled}
        data-agent-confirm="Повторить удаление оставшихся файлов встреч." onClick={() => void run(meetings.retryCleanup)}>Повторить очистку</Button>}
      {!cleanup.pending && !cleanup.retryable && <Button className="icon-button" aria-label="Скрыть предупреждение"
        onClick={() => change({ ...library, cleanup: { ...cleanup, warnings: [] } })}><Icon name="close"/></Button>}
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
        <Field>
          <FieldLabel>Название группы</FieldLabel>
          <Input autoFocus required maxLength={150} value={name} onValueChange={setName} onPaste={event => transfer.paste(event, setName)}/>
        </Field>
        <Button type="submit" className="primary" data-agent-confirm="Сохранить группу встреч"
          disabled={disabled || transfer.busy || !name.trim()}>{group ? "Сохранить" : "Создать"}</Button>
      </form>}
      {menu.type === "group" && group && <>
        <p>При удалении группы все её чаты перейдут в «Без группы».</p>
        <div className="dialog-actions">
          <Button className="small-action" disabled={disabled} onClick={() => setMenu({ type: "rename", group })}>Переименовать</Button>
          <Button className="cancel" disabled={disabled} data-agent-confirm={`Удалить группу «${uniqueName(group, groups)}» и перенести чаты в «Без группы».`}
            onClick={() => void run(() => meetings.removeGroup(group.key))}><Icon name="trash"/>Удалить группу</Button>
        </div>
      </>}
      {menu.type === "chat" && room && <div className="fields">
        <div className="chat-calendar-actions">
          <Button className="small-action" disabled={disabled} onClick={() => { close(); calendar(room.key, room.placement !== "timed"); }}>
            <Icon name="calendar"/>{room.placement === "timed" ? "В календаре" : "Назначить дату"}
          </Button>
          {room.phase === "chat" && <Button className="small-action" disabled={disabled}
            data-agent-confirm="Начать встречу в этом чате" onClick={() => { close(); start(room); }}>Начать встречу</Button>}
        </div>
        <GroupField groups={groups} label="Переместить в группу" value={groupKey} change={setGroup}/>
        <div className="dialog-actions">
          <Button className="cancel" disabled={disabled} onClick={() => setMenu({ type: "delete", room })}><Icon name="trash"/>Удалить чат</Button>
          <Button className="primary" disabled={disabled || room.groupKey === groupKey} data-agent-confirm="Переместить чат в другую группу"
            onClick={() => void run(() => meetings.move(room.key, groupKey))}>Переместить</Button>
        </div>
      </div>}
      {menu.type === "delete" && room && <>
        <p>В чате <strong>«{uniqueName(room, rooms)}»</strong> остановятся ответ и запись. Отменить удаление нельзя.</p>
        <ul className="deletion-list">
          <li>Встреча в календаре, переписка, частичные ответы и отправленные фрагменты речи</li>
          <li>Заметки, несохранённые правки и материалы этой встречи</li>
          <li>Связи, цитаты, зависимые ответы, история инструментов и поисковые индексы</li>
          <li>Файлы звука и расшифровки, которые принадлежат чату</li>
        </ul>
        <div className="dialog-actions">
          <Button className="small-action" autoFocus disabled={disabled} onClick={close}>Отмена</Button>
          <Button className="danger" disabled={disabled} data-agent-confirm={`Удалить чат «${uniqueName(room, rooms)}» со всеми материалами и записями.`}
            onClick={() => void run(() => remove(room))}>{saving ? "Удаляем…" : "Удалить чат"}</Button>
        </div>
      </>}
      {error && <p role="alert">{error}</p>}
      {transfer.dialog}
    </Dialog>}
  </>;
}
