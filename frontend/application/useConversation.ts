import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Selection } from "../domain/capture";
import type { Ask, Evidence, Meeting, Message, StreamEvent, WorkStep } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { linkedOrigins, needsOriginChoice } from "../domain/meeting";

type Pending = {
  key: string;
  question: Message;
  answer: string;
  status: string;
  preview?: Pick<Evidence, "title" | "quote">;
  evidence: Evidence[];
  steps: WorkStep[];
  offset: number;
  cancelling?: boolean;
  restricted?: boolean;
};

type Request = {
  attempt: string;
  key: string;
  linkedKey: string | null;
  text: string;
  frame?: number;
  cancelled?: boolean;
  restricted?: boolean;
};

type Draft = Pick<Ask, "text" | "origin" | "excerpt" | "confirmedIndependent" | "continuation">;

export function useConversation(meeting: Meeting | undefined, update: (next: Meeting) => void) {
  const [running, setRunning] = useState<Pending | null>(null);
  const [failure, setFailure] = useState<{ key: string; error: string; unconfirmed?: Draft }>();
  const [inputs, setInputs] = useState(() => new Map<string, Draft>());
  const active = useRef<Request | null>(null);
  const key = meeting?.key;
  const origins = useMemo(() => linkedOrigins(meeting), [meeting]);
  function available(id: number) {
    return origins.has(id) || Boolean(meeting?.messages.some(message =>
      message.status === "completed" && message.steps?.some(step => step.evidenceIds.includes(id))));
  }
  const currentDraft = (key && inputs.get(key)) || { text: "" };
  const draft = currentDraft.origin && !available(currentDraft.origin)
    ? { ...currentDraft, origin: null, excerpt: null } : currentDraft;
  const pending = running?.key === key ? running : null;
  const previous = meeting?.messages.at(-1);
  const suggestion = !pending && previous?.role === "assistant" && previous.hasDependencies && previous.status === "completed"
    ? previous.id : null;
  const continuation = draft.continuation === undefined ? suggestion : draft.continuation;
  const staleContinuation = continuation !== null && continuation !== suggestion;
  function change(value: Draft) {
    if (!key) return;
    const next = value.continuation && !value.text.trim() ? { ...value, continuation: undefined } : value;
    setInputs(current => new Map(current).set(key, next));
  }
  useLayoutEffect(() => {
    if (suggestion && draft.continuation === undefined && draft.text.trim()) {
      change({ ...draft, continuation: suggestion });
    } else if (draft !== currentDraft) change(draft);
  }, [draft, currentDraft, suggestion]);

  function release(request: Request) {
    if (active.current !== request) return;
    if (request.frame != null) cancelAnimationFrame(request.frame);
    active.current = null;
    setRunning(null);
  }

  function forget(owner: string, deleted = false) {
    const request = active.current;
    if (request && (request.key === owner || (deleted && request.linkedKey === owner))) release(request);
    if (deleted) setInputs(current => {
      const next = new Map(current);
      next.delete(owner);
      return next;
    });
    setFailure(previous => previous?.key === owner ? undefined : previous);
  }

  function receive(request: Request, event: StreamEvent) {
    if (active.current !== request || request.restricted) return;
    const apply = (fn: (pending: Pending) => Pending) => setRunning(current => current && fn(current));
    if (event.type === "restricted") {
      request.restricted = true;
      request.text = "";
      if (request.frame != null) cancelAnimationFrame(request.frame);
      apply(current => ({ ...current, restricted: true, answer: "", preview: undefined, steps: [], evidence: [] }));
      return;
    }
    if (request.cancelled) return;
    if (event.type === "preview") return apply(current => ({ ...current, preview: event.text }));
    if (event.type === "sources") return apply(current => ({ ...current, evidence: event.text }));
    if (event.type === "status") return apply(current => ({ ...current, status: event.text }));
    if (event.type === "step") return apply(current => {
      const step = event.text;
      const index = current.steps.findIndex(item => item.id === step.id);
      const steps = [...current.steps];
      steps[index < 0 ? steps.length : index] = step;
      return { ...current, steps };
    });
    const first = !request.text;
    request.text += event.text;
    if (first || matchMedia("(prefers-reduced-motion: reduce)").matches) {
      const answer = request.text;
      apply(current => ({ ...current, answer }));
      return;
    }
    if (request.frame != null) return;
    let visible = request.text.length - event.text.length;
    function paint() {
      request.frame = undefined;
      if (active.current !== request || request.cancelled || request.restricted) return;
      const rest = request.text.length - visible;
      visible += Math.min(rest, Math.max(12, Math.ceil(rest / 4), rest - 320));
      if (/[\uD800-\uDBFF]/.test(request.text[visible - 1])) visible++;
      const answer = request.text.slice(0, visible);
      apply(current => ({ ...current, answer }));
      if (visible < request.text.length) request.frame = requestAnimationFrame(paint);
    }
    request.frame = requestAnimationFrame(paint);
  }

  async function send(speech?: Selection, retry?: number, tool?: Ask["tool"], confirmCliRetry?: boolean) {
    const text = retry ? "" : (speech?.text ?? draft.text).trim();
    if (!meeting || !key || active.current || (!text && !retry && !draft.excerpt)) return;
    const typed = !speech && !retry;
    if (typed && staleContinuation) return;
    const request: Request = { key, attempt: crypto.randomUUID(), linkedKey: meeting.linkedKey, text: "" };
    active.current = request;
    const question: Message = {
      id: -1, role: "user", text, evidence: [], status: "completed",
      speechTimeMs: speech?.startMs, speechEndMs: speech?.endMs, speechSource: speech?.source,
      excerpt: typed ? draft.excerpt : null, origin: typed ? draft.origin : null,
    };
    const offset = meeting.messages.length - (retry ? 1 : 0);
    setRunning({ key, question, answer: "", status: "Готовим ответ", steps: [], evidence: [], offset });
    if (typed) change({ text: "" });
    setFailure(undefined);
    try {
      const result = await meetings.ask({
        key, text, retry, speech, tool, confirmCliRetry, attempt: request.attempt, continuation: typed ? continuation : null,
        origin: question.origin, excerpt: question.excerpt, confirmedIndependent: typed && draft.confirmedIndependent,
      }, event => receive(request, event));
      if (active.current !== request) return;
      const room = request.restricted ? await meetings.open(key) : result;
      if (active.current === request) update(room);
    } catch (cause) {
      if (active.current !== request) return;
      const unconfirmed = typed && !tool && needsOriginChoice(cause, draft) ? draft : undefined;
      setFailure({ key, error: String(cause), unconfirmed });
      if (typed) setInputs(current => {
        const next = current.get(key);
        return next?.text || next?.excerpt ? current : new Map(current).set(key, draft);
      });
      try {
        const room = await meetings.open(key);
        if (active.current === request) update(room);
      } catch {
        if (active.current === request) update({ ...meeting, messages: [], entries: [] });
      }
    } finally {
      release(request);
    }
  }

  async function cancel() {
    const request = active.current;
    if (!request || key !== request.key || request.cancelled || request.restricted) return;
    request.cancelled = true;
    if (request.frame != null) cancelAnimationFrame(request.frame);
    setRunning(current => current && { ...current, answer: request.text, cancelling: true, status: "Отменяем…" });
    try {
      await meetings.cancel(key, request.attempt);
    } catch (cause) {
      if (active.current !== request) return;
      setFailure({ key, error: String(cause) });
      request.cancelled = false;
      request.frame = undefined;
      setRunning(current => current && { ...current, cancelling: false });
    }
  }

  useLayoutEffect(() => {
    const request = active.current;
    if (!request || !pending || pending.restricted) return;
    const answer = meeting?.messages.slice(pending.offset).find(message => message.role === "assistant");
    if (answer?.status !== "restricted") return;
    receive(request, { type: "restricted", text: "" });
    void meetings.cancel(request.key, request.attempt).catch(cause => {
      if (active.current === request) setFailure({ key: request.key, error: String(cause) });
    });
  }, [meeting, pending?.offset, pending?.restricted]);
  const messages = meeting?.messages.slice(0, pending?.offset) ?? [];
  if (pending && !pending.restricted) {
    if (pending.question.text || pending.question.excerpt) messages.push(pending.question);
    messages.push({ id: -2, role: "assistant", text: pending.answer, status: "streaming", evidence: pending.evidence, steps: pending.steps });
  }
  return {
    messages, pending, blocked: !!running && !pending, error: failure && failure.key === key ? failure.error : "",
    needsConfirmation: !pending && failure?.key === key && failure?.unconfirmed === draft,
    dismissError: () => setFailure(undefined),
    draft, change, origins, available, continuation, suggestion, staleContinuation, send, cancel, forget,
    access: [meeting?.linkedKey, ...origins.keys(), !!pending?.restricted].join(","),
  };
}

export type Conversation = ReturnType<typeof useConversation>;
