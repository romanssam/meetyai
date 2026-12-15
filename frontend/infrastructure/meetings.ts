import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  Addition, Ask, CalendarDetail, CalendarInput, CalendarItem, Context, Evidence, Library,
  Meeting, NewMeeting, PasteSource, Ref, Slot, StreamEvent, Track,
} from "../domain/meeting";

function reference({ key, revision }: CalendarItem): Ref {
  return { key, expectedRevision: revision };
}

export const meetings = {
  library: () => invoke<Library>("library"),
  create: (input: NewMeeting) => invoke<Meeting>("create_meeting", { input }),
  range: (from: number, to: number) => invoke<CalendarItem[]>("calendar_range", { from, to }),
  upcoming: () => invoke<CalendarItem[]>("upcoming"),
  unfinished: (offset: number, limit: number) => invoke<CalendarItem[]>("unfinished", { offset, limit }),
  undated: (offset: number, limit: number) => invoke<CalendarItem[]>("undated", { offset, limit }),
  detail: (key: string) => invoke<CalendarDetail>("calendar_detail", { key }),
  saveCalendar: (input: CalendarInput) => invoke<CalendarDetail>("save_calendar", { input }),
  reschedule: (item: CalendarItem, slot: Slot) => invoke<CalendarItem>("reschedule", { ...reference(item), slot }),
  unschedule: (item: CalendarItem) => invoke<CalendarItem>("unschedule", reference(item)),
  activate: (item: CalendarItem) => invoke<Meeting>("activate", {
    ...reference(item), zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  }),
  finish: (item: CalendarItem) => invoke<CalendarItem>("finish", reference(item)),
  link: (item: CalendarItem, index: number | null) => invoke<void>("open_meeting_link", { ...reference(item), index }),
  tracks: (key: string) => invoke<Track[]>("transcript_tracks", { key }),
  transcript: (key: string, session: string, track: Track["track"], offset: number, version?: string) =>
    invoke<{ text: string; next: number | null; version: string }>("read_transcript", { key, session, track, offset, version }),
  context: (context: Context, confirmedValues: string[]) => invoke<void>("save_context", { ...context, confirmedValues }),
  group: (key: string | null, name: string, collapsed: boolean, confirmedValues: string[] = []) =>
    invoke<Library>("save_group", { key, name, collapsed, confirmedValues }),
  removeGroup: (key: string) => invoke<Library>("delete_group", { key }),
  move: (key: string, groupKey: string | null) => invoke<Library>("move_meeting", { key, groupKey }),
  unlink: (key: string) => invoke<Meeting>("unlink_meeting", { key }),
  remove: (item: CalendarItem) => invoke<Library>("delete_meeting", {
    ...reference(item), phase: item.phase, intent: item.phase === "planned" ? "plan" : "chat",
  }),
  retryCleanup: () => invoke<Library>("retry_cleanup"),
  checkPaste: (text: string, key?: string, editing?: string) => invoke<PasteSource | null>("check_paste", { text, key, editing }),
  open: (key: string) => invoke<Meeting>("open_meeting", { key }),
  save: (key: string, entry?: Addition, source?: string) => invoke<Meeting>("save_meeting", { key, entry, source }),
  evidence: (key: string, id: number, external = false) => invoke<Evidence>("open_evidence", { key, id, external }),
  ask: (input: Ask, receive: (event: StreamEvent) => void) =>
    invoke<Meeting>("ask", { input, onEvent: new Channel<StreamEvent>(receive) }),
  cancel: (key: string, attempt: string) => invoke<void>("cancel_answer", { key, attempt }),
};
