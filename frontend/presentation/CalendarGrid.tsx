import { useEffect, useMemo, useRef, useState } from "react";
import FullCalendar, {
  type CalendarRef, type EventInput, type EventDropInfo, type EventResizeDoneInfo, type EventDisplayInfo, type PluginInput,
} from "@fullcalendar/react";
import dayGrid from "@fullcalendar/react/daygrid";
import timeGrid from "@fullcalendar/react/timegrid";
import interaction from "@fullcalendar/react/interaction";
import ru from "@fullcalendar/react/locales/ru";
import classic from "@fullcalendar/react/themes/classic";
import "@fullcalendar/react/skeleton.css";
import "@fullcalendar/react/themes/classic/theme.css";
import "@fullcalendar/react/themes/classic/palette.css";
import type { CalendarItem, Slot } from "../domain/meeting";
import {
  type CalendarTimes, localTime, readSlot, selectedTimes, shiftedTimes, visibleTimes,
} from "../domain/calendarTime";
import { meetings } from "../infrastructure/meetings";

export type CalendarView = "timeGridDay" | "timeGridWeek" | "dayGridMonth";
export type CalendarRange = { from: number; to: number; view: CalendarView; title: string };
export type GridFocus = { ms: number; week?: boolean };
const civilTime: PluginInput = {
  name: "meetyai-civil-time",
  datePointTransforms: [span => ({ civilStart: span.range.start.toISOString().slice(0, span.allDay ? 10 : 16) })],
  dateSpanTransforms: [span => ({
    civilStart: span.range.start.toISOString().slice(0, 16), civilEnd: span.range.end.toISOString().slice(0, 16),
  })],
};
const plugins = [dayGrid, timeGrid, interaction, classic, civilTime];
const weekday = new Intl.DateTimeFormat("ru", { weekday: "short" });
const dayMonth = new Intl.DateTimeFormat("ru", { day: "numeric", month: "long" });
const monthYear = new Intl.DateTimeFormat("ru", { month: "long", year: "numeric" });

function title(start: Date, end: Date, view: string) {
  const last = new Date(end.getTime() - 1);
  const year = last.getFullYear() === new Date().getFullYear() ? "" : " " + last.getFullYear();
  if (view === "dayGridMonth") return monthYear.format(start).replace(/\s*г\.$/, "");
  if (view === "timeGridDay") return dayMonth.format(start) + year;
  const first = start.getMonth() === last.getMonth() ? start.getDate() : dayMonth.format(start);
  return first + "–" + dayMonth.format(last) + year;
}

function content({ event }: EventDisplayInfo, clock: Intl.DateTimeFormat) {
  const start = event.start ? clock.format(event.start) : "";
  const end = event.end && !event.extendedProps.point ? clock.format(event.end) : "";
  const time = end ? start + "–" + end : start + " · Идёт";
  const label = event.title + " · " + time;
  return <span className="calendar-event-text" title={label}
    ref={node => { node?.closest(".calendar-event")?.setAttribute("aria-label", label); }}>
    <b>{event.title}</b><span>{end ? start : "Идёт"}<span>{end ? "–" + end : " · " + start}</span></span>
  </span>;
}

type GridProps = {
  api: React.RefObject<CalendarRef | null>; view: CalendarView; visible: boolean;
  zone: string; focus?: GridFocus; items: CalendarItem[]; selected?: string;
  preview?: Slot; busy: boolean; changed: () => Promise<void>;
  onRange: (range: CalendarRange) => void; onOpen: (key: string) => void;
  onCreate: (times: CalendarTimes) => void;
  onAdjust: (item: CalendarItem, times: CalendarTimes, message: string) => void;
  onNotice: (message: string) => void; onMoving: (key?: string) => void;
};

