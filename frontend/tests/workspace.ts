import type { Page } from "@playwright/test";
import type { createAgent } from "@ui-sdk/react/agent";
import type { Addition, Ask, CalendarInput, Library, Meeting, NewMeeting, Slot, StreamEvent } from "../domain/meeting";
import type { Agent, Server, Settings } from "../domain/settings";

type Channel = { onmessage: (event: StreamEvent) => void };
type Arguments = {
  event?: string; handler: number;
  offset: number; limit: number; from: number; to: number; expectedRevision: number; slot: Slot;
  confirmedValues?: string[];
  settings: Settings; agent: Agent; server: Server; trusted: boolean;
  key: string; name: string; groupKey: string | null; linkedKey: string | null; collapsed: boolean;
  input: Ask; onEvent: Channel; entry: Addition; id: number; text: string; attempt: string;
};

declare global {
  interface Window {
    agent: ReturnType<typeof createAgent>;
    approved?: boolean;
    requestClose: () => Promise<void>;
    destroyed: number;
    windowActions: string[];
    maximized: boolean;
    failWindowAction?: boolean;
    rooms: Meeting[];
    failMove?: boolean;
    holdPaste?: boolean;
    continuePaste?: () => void;
    openedLinks: string[];
    savedSettings: Settings;
    codexServers?: Server[];
    failCheck?: boolean;
    ambiguousText?: string;
    checkedPrograms: string[];
    confirmations: Record<string, string[] | undefined>;
    copied?: { text: string; origin: string };
    lastEntry?: Addition;
    runs: { input: Ask; channel: Channel; finish: (meeting: Meeting) => void }[];
  }
}

