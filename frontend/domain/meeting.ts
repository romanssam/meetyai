import type { Selection, Source } from "./capture";

export type Context = { key: string; name: string; goal: string; text: string; sources: string[] };
export type Group = { key: string; name: string; collapsed: boolean };
export type Phase = "planned" | "chat" | "active" | "finished";
export type Placement = "timed" | "none" | "undated";
export type Color = "blue" | "lilac" | "mint" | "peach" | "rose";
export type Slot = { planStartMs: number; planEndMs: number; zone: string; startLocal: string; endLocal: string };
export type Timing = {
  phase: Phase; placement: Placement; revision: number; color: Color;
  planStartMs: number | null; planEndMs: number | null;
  startedMs: number | null; finishedMs: number | null; zone: string | null;
};
export type CalendarItem = Timing & { key: string; name: string };
export type Preparation = { goal: string; description: string; agenda: string; questions: string; links: string[] };
export type Ref = { key: string; expectedRevision: number };
export type Track = { session: string; track: "system" | "microphone" };
export type Summary = CalendarItem & {
  contextKey: string | null; contextName: string | null;
  groupKey: string | null; linkedKey: string | null; linkedName: string | null;
};
export type Library = {
  meetings: Summary[]; contexts: Context[]; sources: string[]; groups: Group[];
  cleanup: { pending: number; warnings: string[]; retryable: boolean };
};
export type CardInput = {
  name: string; groupKey: string | null; context: string | null; linkedKey: string | null;
  preparation: Preparation; callUrl: string | null; color: Color; confirmedValues: string[]; entries: Addition[];
};
export type CalendarInput = CardInput & {
  key: string | null; expectedRevision: number | null; requestId: string | null; slot: Slot | null;
};
export type NewMeeting = CardInput & { intent: "chat" | "start"; requestId: string; zone: string };

export function emptyCard(): CardInput {
  return {
    name: "", groupKey: null, context: null, linkedKey: null, color: "blue", callUrl: null,
    preparation: { goal: "", description: "", agenda: "", questions: "", links: [] },
    confirmedValues: [], entries: [],
  };
}

export function preparationValues(p: Preparation) {
  return [p.goal, p.description, p.agenda, p.questions, ...p.links];
}

export type Entry = {
  id: number;
  origin?: number | null;
  key: string;
  kind: "prepared" | "text" | "note";
  quote: string;
  timeMs: number | null;
  anchorSource: string | null;
};
export type Evidence = {
  id: number;
  fragmentId: number;
  meetingKey: string | null;
  meetingName: string | null;
  number: number;
  kind: string;
  title: string;
  quote: string;
  link: string | null;
  timeMs: number | null;
};
export type WorkStep = {
  id: number;
  kind: "tool" | "summary" | "event";
  server: string;
  tool: string;
  params: string;
  status: "running" | "completed" | "error" | "interrupted";
  durationMs: number | null;
  detail: string;
  evidenceIds: number[];
};
export type Message = {
  attempt?: {
    agent: string; fingerprint: string; model: string | null; effort: string | null; summary: string | null;
    tool: { serverKey: string; version: string; tool: string } | null; manual: boolean;
  } | null;
  id: number;
  role: "user" | "assistant";
  status: "completed" | "streaming" | "interrupted" | "error" | "restricted";
  error?: string | null;
  text: string;
  speechTimeMs?: number | null;
  speechEndMs?: number | null;
  speechSource?: Source | null;
  evidence: Evidence[];
  steps?: WorkStep[];
  hasDependencies?: boolean;
  origin?: number | null;
  excerpt?: string | null;
};
export type Meeting = Summary & {
  goal: string; entries: Entry[]; sources: string[]; messages: Message[];
  preparation: Preparation; callUrl: string | null;
};
export type CalendarDetail = Omit<Meeting, "messages"> & { related: Pick<Summary, "key" | "name" | "phase">[] };
export type StreamEvent =
  | { type: "delta" | "status" | "restricted"; text: string }
  | { type: "sources"; text: Evidence[] }
  | { type: "step"; text: WorkStep }
  | { type: "preview"; text: Pick<Evidence, "title" | "quote"> };
export type Ask = {
  tool?: { serverKey: string; version: string; name: string; arguments: Record<string, unknown>; confirmedIndependent?: boolean };
  confirmCliRetry?: boolean;
  key: string; text: string; retry?: number; speech?: Selection; attempt: string;
  continuation?: number | null; origin?: number | null; excerpt?: string | null; confirmedIndependent?: boolean;
};
export type PasteSource = { evidenceId: number; meetingName: string };
export type Addition = {
  kind: "note" | "text";
  key: string;
  text: string;
  anchorSource: string | null;
  timeMs: number | null;
  origin?: number | null;
  confirmedIndependent?: boolean;
};

export const originRequired = "Выберите источник вставки или подтвердите самостоятельный текст";

export function needsOriginChoice(cause: unknown, draft: Pick<Ask, "text" | "origin" | "excerpt" | "confirmedIndependent">) {
  return cause === originRequired && !!draft.text.trim() && !draft.confirmedIndependent
    && (draft.origin == null || !!draft.excerpt);
}

export function evidenceOrigin(source: Evidence, reader: string, fallback?: number | null) {
  return source.kind === "mcp" || source.kind === "prepared" || (source.meetingKey && source.meetingKey !== reader)
    ? source.id : fallback;
}

export function linkedOrigins(meeting?: Meeting) {
  const origins = new Map<number, string>();
  if (!meeting) return origins;
  for (const message of meeting.messages) {
    if (message.status === "restricted") continue;
    for (const item of message.evidence) {
      const id = evidenceOrigin(item, meeting.key);
      if (id) origins.set(id, "[" + item.number + "] " + item.quote.slice(0, 65));
    }
    if (message.origin && !origins.has(message.origin)) origins.set(message.origin, "Ответ · " + message.text.slice(0, 65));
  }
  for (const entry of meeting.entries) {
    if (entry.origin && !origins.has(entry.origin)) origins.set(entry.origin, entry.quote.slice(0, 65));
  }
  return origins;
}