export function CalendarGrid({
  api, view, zone, focus, visible, items, selected, preview, busy, changed, onRange, onOpen, onCreate, onAdjust, onNotice, onMoving,
}: GridProps) {
  const grid = useRef<HTMLDivElement>(null);
  const gesture = useRef<"active" | "cancelled" | null>(null);
  const pending = useRef(false);
  const [stack, setStack] = useState(2);
  const [hint, showHint] = useState("");
  const [monthCount, setMonthCount] = useState(3);
  const month = view === "dayGridMonth";
  const clock = useMemo(() => new Intl.DateTimeFormat("ru", { hour: "2-digit", minute: "2-digit", timeZone: zone }), [zone]);
  const events = useMemo(() => {
    const result: EventInput[] = [];
    for (const item of items) {
      const { start, end } = visibleTimes(item);
      if (start == null || item.key === selected && preview) continue;
      result.push({
        id: item.key, title: item.name, start: new Date(start), end: end != null ? new Date(end) : undefined,
        allDay: false, extendedProps: { item, point: end == null, rank: item.key === selected ? 0 : 1 },
        durationEditable: !month && end != null, class: "calendar-" + item.color,
      });
    }
    if (preview) {
      const existing = items.find(item => item.key === selected);
      result.push({
        id: selected, title: existing?.name ?? "Новая встреча", start: new Date(preview.planStartMs),
        end: new Date(preview.planEndMs), allDay: false, editable: false,
        extendedProps: { preview: true, rank: 0 }, class: "calendar-preview",
      });
    }
    return result;
  }, [items, selected, preview, month]);

  useEffect(() => {
    if (!visible || !grid.current) return;
    const resize = new ResizeObserver(([entry]) => {
      const count = view === "timeGridDay" ? 1 : 7;
      setStack(Math.max(2, Math.min(7, Math.floor((entry.contentRect.width - 56) / (count * 61)))));
      setMonthCount(entry.contentRect.height < 490 ? 1 : 3);
      const container = grid.current;
      const card = container?.querySelector<HTMLElement>(".calendar-selected");
      if (!container || !card || container.scrollWidth <= container.clientWidth) return;
      const rect = card.getBoundingClientRect(), bounds = container.getBoundingClientRect();
      if (rect.left < bounds.left + (month ? 0 : 56) || rect.right > bounds.right) {
        container.scrollLeft += rect.left + rect.width / 2 - bounds.left - (bounds.width + (month ? 0 : 56)) / 2;
      }
    });
    resize.observe(grid.current);
    return () => resize.disconnect();
  }, [view, visible, selected, items, preview]);

  useEffect(() => {
    if (!visible || !focus || !api.current) return;
    const date = new Date(focus.ms);
    const calendar = api.current.getApi();
    if (focus.week) calendar.changeView("timeGridWeek", date);
    else if (date < calendar.view.activeStart || date >= calendar.view.activeEnd) calendar.gotoDate(date);
    const frame = requestAnimationFrame(() => {
      const time = localTime(focus.ms, zone);
      const hour = Number(time.time.slice(0, 2));
      calendar.scrollToTime({ hours: Math.max(0, hour - 2) });
      const column = grid.current?.querySelector<HTMLElement>('[data-calendar-date="' + time.date + '"]');
      column?.scrollIntoView({ block: "nearest", inline: "center" });
    });
    return () => cancelAnimationFrame(frame);
  }, [api, focus, zone]);

  useEffect(() => {
    if (!visible) return;
    function escape(event: KeyboardEvent) {
      if (event.key !== "Escape" || gesture.current !== "active") return;
      gesture.current = "cancelled";
      event.preventDefault();
      event.stopImmediatePropagation();
    }
    window.addEventListener("keydown", escape, true);
    return () => window.removeEventListener("keydown", escape, true);
  }, [visible]);

  async function move(info: EventDropInfo | EventResizeDoneInfo) {
    const item = info.oldEvent.extendedProps.item as CalendarItem | undefined;
    if (!item || busy || pending.current || gesture.current === "cancelled") {
      info.revert();
      return;
    }
    const times = "delta" in info
      ? shiftedTimes(item, info.delta, false, zone) : shiftedTimes(item, info.endDelta, true, zone);
    let slot: Slot;
    try {
      slot = readSlot(times);
    } catch (error) {
      info.revert();
      onAdjust(item, times, (error as Error).message);
      return;
    }
    if (visibleTimes(item).end == null) {
      info.revert();
      onAdjust(item, times, "Укажите длительность плана. Фактическое начало сохранится.");
      return;
    }
    pending.current = true;
    onMoving(item.key);
    try {
      await meetings.reschedule(item, slot);
      onNotice("");
    } catch (error) {
      info.revert();
      onNotice("Перенос отменён. " + String(error));
    } finally {
      await changed();
      pending.current = false;
      onMoving();
    }
  }

  function startGesture() {
    gesture.current = "active";
  }
  function endGesture() {
    if (gesture.current === "cancelled") {
      queueMicrotask(() => {
        onNotice("Перенос отменён. Время встречи не изменилось.");
        void changed();
      });
    } else gesture.current = null;
  }

  return <div className="calendar-grid" ref={grid} data-view={view}
    onFocus={e => {
      if (e.target.matches(".calendar-event:focus-visible")) showHint(e.target.getAttribute("aria-label") ?? "");
    }}
    onBlur={() => showHint("")}
    onScroll={event => event.currentTarget.style.setProperty("--calendar-left", event.currentTarget.scrollLeft + "px")}>
    <FullCalendar ref={api} plugins={plugins} locale={ru} timeZone={zone} firstDay={1} colorScheme="light"
      initialView={view} headerToolbar={false} height="100%" nowIndicator allDaySlot={false}
      scrollTime="08:45" scrollTimeReset={false} slotDuration="00:15" slotHeaderInterval="01:00"
      slotHeaderFormat={{ hour: "2-digit", minute: "2-digit", hour12: false }} slotMinHeight={15}
      dayMaxEvents={monthCount} eventMaxStack={stack} moreLinkText={n => "Ещё " + n} moreLinkContent={i => "Ещё " + i.num}
      moreLinkClass="calendar-more" moreLinkInnerClass="calendar-more-text" moreLinkHint={n => "Ещё " + n} slotEventOverlap={false}
      dayHeaderClass="calendar-day-head" dayHeaderInnerClass="calendar-date-label"
      dayHeaderContent={i => i.inPopover ? dayMonth.format(i.date) : <span data-calendar-date={localTime(i.date.getTime(), zone).date}>
        {weekday.format(i.date)}{!month && <b data-today={i.isToday}>{i.date.getDate()}</b>}
      </span>}
      dayCellTopContent={i => <span data-today={i.isToday}>{i.dayNumberText}</span>}
      dayCellTopClass="calendar-month-number" dayCellTopInnerClass="calendar-month-value"
      dayLaneClass={i => i.dow === 0 || i.dow === 6 ? "calendar-weekend" : ""}
      dayCellClass={i => i.dow === 0 || i.dow === 6 ? "calendar-weekend" : ""}
      slotHeaderClass="calendar-tick" slotHeaderInnerClass="calendar-tick-text"
      slotLaneClass={i => i.time && i.time.milliseconds % 1_800_000 ? "calendar-quarter" : i.isMinor ? "calendar-half" : "calendar-hour"}
      nowIndicatorLineClass="calendar-now" popoverClass="calendar-overflow" popoverCloseClass="calendar-overflow-close"
      nextDayThreshold="00:00" defaultTimedEventDuration="00:01" eventMinHeight={22}
      events={events} eventDisplay="block" eventInteractive editable eventDurationEditable={!month}
      eventAllow={(_, event) => gesture.current !== "cancelled" && !pending.current && !busy && !event?.extendedProps.preview}
      eventOrder="rank,start,-duration,title" eventOrderStrict eventContent={i => content(i, clock)} eventInnerClass="calendar-event-inner"
      eventClass={({ event }) => "calendar-event" + (event.id === selected ? " calendar-selected" : "")}
      eventDidMount={info => { info.el.dataset.key = info.event.id; }}
      eventClick={info => {
        info.el.closest(".calendar-overflow")?.querySelector<HTMLElement>(".calendar-overflow-close")?.click();
        if (!info.event.extendedProps.preview) onOpen(info.event.id);
      }}
      eventDragStart={startGesture} eventDragStop={endGesture} eventDrop={move}
      eventResizeStart={startGesture} eventResizeStop={endGesture} eventResize={move}
      selectable={!month} selectMinDistance={5} snapDuration="00:15"
      dateClick={i => onCreate(selectedTimes((i as typeof i & { civilStart: string }).civilStart, null, zone))}
      select={i => {
        api.current?.getApi().unselect();
        const { civilStart, civilEnd } = i as typeof i & { civilStart: string; civilEnd: string };
        onCreate(selectedTimes(civilStart, civilEnd, zone));
      }}
      datesSet={i => onRange({
        from: i.start.getTime(), to: i.end.getTime(), view: i.view.type as CalendarView,
        title: title(i.view.currentStart, i.view.currentEnd, i.view.type),
      })}/>
    {hint && <span className="calendar-hint">{hint}</span>}
  </div>;
}
