import type { Selection, Source } from "./capture";

export type Context = { key: string; name: string; goal: string; text: string; sources: string[] };
export type Group = { key: string; name: string; collapsed: boolean };
export type Summary = {
  key: string; name: string; contextKey: string | null; contextName: string | null;
  groupKey: string | null; linkedKey: string | null; linkedName: string | null;
};
export type Library = {
  meetings: Summary[]; contexts: Context[]; sources: string[]; groups: Group[];
  cleanup: { pending: number; warnings: string[]; retryable: boolean };
};
export type NewMeeting = {
  name: string; context: string | null; groupKey: string | null; confirmedValues: string[];
} & ({ text: string; linkedKey: null } | { text: null; linkedKey: string });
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
export type Meeting = Summary & { goal: string; entries: Entry[]; sources: string[]; messages: Message[] };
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
