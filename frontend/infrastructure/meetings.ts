import { Channel, invoke } from "@tauri-apps/api/core";
import type { Addition, Ask, Context, Evidence, Library, Meeting, NewMeeting, PasteSource, StreamEvent } from "../domain/meeting";

export const meetings = {
  library: () => invoke<Library>("library"),
  create: (data: NewMeeting) => invoke<Meeting>("create_meeting", data),
  context: (context: Context, confirmedValues: string[]) => invoke<void>("save_context", { ...context, confirmedValues }),
  group: (key: string | null, name: string, collapsed: boolean, confirmedValues: string[] = []) =>
    invoke<Library>("save_group", { key, name, collapsed, confirmedValues }),
  removeGroup: (key: string) => invoke<Library>("delete_group", { key }),
  move: (key: string, groupKey: string | null) => invoke<Library>("move_meeting", { key, groupKey }),
  unlink: (key: string) => invoke<Meeting>("unlink_meeting", { key }),
  remove: (key: string) => invoke<Library>("delete_meeting", { key }),
  retryCleanup: () => invoke<Library>("retry_cleanup"),
  checkPaste: (text: string, key?: string) => invoke<PasteSource | null>("check_paste", { text, key }),
  open: (key: string) => invoke<Meeting>("open_meeting", { key }),
  save: (key: string, entry?: Addition, source?: string) => invoke<Meeting>("save_meeting", { key, entry, source }),
  evidence: (key: string, id: number, external = false) => invoke<Evidence>("open_evidence", { key, id, external }),
  ask: (input: Ask, receive: (event: StreamEvent) => void) =>
    invoke<Meeting>("ask", { input, onEvent: new Channel<StreamEvent>(receive) }),
  cancel: (key: string, attempt: string) => invoke<void>("cancel_answer", { key, attempt }),
};
