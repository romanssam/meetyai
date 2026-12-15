import { expect, test } from "@playwright/test";
import {
  changeStart, possibleOffsets, readSlot, selectedTimes, shiftedTimes, timesFor, visibleTimes, zoneCaption,
} from "../domain/calendarTime";
import type { Timing } from "../domain/meeting";

const local = "Asia/Yekaterinburg";
const berlin = "Europe/Berlin";
const planned: Timing = {
  phase: "planned", placement: "timed", revision: 1, color: "blue", zone: local,
  planStartMs: Date.parse("2026-03-28T00:30+01:00"), planEndMs: Date.parse("2026-03-28T04:30+01:00"),
  startedMs: null, finishedMs: null,
};

test("дата месяца задаёт местное время, точность выделения сохраняется и за полночь", () => {
  expect(readSlot(selectedTimes("2026-12-31", null, local))).toMatchObject({
    planStartMs: Date.parse("2026-12-31T04:00Z"), planEndMs: Date.parse("2026-12-31T05:00Z"),
  });
  const times = selectedTimes("2026-12-31T23:32", "2027-01-01T00:00", local);
  expect(readSlot(times)).toMatchObject({
    startLocal: "2026-12-31T23:32:00+05:00", endLocal: "2027-01-01T00:00:00+05:00",
  });
  expect(() => readSlot({ ...times, end: times.start })).toThrow("позже");
  expect(() => readSlot({ ...times, end: { ...times.start, time: "22:00" } })).toThrow("позже");
  expect(() => readSlot({ ...times, start: { ...times.start, date: "" } })).toThrow("дату");
  expect(() => readSlot({ ...times, zone: "Mars/Olympus" })).toThrow("часовой пояс");
});

test("пропущенный час отклоняется, повторный требует явного выбора и сохраняет смещения", () => {
  const spring = selectedTimes("2026-03-29T02:30", null, berlin);
  expect(() => readSlot(spring)).toThrow("перевода часов");
  const autumn = selectedTimes("2026-10-25T02:40", "2026-10-25T02:10", berlin);
  expect(possibleOffsets(autumn.start, berlin)).toEqual(["+02:00", "+01:00"]);
  expect(() => readSlot(autumn)).toThrow("смещение");
  autumn.start.offset = "+02:00";
  autumn.end.offset = "+01:00";
  const slot = readSlot(autumn);
  expect(slot.planEndMs - slot.planStartMs).toBe(30 * 60_000);
  expect(readSlot(timesFor(slot.planStartMs, slot.planEndMs, berlin))).toEqual(slot);
});

test("перенос сохраняет местное начало и реальную длительность, растягивание меняет только конец", () => {
  const delta = { days: 1, milliseconds: 0 };
  const moved = readSlot(shiftedTimes(planned, delta, false, berlin));
  expect(moved.startLocal).toBe("2026-03-29T00:30:00+01:00");
  expect(moved.endLocal).toBe("2026-03-29T05:30:00+02:00");
  expect(moved.planEndMs - moved.planStartMs).toBe(4 * 3_600_000);
  expect(readSlot(shiftedTimes(planned, delta, true, berlin))).toMatchObject({
    planStartMs: planned.planStartMs, endLocal: "2026-03-29T04:30:00+02:00",
  });
  expect(() => readSlot(shiftedTimes(planned, { ...delta, milliseconds: 2 * 3_600_000 }, false, berlin))).toThrow("перевода часов");
  expect(readSlot(shiftedTimes(planned, { days: -1, milliseconds: 900_000 }, false, berlin)).startLocal)
    .toBe("2026-03-27T00:45:00+01:00");
});

test("перенос на повторяющийся час сохраняет длительность при любом смещении", () => {
  const event = { ...planned, planStartMs: Date.parse("2026-10-24T02:30+02:00"), planEndMs: Date.parse("2026-10-24T03:30+02:00") };
  const moved = shiftedTimes(event, { days: 1, milliseconds: 0 }, false, berlin);
  expect(() => readSlot(moved)).toThrow("смещение");
  for (const offset of ["+02:00", "+01:00"]) {
    const slot = readSlot(changeStart(moved, { ...moved.start, offset }));
    expect(slot.planEndMs - slot.planStartMs).toBe(3_600_000);
    expect(slot.endLocal).toBe(offset === "+02:00" ? "2026-10-25T02:30:00+01:00" : "2026-10-25T03:30:00+01:00");
  }
});

test("план имеет приоритет перед фактом, старт без плана остаётся точкой", () => {
  const active = { ...planned, startedMs: 1234 };
  expect(visibleTimes(active)).toEqual({ start: planned.planStartMs, end: planned.planEndMs });
  expect(visibleTimes({ ...active, planStartMs: null, planEndMs: null })).toEqual({ start: 1234, end: null });
});

test("смена часового пояса сохраняет моменты и миллисекунды", () => {
  const start = Date.parse("2026-12-15T23:59:59.789Z");
  const end = start + 10_325;
  for (const zone of [berlin, local, "UTC"]) {
    expect(readSlot(timesFor(start, end, zone))).toMatchObject({ planStartMs: start, planEndMs: end });
  }
  expect(zoneCaption(local, start)).toContain("UTC+5");
});
