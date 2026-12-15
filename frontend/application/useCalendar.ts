import { useEffect, useState } from "react";
import type { CalendarDetail, CalendarItem, CardInput, Library, Preparation } from "../domain/meeting";
import { systemZone, type CalendarTimes } from "../domain/calendarTime";
import { meetings } from "../infrastructure/meetings";

export type CalendarChanges = {
  id: string; key?: string; revision?: number;
  changes: Partial<Omit<CardInput, "preparation">>; preparation: Partial<Preparation>;
  times?: CalendarTimes; originals?: string[];
};

export function useCalendar(visible: boolean, library: Library, key?: string) {
  const [zone, setZone] = useState(systemZone);
  const [now, setNow] = useState(Date.now);
  const [version, reload] = useState(0);
  const [range, setRange] = useState<{ from: number; to: number }>();
  const [page, setPage] = useState(0);
  const [items, setItems] = useState<CalendarItem[]>([]);
  const [undated, setUndated] = useState<CalendarItem[]>([]);
  const [detail, setDetail] = useState<CalendarDetail>();
  const [detailsError, setDetailsError] = useState("");
  const [rangeError, setRangeError] = useState("");
  const [undatedError, setUndatedError] = useState("");
  const limit = 50;

  function refresh() {
    reload(value => value + 1);
  }

  useEffect(() => {
    if (!visible) return;
    const tick = () => {
      setZone(systemZone());
      setNow(Date.now());
    };
    const focus = () => { tick(); refresh(); };
    tick();
    const timer = window.setInterval(tick, 30_000);
    window.addEventListener("focus", focus);
    return () => {
      clearInterval(timer);
      window.removeEventListener("focus", focus);
    };
  }, [visible]);

  const from = range?.from, to = range?.to;
  useEffect(() => {
    if (!visible || from == null || to == null) return;
    let current = true;
    setRangeError("");
    meetings.range(from, to).then(rows => {
      if (current) setItems(rows);
    }, error => {
      if (current) {
        setItems([]);
        setRangeError(String(error));
      }
    });
    return () => { current = false; };
  }, [visible, version, library, from, to, zone]);

  useEffect(() => {
    if (!visible) return;
    let current = true;
    setUndatedError("");
    meetings.undated(page * limit, limit + 1).then(rows => {
      if (!current) return;
      if (!rows.length && page) setPage(page - 1);
      else setUndated(rows);
    }, error => {
      if (current) {
        setUndated([]);
        setUndatedError(String(error));
      }
    });
    return () => { current = false; };
  }, [visible, version, library, page]);

  useEffect(() => {
    setDetail(undefined);
    setDetailsError("");
  }, [key, visible]);

  useEffect(() => {
    if (!visible || !key) return;
    let current = true;
    setDetailsError("");
    meetings.detail(key).then(value => {
      if (current && value.key === key) setDetail(value);
    }, error => {
      if (current) {
        setDetail(undefined);
        setDetailsError(String(error));
      }
    });
    return () => { current = false; };
  }, [visible, version, library, key, zone]);

  return {
    items, setRange, rangeError, zone, now, refresh, version,
    undated: undated.slice(0, limit), more: undated.length > limit, page, setPage, undatedError,
    detail: visible && detail?.key === key ? detail : undefined, detailsError, setDetail,
  };
}