export async function workspace(page: Page, url = "/") {
  await page.setViewportSize({ width: 1260, height: 800 });
  await page.addInitScript(() => {
    window.runs = [];
    window.openedLinks = [];
    window.checkedPrograms = [];
    window.confirmations = {};
    window.savedSettings = {
      revision: 0, activeAgent: "codex", agents: [], servers: [], codex: { model: "", effort: "low", summary: "auto" },
      audio: { model: "", lookback: 20, output: "", input: "", microphoneEnabled: false, saveAudio: false, saveTranscript: false },
    };
    const create = (key: string, name: string, groupKey: string | null, linkedKey: string | null): Meeting => ({
      phase: "chat", color: "blue", placement: "undated", revision: 1, zone: null,
      planStartMs: null, planEndMs: null, startedMs: null, finishedMs: null, callUrl: null,
      preparation: { goal: "", agenda: "", description: "", questions: "", links: [] },
      key, name, groupKey, linkedKey, linkedName: window.rooms?.find(item => item.key === linkedKey)?.name ?? null,
      contextKey: "design", contextName: "Редизайн", goal: "", entries: [], sources: [], messages: [],
    });
    window.rooms = [create("a", "Обсуждение", null, null), create("c", "Обсуждение", null, null)];
    const library: Library = {
      groups: [], meetings: window.rooms, sources: [], cleanup: { pending: 0, warnings: [], retryable: false },
      contexts: [{ key: "design", name: "Редизайн", text: "Скрытая повестка", goal: "Цель шаблона", sources: [] }],
    };
    const currentLibrary = () => structuredClone({ ...library, meetings: window.rooms.filter(m => m.phase !== "planned") });
    const callbacks: Array<() => Promise<void>> = [];
    const closeHandlers = new Set<number>();
    Object.defineProperty(window, "isTauri", { value: true });
    window.windowActions = [];
    window.maximized = false;
    window.destroyed = 0;
    window.requestClose = async () => {
      if (!closeHandlers.size) throw Error("Нет обработчика закрытия");
      for (const id of [...closeHandlers]) await callbacks[id]();
    };
    Object.defineProperty(window, "__TAURI_EVENT_PLUGIN_INTERNALS__", { value: {
      unregisterListener: (_event: string, id: number) => closeHandlers.delete(id),
    } });
    Object.defineProperty(window, "__TAURI_INTERNALS__", { value: {
      transformCallback: (callback: (event: object) => Promise<void>) => callbacks.push(() => callback({})) - 1,
      metadata: { currentWindow: { label: "main" } },
      invoke: async (command: string, args: Arguments) => {
        if (command === "plugin:event|listen") {
          if (args.event === "tauri://close-requested") closeHandlers.add(args.handler);
          return args.handler;
        }
        if (command === "plugin:window|is_maximized") return window.maximized;
        if (command.startsWith("plugin:window|")) {
          const action = command.slice("plugin:window|".length);
          window.windowActions.push(action);
          if (window.failWindowAction) throw Error("Действие недоступно");
          if (action === "toggle_maximize") {
            window.maximized = !window.maximized;
            window.dispatchEvent(new Event("resize"));
          }
          if (action === "close") return window.requestClose();
          if (action === "destroy") window.destroyed++;
          return;
        }
        if (command.startsWith("plugin:")) return;
        if (command === "devices") return { pageId: 7, inputs: [], outputs: [{ id: "out", name: "Тестовый выход" }] };
        if (command === "get_settings") return structuredClone(window.savedSettings);
        if (command === "library") return currentLibrary();
        if (command === "upcoming") return structuredClone(window.rooms.filter(m => m.phase === "planned" && m.planEndMs! > Date.now())
          .sort((a, b) => a.planStartMs! - b.planStartMs!).slice(0, 3));
        const { key, name, groupKey, linkedKey, collapsed } = args;
        window.confirmations[command] = args.confirmedValues;
        const room = window.rooms.find(item => item.key === key)!;
        switch (command) {
          case "save_settings":
            if (args.settings.audio.model === window.ambiguousText && !args.confirmedValues?.includes(args.settings.audio.model)) {
              throw "Выберите источник вставки или подтвердите самостоятельный текст";
            }
            window.savedSettings = { ...args.settings, revision: args.settings.revision + 1 };
            return structuredClone(window.savedSettings);
          case "check_codex":
            return { signedIn: true, models: [{ id: "test-1", efforts: ["low", "high"], defaultEffort: "low" }], servers: window.codexServers ?? [] };
          case "inspect_agent": return { ...args.agent, fingerprint: "inspected" };
          case "inspect_mcp": return { ...args.server, fingerprint: "inspected" };
          case "check_agent":
            if (!args.trusted) throw Error("Подтвердите запуск");
            window.checkedPrograms.push(args.agent.path);
            return { ...args.agent, fingerprint: "checked" };
          case "check_mcp":
            if (window.failCheck) throw Error("Сервер не отвечает");
            if (args.server.kind !== "codex" && !args.trusted) throw Error("Подтвердите подключение");
            return { ...args.server, version: "v1", fingerprint: args.server.kind === "codex" ? args.server.fingerprint : "checked",
              tools: [{ name: "read_note", inputSchema: { type: "object" } }] };
          case "calendar_range": return structuredClone(window.rooms.filter(m => m.placement === "timed"
            && (m.planStartMs ?? m.startedMs)! < args.to && (m.planEndMs ?? m.finishedMs ?? m.startedMs)! > args.from));
          case "undated": return structuredClone(window.rooms.filter(m => m.placement === "undated").slice(args.offset, args.offset + args.limit));
          case "unfinished": return structuredClone(window.rooms.filter(m => m.phase === "active").slice(args.offset, args.offset + args.limit));
          case "calendar_detail": return structuredClone({ ...room, related: [] });
          case "transcript_tracks": return [];
          case "open_meeting_link": window.openedLinks.push(key); return;
          case "save_calendar": {
            const data = args.input as unknown as CalendarInput;
            const current = data.key ? window.rooms.find(item => item.key === data.key)! : create(crypto.randomUUID(), data.name, data.groupKey, data.linkedKey);
            if (!data.key) {
              current.phase = "planned";
              window.rooms.push(current);
            }
            Object.assign(current, data.slot, {
              placement: "timed", name: data.name, groupKey: data.groupKey, color: data.color, callUrl: data.callUrl,
              linkedKey: data.linkedKey, preparation: data.preparation, contextKey: data.context, revision: current.revision + 1,
              linkedName: window.rooms.find(item => item.key === data.linkedKey)?.name ?? null,
            });
            for (const entry of data.entries) current.entries.push({ ...entry, id: current.entries.length + 1, quote: entry.text });
            return structuredClone({ ...current, related: [] });
          }
          case "activate":
            if (room.startedMs === null) {
              if (room.revision !== args.expectedRevision) throw "Версия устарела";
              Object.assign(room, { phase: "active", startedMs: Date.now(), placement: "timed", revision: room.revision + 1 });
            }
            return structuredClone(room);
          case "finish":
            if (room.revision !== args.expectedRevision) throw "Версия устарела";
            Object.assign(room, { phase: "finished", finishedMs: Date.now(), revision: room.revision + 1 });
            return structuredClone(room);
          case "reschedule":
            if (window.failMove) throw "Не удалось выполнить перенос";
            Object.assign(room, args.slot, { placement: "timed", revision: room.revision + 1 });
            return structuredClone(room);
          case "unschedule":
            Object.assign(room, { planStartMs: null, planEndMs: null, placement: "undated", revision: room.revision + 1 });
            return structuredClone(room);
          case "open_meeting": return structuredClone(room);
          case "open_evidence": {
            const source = room.messages.flatMap(item => item.evidence).find(item => item.id === args.id);
            if (!source) throw Error("Источник недоступен");
            return source;
          }
          case "delete_meeting":
            window.rooms.splice(window.rooms.indexOf(room), 1);
            library.cleanup.pending = 1;
            return currentLibrary();
          case "retry_cleanup":
            library.cleanup = { pending: 0, warnings: ["Старый файл сохранён. Владелец неизвестен."], retryable: false };
            return currentLibrary();
          case "ask":
            if (args.input.text === window.ambiguousText && !args.input.confirmedIndependent) {
              throw "Выберите источник вставки или подтвердите самостоятельный текст";
            }
            return new Promise<Meeting>(finish => window.runs.push({ input: args.input, channel: args.onEvent, finish }));
          case "cancel_answer": {
            const run = window.runs.at(-1)!;
            if (key !== run.input.key || args.attempt !== run.input.attempt) throw Error("Попытка не найдена");
            if (room.messages.at(-1)?.status === "restricted") {
              run.finish(structuredClone(room));
              return;
            }
            room.messages = [
              { id: 1, role: "user", status: "completed", text: run.input.text, evidence: [] },
              { id: 2, role: "assistant", status: "interrupted", text: "Первая часть", evidence: [],
                attempt: { agent: window.savedSettings.activeAgent, model: null, effort: null, summary: null, fingerprint: "qa",
                  manual: !!run.input.tool, tool: run.input.tool ? { serverKey: run.input.tool.serverKey,
                    version: run.input.tool.version, tool: run.input.tool.name } : null } },
            ];
            run.finish(structuredClone(room));
            return;
          }
          case "create_meeting": {
            const data = args.input as unknown as NewMeeting;
            window.confirmations[command] = data.confirmedValues;
            const next = create(window.rooms.some(item => item.key === "b") ? crypto.randomUUID() : "b", data.name, data.groupKey, data.linkedKey);
            next.preparation = data.preparation;
            next.placement = data.intent === "start" ? "timed" : "none";
            if (data.intent === "start") {
              next.startedMs = Date.now();
              next.phase = "active";
            }
            window.rooms.push(next);
            return structuredClone(next);
          }
          case "save_group": {
            const found = library.groups.find(group => group.key === key);
            if (found) Object.assign(found, { name, collapsed });
            else library.groups.push({ key: "group-" + library.groups.length, name, collapsed });
            return currentLibrary();
          }
          case "move_meeting":
            room.groupKey = groupKey;
            return currentLibrary();
          case "delete_group":
            library.groups = library.groups.filter(group => group.key !== key);
            for (const item of window.rooms) if (item.groupKey === key) item.groupKey = null;
            return currentLibrary();
          case "unlink_meeting":
            room.linkedKey = room.linkedName = null;
            return { ...room };
          case "check_paste":
            if (window.holdPaste) await new Promise<void>(resume => { window.continuePaste = resume; });
            return args.text.includes("Внешний фрагмент") || window.rooms.some(item => item.goal && item.goal === args.text)
            ? { evidenceId: 0, meetingName: "Недоступный чат" } : args.text.includes("проверим кнопки")
            ? { evidenceId: 90, meetingName: "Протокол" } : null;
          case "save_meeting": {
            if (args.entry.text === window.ambiguousText && !args.entry.confirmedIndependent) {
              throw "Выберите источник вставки или подтвердите самостоятельный текст";
            }
            window.lastEntry = args.entry;
            room.revision++;
            const { key, kind, text, origin, anchorSource, timeMs } = args.entry;
            room.entries.push({ id: room.entries.length + 1, key, kind, quote: text, origin, anchorSource, timeMs });
            return structuredClone(room);
          }
          default: throw Error(command);
        }
      },
    } });
  });
  await page.goto(url);
}
