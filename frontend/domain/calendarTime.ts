import { Temporal } from "temporal-polyfill";
import type { Slot, Timing } from "./meeting";

export type LocalTime = { date: string; time: string; offset?: string; remainder?: number };
export type CalendarTimes = { start: LocalTime; end: LocalTime; zone: string; moveDurationMs?: number };

export function systemZone() {
  return Intl.DateTimeFormat().resolvedOptions().timeZone;
}

function zoned(ms: number, zone: string) {
  return Temporal.Instant.fromEpochMilliseconds(ms).toZonedDateTimeISO(zone);
}

function fields(date: Temporal.PlainDateTime): LocalTime {
  return {
    date: date.toPlainDate().toString(),
    time: date.toPlainTime().toString({ smallestUnit: "minute" }),
    remainder: date.second * 1000 + date.millisecond,
  };
}

export function localTime(ms: number, zone: string): LocalTime {
  const date = zoned(ms, zone);
  return { ...fields(date.toPlainDateTime()), offset: date.offset };
}

export function timesFor(start: number, end: number, zone: string): CalendarTimes {
  return { start: localTime(start, zone), end: localTime(end, zone), zone };
}

export function selectedTimes(start: string, end: string | null, zone: string): CalendarTimes {
  const date = Temporal.PlainDateTime.from(start.length === 10 ? start + "T09:00" : start.slice(0, 16));
  return { start: fields(date), end: fields(end ? Temporal.PlainDateTime.from(end.slice(0, 16)) : date.add({ hours: 1 })), zone };
}

export function visibleTimes(item: Timing) {
  return {
    start: item.planStartMs ?? item.startedMs,
    end: item.planEndMs ?? item.finishedMs,
  };
}

function localOptions(input: LocalTime, zone: string) {
  if (!input.date || !input.time) throw new Error("Укажите дату и время.");
  const moment = Temporal.PlainDateTime.from(input.date + "T" + input.time)
    .add({ milliseconds: input.remainder ?? 0 });
  const early = moment.toZonedDateTime(zone, { disambiguation: "earlier" });
  const late = moment.toZonedDateTime(zone, { disambiguation: "later" });
  if (!early.toPlainDateTime().equals(moment)) {
    throw new Error("Такого местного времени нет из-за перевода часов. Измените время.");
  }
  return early.equals(late) ? [early] : [early, late];
}

export function possibleOffsets(value: LocalTime, zone: string) {
  try {
    return localOptions(value, zone).map(option => option.offset);
  } catch {
    return [];
  }
}

function resolveTime(input: LocalTime, zone: string) {
  const options = localOptions(input, zone);
  if (options.length === 1) return options[0];
  const match = options.find(option => option.offset === input.offset);
  if (!match) throw new Error("Время повторяется при переводе часов. Выберите смещение UTC.");
  return match;
}

export function readSlot(times: CalendarTimes): Slot {
  try {
    const start = resolveTime(times.start, times.zone);
    const end = resolveTime(times.end, times.zone);
    if (end.epochMilliseconds <= start.epochMilliseconds) {
      throw new Error("Конец встречи должен быть позже начала. Проверьте обе даты.");
    }
    return {
      planStartMs: start.epochMilliseconds, planEndMs: end.epochMilliseconds, zone: times.zone,
      startLocal: start.toString({ timeZoneName: "never" }),
      endLocal: end.toString({ timeZoneName: "never" }),
    };
  } catch (error) {
    if (error instanceof RangeError) throw new Error("Проверьте дату, время и часовой пояс.");
    throw error;
  }
}

export function shiftedTimes(item: Timing, delta: { days: number; milliseconds: number }, resize: boolean, zone: string) {
  const { start, end } = visibleTimes(item);
  if (start == null) throw new Error("У встречи нет даты.");
  const shifted = (ms: number) => fields(zoned(ms, zone).toPlainDateTime()
    .add({ days: delta.days }).add({ milliseconds: delta.milliseconds }));
  const finish = end ?? start + 3_600_000;
  if (resize) return { start: localTime(start, zone), end: shifted(finish), zone };
  return changeStart({ start: shifted(start), end: shifted(finish), zone, moveDurationMs: finish - start });
}

export function changeStart(times: CalendarTimes, start = times.start): CalendarTimes {
  const { zone, moveDurationMs } = times;
  if (moveDurationMs == null) return { ...times, start };
  const offsets = possibleOffsets(start, zone);
  if (!offsets.length || (offsets.length > 1 && !offsets.includes(start.offset ?? ""))) return { ...times, start };
  const ms = resolveTime(start, zone).epochMilliseconds;
  return { ...times, start, end: localTime(ms + moveDurationMs, zone) };
}

export function zoneCaption(zone: string, ms: number) {
  const offset = zoned(ms, zone).offset.replace(/:00$/, "").replace(/^([+-])0/, "$1");
  const place = new Intl.DateTimeFormat("ru", { timeZone: zone, timeZoneName: "longGeneric" })
    .formatToParts(ms).find(part => part.type === "timeZoneName")?.value;
  const label = place?.match(/\(([^)]+)\)/)?.[1] ?? place?.split(",")[0] ?? zone;
  return zone === "UTC" ? "UTC" : label + " · UTC" + offset;
}
