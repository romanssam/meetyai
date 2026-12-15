import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Selection } from "../domain/capture";
import type { Ask, Evidence, Meeting, Message, StreamEvent, WorkStep } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { linkedOrigins, needsOriginChoice } from "../domain/meeting";
import { AnswerStream } from "./AnswerStream";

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
  stream: AnswerStream;
  frame?: number;
  cancelled?: boolean;
  restricted?: boolean;
};

type Draft = Pick<Ask, "text" | "origin" | "excerpt" | "confirmedIndependent" | "continuation">;
type Tail = { key: string; linkedKey: string | null; message: Message; stream: AnswerStream; text: string };

function reducedMotion() {
  return matchMedia("(prefers-reduced-motion: reduce)").matches;
}

export function useConversation(meeting: Meeting | undefined, update: (next: Meeting) => void) {
  const [running, setRunning] = useState<Pending | null>(null);
  const [tail, setTail] = useState<Tail>();
  const [failure, setFailure] = useState<{ key: string; error: string; unconfirmed?: Draft }>();
  const [inputs, setInputs] = useState(() => new Map<string, Draft>());
  const active = useRef<Request | null>(null);
  const visibleRoom = useRef(meeting);
  useLayoutEffect(() => { visibleRoom.current = meeting; }, [meeting]);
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
  const reveal = !running && tail && tail.key === key && tail.message === previous
    && previous.status === "completed" && previous.text === tail.stream.text
    ? { id: previous.id, text: tail.text } : undefined;
  useLayoutEffect(() => {
    if (!tail) return;
    if (!reveal) return setTail(undefined);
    const frame = requestAnimationFrame(() => {
      const text = tail.stream.advance(performance.now(), reducedMotion());
      setTail(text === tail.message.text ? undefined : { ...tail, text });
    });
    return () => cancelAnimationFrame(frame);
  }, [tail, reveal?.id]);
  useLayoutEffect(() => () => {
    if (active.current?.frame != null) cancelAnimationFrame(active.current.frame);
    active.current = null;
  }, []);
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
    setTail(current => current && (current.key === owner || (deleted && current.linkedKey === owner)) ? undefined : current);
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
      request.stream = new AnswerStream();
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
    if (!event.text) return;
    const stream = request.stream;
    stream.append(event.text, performance.now());
    if (request.frame != null) return;
    function paint() {
      request.frame = undefined;
      if (active.current !== request || request.cancelled || request.restricted) return;
      const answer = stream.advance(performance.now(), reducedMotion());
      apply(current => current.answer === answer ? current : { ...current, answer });
      if (answer !== stream.text) request.frame = requestAnimationFrame(paint);
    }
    if (reducedMotion()) paint();
    else request.frame = requestAnimationFrame(paint);
  }

  async function send(speech?: Selection, retry?: number, tool?: Ask["tool"], confirmCliRetry?: boolean) {
    const text = retry ? "" : (speech?.text ?? draft.text).trim();
    if (!meeting || !key || active.current || (!text && !retry && !draft.excerpt)) return;
    const typed = !speech && !retry;
    if (typed && staleContinuation) return;
    const request: Request = { key, attempt: crypto.randomUUID(), linkedKey: meeting.linkedKey, stream: new AnswerStream() };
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
      const current = visibleRoom.current;
      const outOfDate = current?.key === key && current.revision > result.revision;
      const room = request.restricted || outOfDate ? await meetings.open(key) : result;
      if (active.current !== request) return;
      const message = room.messages.at(-1);
      const { stream } = request;
      if (message?.role === "assistant" && message.status === "completed" && message.text === stream.text
        && stream.visible !== stream.text && !request.cancelled && !request.restricted && !reducedMotion()) {
        setTail({ key, linkedKey: request.linkedKey, message, stream, text: stream.visible });
      }
      update(room);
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
    const answer = request.stream.finish();
    setRunning(current => current && { ...current, answer, cancelling: true, status: "Отменяем…" });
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
    messages, pending, reveal, blocked: !!running && !pending, error: failure && failure.key === key ? failure.error : "",
    needsConfirmation: !pending && failure?.key === key && failure?.unconfirmed === draft,
    dismissError: () => setFailure(undefined),
    draft, change, origins, available, continuation, suggestion, staleContinuation, send, cancel, forget,
    access: [meeting?.linkedKey, ...origins.keys(), !!pending?.restricted].join(","),
  };
}

export type Conversation = ReturnType<typeof useConversation>;
