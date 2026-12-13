import { expect, test } from "@playwright/test";
import { CaptureConnection } from "../application/CaptureConnection";
import type { CaptureGateway } from "../application/CaptureGateway";
import {
  availableConfiguration, captureRequest, emptySession, initialConfiguration, updateSession,
  type CaptureEvent, type CaptureSession, type SessionAction,
} from "../domain/capture";

const starting = updateSession(emptySession, { type: "begin" });
const firstLine = { type: "line", source: "system", id: 1, text: "один", finalText: false } as const;
const sessionEnded = { type: "status", state: "stopped", message: "" } as const;
const request = { output: "out", microphone: null, lookback: 20, model: "" } as const;

test("микрофон включается только с выбранным входом, пропавший выход не заменяется", () => {
  const chosen = { ...initialConfiguration, output: "out", input: "mic", model: " T-one " };
  expect(captureRequest(chosen)).toEqual({ ...request, model: "T-one" });
  expect(captureRequest({ ...chosen, microphoneEnabled: true })?.microphone).toBe("mic");
  expect(captureRequest({ ...chosen, microphoneEnabled: true, input: "" })).toBeNull();
  const refreshed = availableConfiguration(chosen, { outputs: [{ id: "other", name: "Другие" }], inputs: [] });
  expect(refreshed).toMatchObject({ output: "", input: "" });
  expect(captureRequest(refreshed)).toBeNull();
});

test("источник и номер определяют строку, исправленный текст сохраняет её место", () => {
  const actions: CaptureEvent[] = [
    firstLine,
    { ...firstLine, source: "microphone", text: "раз" },
    { ...firstLine, text: "одна фраза", finalText: true },
    { ...firstLine, text: "поздняя правка" },
    { ...firstLine, id: 2, text: "  " },
  ];
  const session = actions.reduce(updateSession, starting);
  expect(session.lines.map(line => [line.source, line.text])).toEqual([["system", "одна фраза"], ["microphone", "раз"]]);
});

test("выделение не меняет ленту, повторный результат для источника не дублируется", () => {
  const clip = { type: "selection", id: 1, source: "system", startMs: 0, endMs: 550, text: "один" } as const;
  const actions: CaptureEvent[] = [firstLine, clip, clip, { ...clip, source: "microphone" }];
  const session = actions.reduce(updateSession, starting);
  expect(session.lines).toHaveLength(1);
  expect(session.selections.map(clip => clip.source)).toEqual(["microphone", "system"]);
});

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>(done => { resolve = done; });
  return { promise, resolve };
}

function connectionFor(commands: Pick<CaptureGateway, "start" | "stop">) {
  let session: CaptureSession = emptySession;
  const dispatch = (event: SessionAction) => { session = updateSession(session, event); };
  const connection = new CaptureConnection({ devices: async () => ({ outputs: [], inputs: [] }), ...commands }, dispatch);
  return { connection, read: () => session };
}

test("быстрая остановка ждёт регистрации захвата, прошлый канал не меняет новый сеанс", async () => {
  const ready = deferred();
  const calls: string[] = [];
  const listeners: Array<(event: CaptureEvent) => void> = [];
  const { connection, read } = connectionFor({
    start: async (_, receive) => { listeners.push(receive); calls.push("start"); await ready.promise; },
    stop: async () => { calls.push("stop"); listeners[0](sessionEnded); },
  });
  const started = connection.start(request);
  const stopped = connection.stop();
  await Promise.resolve();
  listeners[0](firstLine);
  expect(calls).toEqual(["start"]);
  expect(read()).toMatchObject({ phase: "stopping", lines: [] });
  ready.resolve();
  await Promise.all([started, stopped]);
  expect(calls).toEqual(["start", "stop"]);
  expect(read().phase).toBe("stopped");
  await connection.start(request);
  listeners[0](firstLine);
  listeners[0]({ type: "status", state: "error", message: "Старый сеанс" });
  expect(read()).toMatchObject({ phase: "starting", lines: [] });
  listeners[1](firstLine);
  expect(read().lines).toHaveLength(1);
});

test("после ошибки остановки можно повторить команду без потери открытого интервала", async () => {
  let attempts = 0;
  let emit!: (event: CaptureEvent) => void;
  const { connection, read } = connectionFor({
    start: async (_, receive) => {
      emit = receive;
      receive({ type: "status", state: "running", message: "" });
      receive({ type: "manual", open: true, atMs: 750 });
      receive(firstLine);
    },
    stop: async () => {
      if (++attempts === 1) throw Error("не удалось");
      emit(sessionEnded);
    },
  });
  await connection.start(request);
  await connection.stop();
  expect(read()).toMatchObject({ phase: "running", manualStart: 750 });
  expect(read().notice).toContain("Не удалось остановить захват");
  await connection.stop();
  expect(read()).toMatchObject({ phase: "stopped", manualStart: null, notice: "" });
  expect(read().lines).toHaveLength(1);
});

test("сообщение конца сеанса не разрешает новый захват до завершения команды остановки", async () => {
  const joined = deferred();
  const listeners: Array<(event: CaptureEvent) => void> = [];
  const { connection, read } = connectionFor({
    start: async (_, receive) => { listeners.push(receive); },
    stop: () => joined.promise,
  });
  await connection.start(request);
  const stopped = connection.stop();
  await Promise.resolve();
  listeners[0]({ type: "status", state: "error", message: "Микрофон отключён" });
  await connection.start(request);
  expect(listeners).toHaveLength(1);
  expect(read().phase).toBe("stopping");
  joined.resolve();
  await stopped;
  expect(read()).toMatchObject({ phase: "error", message: "Микрофон отключён" });
  await connection.start(request);
  expect(listeners).toHaveLength(2);
});

test("подтверждение команды остановки не отбрасывает готовые фрагменты того же канала", async () => {
  let emit!: (event: CaptureEvent) => void;
  const acknowledged = deferred();
  const { connection, read } = connectionFor({
    start: async (_, receive) => { emit = receive; receive(firstLine); },
    stop: () => acknowledged.promise,
  });
  await connection.start(request);
  const stopped = connection.stop();
  acknowledged.resolve();
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(read().phase).toBe("stopping");
  emit({ ...firstLine, id: 2, text: "поздние слова" });
  emit({ type: "selection", id: 1, source: "system", startMs: 100, endMs: 900, text: "готовый фрагмент" });
  emit({ type: "notice", message: "Нет речи микрофона в выделении" });
  emit(sessionEnded);
  await stopped;
  expect(read().phase).toBe("stopped");
  expect(read().lines).toHaveLength(1);
  expect(read().selections.map(clip => clip.text)).toEqual(["готовый фрагмент"]);
  expect(read().notice).toBe("Нет речи микрофона в выделении");
});

test("запоздалая остановка относится к исходной попытке захвата", async () => {
  const first = deferred();
  const attempts: string[] = [];
  const stops: string[] = [];
  const { connection } = connectionFor({
    start: async (_config, _receive, attempt) => {
      attempts.push(attempt);
      if (attempts.length === 1) await first.promise;
    },
    stop: async attempt => { stops.push(attempt); },
  });
  const pending = connection.start({ ...request, meetingKey: "a" });
  await Promise.resolve();
  connection.disconnect();
  await connection.start({ ...request, meetingKey: "b" });
  first.resolve();
  await pending;
  expect(attempts[0]).not.toEqual(attempts[1]);
  expect(stops).toEqual([attempts[0]]);
  expect(connection.active).toBe(true);
});
