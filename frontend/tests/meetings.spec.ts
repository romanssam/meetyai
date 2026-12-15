import { expect, test, type Page } from "@playwright/test";
import type { createAgent } from "@ui-sdk/react/agent";
import { choose } from "./choose";
import type { Addition, Ask, Evidence, Library, Meeting, StreamEvent } from "../domain/meeting";
import type { Agent, Server, Settings } from "../domain/settings";

type Channel = { onmessage: (event: StreamEvent) => void };
type Arguments = {
  event?: string; handler: number;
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

async function workspace(page: Page, url = "/") {
  await page.setViewportSize({ width: 1260, height: 800 });
  await page.addInitScript(() => {
    window.runs = [];
    window.checkedPrograms = [];
    window.confirmations = {};
    window.savedSettings = {
      revision: 0, activeAgent: "codex", agents: [], servers: [], codex: { model: "", effort: "low", summary: "auto" },
      audio: { model: "", lookback: 20, output: "", input: "", microphoneEnabled: false, saveAudio: false, saveTranscript: false },
    };
    const create = (key: string, name: string, groupKey: string | null, linkedKey: string | null): Meeting => ({
      key, name, groupKey, linkedKey, linkedName: window.rooms?.find(item => item.key === linkedKey)?.name ?? null,
      contextKey: "design", contextName: "Редизайн", goal: "", entries: [], sources: [], messages: [],
    });
    window.rooms = [create("a", "Обсуждение", null, null), create("c", "Обсуждение", null, null)];
    const library: Library = {
      groups: [], meetings: window.rooms, sources: [], cleanup: { pending: 0, warnings: [], retryable: false },
      contexts: [{ key: "design", name: "Редизайн", text: "Скрытая повестка", goal: "Цель шаблона", sources: [] }],
    };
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
        if (command === "library") return library;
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
          case "open_meeting": return structuredClone(room);
          case "open_evidence": {
            const source = room.messages.flatMap(item => item.evidence).find(item => item.id === args.id);
            if (!source) throw Error("Источник недоступен");
            return source;
          }
          case "delete_meeting":
            window.rooms.splice(window.rooms.indexOf(room), 1);
            library.cleanup.pending = 1;
            return { ...library };
          case "retry_cleanup":
            library.cleanup = { pending: 0, warnings: ["Старый файл сохранён. Владелец неизвестен."], retryable: false };
            return { ...library };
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
            const next = create("b", name, groupKey, linkedKey);
            if ((args.text == null) === (linkedKey == null)) throw Error("Нужен один контекст");
            next.goal = args.text ?? "";
            window.rooms.push(next);
            return next;
          }
          case "save_group": {
            const found = library.groups.find(group => group.key === key);
            if (found) Object.assign(found, { name, collapsed });
            else library.groups.push({ key: "group-" + library.groups.length, name, collapsed });
            return { ...library };
          }
          case "move_meeting":
            room.groupKey = groupKey;
            return { ...library };
          case "delete_group":
            library.groups = library.groups.filter(group => group.key !== key);
            for (const item of window.rooms) if (item.groupKey === key) item.groupKey = null;
            return { ...library };
          case "unlink_meeting":
            room.linkedKey = room.linkedName = null;
            return { ...room };
          case "check_paste": return args.text.includes("Внешний фрагмент") || window.rooms.some(item => item.goal && item.goal === args.text)
            ? { evidenceId: 0, meetingName: "Недоступный чат" } : args.text.includes("проверим кнопки")
            ? { evidenceId: 90, meetingName: "Протокол" } : null;
          case "save_meeting": {
            if (args.entry.text === window.ambiguousText && !args.entry.confirmedIndependent) {
              throw "Выберите источник вставки или подтвердите самостоятельный текст";
            }
            window.lastEntry = args.entry;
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

test("агент видит поля встречи, заполняет их и запрашивает подтверждение создания", async ({ page }) => {
  await workspace(page, "/frontend/tests/agent.html");
  await expect(page.getByLabel("Название встречи")).toBeVisible();
  const fields = await page.evaluate(() => window.agent.snapshot().filter(item => !item.offPage));
  expect(fields.filter(item => !item.label)).toEqual([]);
  expect(fields.map(item => item.label)).toEqual(expect.arrayContaining([
    "Название встречи", "Группа", "Текст контекста", "Начать встречу",
  ]));
  const filled = await page.evaluate(() => window.agent.act({ steps: [
    { ref: "Название встречи", action: "setValue", args: ["Обсуждение релиза"] },
    { ref: "Текст контекста", action: "setValue", args: ["Согласовать дату"] },
  ] }));
  expect(filled.ok, filled.error?.message).toBe(true);
  await expect(page.getByLabel("Название встречи")).toHaveValue("Обсуждение релиза");
  await expect(page.getByLabel("Текст контекста")).toHaveValue("Согласовать дату");
  const create = () => page.evaluate(() => window.agent.act({ steps: [{ ref: "Начать встречу", action: "press" }] }));
  expect((await create()).ok).toBe(false);
  expect(await page.evaluate(() => window.rooms.length)).toBe(2);
  await page.evaluate(() => { window.approved = true; });
  const result = await create();
  expect(result.ok, result.error?.message).toBe(true);
  await expect(page.getByRole("heading", { name: "Обсуждение релиза" })).toBeVisible();
  expect(await page.evaluate(() => window.rooms.length)).toBe(3);
});

test("агент находит и открывает встречу по названию в окне поиска", async ({ page }) => {
  await workspace(page, "/frontend/tests/agent.html");
  await expect(page.getByRole("button", { name: "Поиск встреч" })).toBeVisible();
  const choice = await page.evaluate(async () => {
    const result = await window.agent.act({ steps: [
      { ref: "Поиск встреч", action: "press" },
      { ref: "Название встречи или группы", action: "setQuery", args: ["Обсуждение · c"] },
    ] });
    if (!result.ok) throw Error(result.error?.message);
    return window.agent.snapshot().find(entry => entry.component === "command" && !entry.offPage);
  });
  expect(choice?.items).toHaveLength(1);
  expect(choice?.items?.[0].label).toContain("Обсуждение · c");
  const opened = await page.evaluate(({ ref, text }) =>
    window.agent.act({ steps: [{ ref, action: "run", args: [text] }] }),
  { ref: choice!.ref, text: choice!.items![0].label });
  expect(opened.ok, opened.error?.message).toBe(true);
  await expect(page.getByRole("button", { name: /^Обсуждение · c/ })).toHaveAttribute("aria-current", "true");
});

test("поиск по группе с клавиатуры и переход с черновиком заметки", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Создать группу").click();
  await page.getByLabel("Название группы").fill("Планирование");
  await button("Создать").click();
  await button("Новая встреча в группе Планирование").click();
  await page.getByLabel("Название встречи").fill("Обсуждаем задачи");
  await button("Начать встречу").click();
  await expect(page.getByRole("heading", { name: "Обсуждаем задачи" })).toBeVisible();
  await page.keyboard.press("Control+k");
  const query = page.getByLabel("Название встречи или группы");
  await expect(query).toBeFocused();
  await query.fill("планир");
  await expect(page.getByRole("option")).toHaveCount(1);
  await expect(page.getByRole("option")).toContainText("Обсуждаем задачи");
  await query.fill("ничего");
  await expect(page.getByText(/Совпадений нет/)).toBeVisible();
  await query.fill("Обсуждение");
  await expect(page.getByRole("option")).toHaveCount(2);
  await query.press("ArrowDown");
  await query.press("Enter");
  await expect(page.getByRole("heading", { name: "Обсуждение", exact: true })).toBeVisible();
  await page.getByLabel("Текст заметки").fill("Помнить о сроках");
  await button("Поиск встреч").click();
  await query.fill("задачи");
  await query.press("Enter");
  await expect(page.getByRole("dialog", { name: "Сохранить изменения встречи?" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByLabel("Текст заметки")).toHaveValue("Помнить о сроках");
});

test("переход из поиска и крестик защищают текст новой встречи", async ({ page }) => {
  await workspace(page);
  const name = page.getByLabel("Название встречи", { exact: true });
  await name.fill("Не терять");
  await page.keyboard.press("Control+k");
  const query = page.getByLabel("Название встречи или группы");
  await query.fill("Обсуждение");
  await query.press("Enter");
  await page.getByRole("button", { name: "Продолжить редактирование" }).click();
  await expect(name).toHaveValue("Не терять");
  await page.getByRole("button", { name: "Закрыть окно" }).click();
  await expect(page.getByRole("dialog", { name: "Оставить черновик встречи?" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(name).toHaveValue("Не терять");
  expect(await page.evaluate(() => window.destroyed)).toBe(0);
});

test("сворачивание панелей сохраняет заметку, подсказка только заполняет поле вопроса", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  const notes = page.getByLabel("Текст заметки");
  const toggle = page.getByRole("button", { name: "Заметки", exact: true });
  await notes.fill("Договорились");
  await toggle.click();
  await expect(notes).toBeHidden();
  await page.getByRole("button", { name: "Скрыть встречи" }).click();
  await expect(page.getByRole("navigation", { name: "Сохранённые встречи" })).toBeHidden();
  await page.getByRole("button", { name: "Составь повестку встречи" }).click();
  await expect(page.getByLabel("Вопрос")).toHaveValue("Составь повестку встречи");
  await expect(page.getByLabel("Вопрос")).toBeFocused();
  expect(await page.evaluate(() => window.runs.length)).toBe(0);
  await page.getByRole("button", { name: "Показать встречи" }).click();
  await toggle.click();
  await expect(notes).toHaveValue("Договорились");
  await toggle.click();
  await page.setViewportSize({ width: 600, height: 540 });
  await toggle.click();
  await expect(notes).toBeVisible();
  await page.setViewportSize({ width: 1240, height: 800 });
  await expect(notes).toBeVisible();
  await expect(notes).toHaveValue("Договорились");
});

test("панель окна обрабатывает двойной щелчок, команды с клавиатуры и смену размера в Windows", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const drag = page.locator(".window-drag");
  const position = { x: 40, y: 18 };
  await drag.click({ button: "right", position });
  await drag.dblclick({ position });
  await button("Восстановить окно").press("Enter");
  await button("Развернуть окно").click();
  await expect(button("Восстановить окно")).toBeVisible();
  await page.evaluate(() => {
    window.maximized = false;
    window.dispatchEvent(new Event("resize"));
  });
  await expect(button("Развернуть окно")).toBeVisible();
  await button("Свернуть окно").press("Space");
  expect(await page.evaluate(() => window.windowActions)).toEqual([
    "start_dragging", "toggle_maximize", "toggle_maximize", "toggle_maximize", "minimize",
  ]);
});

test("отказ оконной команды не блокирует повторную попытку", async ({ page }) => {
  await workspace(page);
  await page.evaluate(() => { window.failWindowAction = true; });
  await page.getByRole("button", { name: "Развернуть окно" }).click();
  await expect(page.getByRole("alert")).toContainText("Не удалось выполнить действие с окном");
  await expect(page.getByRole("button", { name: "Поиск встреч" })).toBeVisible();
  await page.getByRole("alert").getByRole("button", { name: "Скрыть" }).click();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await page.evaluate(() => { window.failWindowAction = false; });
  await page.getByRole("button", { name: "Развернуть окно" }).click();
  await expect(page.getByRole("button", { name: "Восстановить окно" })).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("подтверждённое агенту закрытие окна оставляет право отменить выход с черновиком", async ({ page }) => {
  await workspace(page, "/frontend/tests/agent.html");
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  const note = page.getByLabel("Текст заметки");
  await note.fill("Уточнить сроки");
  const labels = await page.evaluate(() => window.agent.snapshot().map(entry => entry.label));
  expect(labels).toEqual(expect.arrayContaining(["Свернуть окно", "Развернуть окно", "Закрыть окно"]));
  const close = () => page.evaluate(() => window.agent.act({ steps: [{ ref: "Закрыть окно", action: "press" }] }));
  expect((await close()).ok).toBe(false);
  expect(await page.evaluate(() => window.windowActions)).toEqual([]);
  await page.evaluate(() => { window.approved = true; });
  expect((await close()).ok).toBe(true);
  await expect(page.getByRole("dialog", { name: "Сохранить изменения встречи?" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(note).toHaveValue("Уточнить сроки");
  expect(await page.evaluate(() => window.windowActions)).toEqual(["close"]);
  await page.getByRole("button", { name: "Закрыть окно" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Сохранить встречу" }).click();
  await expect.poll(() => page.evaluate(() => window.destroyed)).toBe(1);
  expect(await page.evaluate(() => window.lastEntry?.text)).toBe("Уточнить сроки");
});

test("агент меняет черновики, но отправка, сохранение и захват требуют подтверждения", async ({ page }) => {
  await workspace(page, "/frontend/tests/agent.html");
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await expect(page.getByLabel("Вопрос")).toBeVisible();
  const blocked = async (ref: string) => {
    const result = await page.evaluate(name => window.agent.act({ steps: [{ ref: name, action: "press" }] }), ref);
    expect(result.ok, ref).toBe(false);
    expect(result.error?.message).toContain("The person said no");
  };
  const draft = await page.evaluate(() => window.agent.act({ steps: [
    { ref: "Вопрос", action: "setValue", args: ["Когда релиз?"] },
    { ref: "Текст заметки", action: "setValue", args: ["Проверить в пятницу"] },
  ] }));
  expect(draft.ok, draft.error?.message).toBe(true);
  await expect(page.getByLabel("Вопрос")).toHaveValue("Когда релиз?");
  await expect(page.getByLabel("Текст заметки")).toHaveValue("Проверить в пятницу");
  await blocked("Отправить");
  await blocked("Сохранить заметку");
  await blocked("Сохранить встречу");
  expect(await page.evaluate(() => [window.runs.length, window.rooms[0].entries.length])).toEqual([0, 0]);
  await page.getByRole("button", { name: "Расшифровка", exact: true }).click();
  const output = page.getByRole("combobox", { name: "Системный звук" });
  await expect(output).toBeEnabled();
  const selected = await page.evaluate(() => window.agent.act({ steps: [
    { ref: "Системный звук", action: "setValue", args: ["Тестовый выход"] },
  ] }));
  expect(selected.ok, selected.error?.message).toBe(true);
  await expect(output).toHaveText("Тестовый выход");
  await expect(page.getByRole("button", { name: "Начать", exact: true })).toBeEnabled();
  await blocked("Начать");
  await page.getByRole("button", { name: "Настройки", exact: true }).click();
  await page.getByRole("tab", { name: "Звук" }).click();
  const duration = page.getByRole("combobox", { name: "Длительность выделения" });
  await expect(duration).toBeVisible();
  const adjusted = await page.evaluate(() => window.agent.act({ steps: [
    { ref: "Длительность выделения", action: "setValue", args: ["30 секунд"] },
  ] }));
  expect(adjusted.ok, adjusted.error?.message).toBe(true);
  await expect(duration).toHaveText("30 секунд");
  await blocked("Сохранить");
  expect(await page.evaluate(() => window.savedSettings.audio.lookback)).toBe(20);
});

test("таймкод заметки отклоняет отрицательное время и сохраняет миллисекунды", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await page.getByLabel("Текст заметки").fill("Проверить дату");
  await page.getByRole("button", { name: "Источник или таймкод" }).click();
  const seconds = page.getByLabel("Момент встречи в секундах");
  const save = page.getByRole("button", { name: "Сохранить заметку" });
  await seconds.pressSequentially("-1");
  await save.click();
  await expect(seconds).toHaveValue("-1");
  await page.getByRole("button", { name: "Сохранить встречу" }).click();
  await expect(page.getByRole("alert")).toContainText("не может быть отрицательным");
  expect(await page.evaluate(() => window.lastEntry)).toBeUndefined();
  await seconds.clear();
  await seconds.pressSequentially("0.001");
  await save.click();
  await expect.poll(() => page.evaluate(() => window.lastEntry?.timeMs)).toBe(1);
  await expect(seconds).toHaveValue("");
});

test("при минимальной ширине список встреч открывается мышью, Escape возвращает фокус", async ({ page }) => {
  await workspace(page);
  await page.setViewportSize({ width: 600, height: 540 });
  const menu = page.getByRole("button", { name: "Встречи", exact: true });
  await menu.click();
  await expect(page.getByRole("button", { name: "Закрыть список" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(menu).toBeFocused();
  await menu.click();
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await page.getByRole("button", { name: "Заметки", exact: true }).click();
  await page.getByLabel("Текст заметки").fill("Обсудить сроки");
  await page.setViewportSize({ width: 1240, height: 800 });
  await expect(page.getByLabel("Вопрос")).toBeVisible();
  await expect(page.getByLabel("Текст заметки")).toHaveValue("Обсудить сроки");
});

test("клавиатура выбирает связанный чат, очистка снимает выбор и блокирует запуск", async ({ page }) => {
  await workspace(page);
  await page.getByLabel("Название встречи").fill("Согласование");
  await page.getByRole("button", { name: "Связать с чатом", exact: true }).click();
  const search = page.getByRole("combobox", { name: "Связать с чатом" });
  const start = page.getByRole("button", { name: "Начать встречу" });
  await search.fill("Обсу");
  await expect(page.getByRole("option")).toHaveCount(2);
  await search.press("ArrowDown");
  await search.press("Enter");
  await expect(search).toHaveValue("Обсуждение · c");
  await expect(start).toBeEnabled();
  await page.getByRole("button", { name: "Очистить выбор чата" }).click();
  await expect(search).toHaveValue("");
  await expect(start).toBeDisabled();
  await search.fill("отсутствует");
  await expect(page.getByText("Подходящих чатов нет")).toBeVisible();
  await search.press("Escape");
  await expect(search).toHaveAttribute("aria-expanded", "false");
  expect(await page.evaluate(() => window.rooms.length)).toBe(2);
});

test("группа и связь с одним из одноимённых чатов управляются независимо", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Создать группу").click();
  await page.getByLabel("Название группы").fill("Проект");
  await button("Создать").click();
  await button("Новая встреча в группе Проект").click();
  await expect(page.getByRole("combobox", { name: "Группа", exact: true })).toHaveText("Проект");
  await page.getByLabel("Название встречи").fill("Дизайн");
  await page.getByLabel("Текст контекста").fill("Черновик");
  await button("Связать с чатом").click();
  await page.getByLabel("Связать с чатом").fill("Обсу");
  await expect(page.getByRole("option", { name: /Обсуждение/ })).toHaveCount(2);
  await page.getByRole("option", { name: /Обсуждение · a/ }).click();
  await choose(page, "Где искать материалы", "Редизайн");
  await button("Начать встречу").click();
  await expect(page.getByRole("heading", { name: "Дизайн" })).toBeVisible();
  await expect(button("Снять связь")).toBeVisible();
  await expect(page.getByText(/Скрытая повестка|Черновик/)).toHaveCount(0);
  await button("Свернуть группу Проект").click();
  await expect(button("Меню чата Дизайн")).toBeHidden();
  await button("Развернуть группу Проект").click();
  await button("Меню группы Проект").click();
  await button("Переименовать").click();
  await page.getByLabel("Название группы").fill("Работа");
  await button("Сохранить").click();
  await button("Меню чата Дизайн").click();
  await choose(page, "Переместить в группу", "Без группы");
  await button("Переместить").click();
  await button("Меню группы Работа").click();
  await button("Удалить группу").click();
  await expect(button("Меню группы Работа")).toHaveCount(0);
  expect(await page.evaluate(() => window.rooms.at(-1))).toMatchObject({ groupKey: null, linkedKey: "a" });
  await button("Снять связь").click();
  await expect(button("Снять связь")).toHaveCount(0);
});

async function question(page: Page) {
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await page.getByLabel("Вопрос").fill("Как API передаёт доступные действия?");
  await page.getByRole("button", { name: "Отправить", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.runs.length)).toBe(1);
}

test("при переключении поток остаётся в исходном чате, повтор игнорирует запоздалые события", async ({ page }) => {
  await workspace(page);
  await question(page);
  await page.evaluate(() => window.runs[0].channel.onmessage({ type: "delta", text: "Первая" }));
  await expect(page.getByText("Первая", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: /^Обсуждение · c/ }).click();
  await expect(page.getByLabel("Сообщения")).toBeEmpty();
  await page.evaluate(() => window.runs[0].channel.onmessage({ type: "delta", text: " часть" }));
  await expect(page.getByRole("button", { name: "Отправить", exact: true })).toBeDisabled();
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await expect(page.getByText("Первая часть")).toBeVisible();
  await page.getByRole("button", { name: "Отменить", exact: true }).click();
  await page.getByRole("button", { name: "Повторить", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.runs[1].input.retry)).toBe(2);
  await page.evaluate(() => {
    window.runs[0].channel.onmessage({ type: "delta", text: "старое событие" });
    window.runs[1].channel.onmessage({ type: "delta", text: "Новый ответ" });
  });
  await expect(page.getByText("Новый ответ", { exact: true })).toBeVisible();
  await expect(page.getByText("старое событие")).toHaveCount(0);
});

async function linkedRoom(page: Page) {
  await workspace(page);
  await page.evaluate(() => {
    const room = window.rooms[0];
    room.linkedKey = "c";
    room.linkedName = "Протокол";
    const evidence: Evidence = {
      id: 90, fragmentId: 13, number: 1, kind: "message", title: "Итог обсуждения",
      quote: "В пятницу проверим кнопки редактирования", timeMs: null, meetingKey: "c", meetingName: "Протокол", link: null,
    };
    room.messages = [
      { id: 1, role: "user", status: "completed", text: "Что решили?", evidence: [] },
      {
        id: 2, role: "assistant", status: "completed", text: "Проверим в пятницу [1].", evidence: [evidence],
        origin: 90, hasDependencies: true, steps: [{
          id: 3, kind: "tool", server: "MeetyAI", tool: "search_knowledge", params: "Лимит 3", status: "completed",
          durationMs: 46, detail: "Найден 1 фрагмент", evidenceIds: [90],
        }],
      },
    ];
  });
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
}

test("каждый чат сохраняет свой черновик вопроса, снятие связи оставляет самостоятельный ввод", async ({ page }) => {
  await linkedRoom(page);
  const question = page.getByLabel("Вопрос");
  const continuation = page.getByLabel("Продолжить предыдущий ответ");
  expect(await page.locator(".composer").evaluate(el => el.getBoundingClientRect().height)).toBeLessThanOrEqual(60);
  await continuation.uncheck();
  await question.fill("Самостоятельный вопрос");
  await page.getByRole("button", { name: /^Обсуждение · c/ }).click();
  await expect(question).toHaveValue("");
  await question.fill("Другой вопрос");
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await expect(question).toHaveValue("Самостоятельный вопрос");
  await expect(continuation).not.toBeChecked();
  await page.evaluate(() => { window.rooms[0].messages = []; });
  await page.getByRole("button", { name: "Снять связь" }).click();
  await expect(continuation).toHaveCount(0);
  await expect(question).toHaveValue("Самостоятельный вопрос");
  await question.press("Enter");
  await expect.poll(() => page.evaluate(() => window.runs[0]?.input)).toMatchObject({
    text: "Самостоятельный вопрос", continuation: null,
  });
  await page.getByRole("button", { name: /^Обсуждение · c/ }).click();
  await expect(question).toHaveValue("Другой вопрос");
});

test("уточнение к отозванному ответу не отправляется без явного выбора самостоятельного вопроса", async ({ page }) => {
  await linkedRoom(page);
  const input = page.getByLabel("Вопрос");
  await expect(page.getByLabel("Продолжить предыдущий ответ")).toBeChecked();
  await input.fill("А что с пятницей?");
  await page.getByRole("button", { name: "[1]", exact: true }).click();
  await paste(page, "Вопрос", true);
  await expect(page.getByRole("button", { name: "Убрать цитату" })).toBeVisible();
  await page.evaluate(() => {
    window.rooms[0].messages[1] = { id: 2, role: "assistant", status: "restricted", text: "", evidence: [] };
    window.dispatchEvent(new Event("focus"));
  });
  await expect(page.getByRole("button", { name: "Убрать цитату" })).toHaveCount(0);
  await expect(input).toHaveValue("А что с пятницей?");
  await input.press("Enter");
  expect(await page.evaluate(() => window.runs.length)).toBe(0);
  const send = page.getByRole("button", { name: "Отправить", exact: true });
  await expect(send).toBeDisabled();
  await page.getByRole("button", { name: /^Обсуждение · c/ }).click();
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await expect(send).toBeDisabled();
  await page.getByRole("button", { name: "Подтвердить самостоятельный вопрос" }).click();
  await send.click();
  expect(await page.evaluate(() => window.runs[0].input)).toMatchObject({
    text: "А что с пятницей?", continuation: null, origin: null, excerpt: null,
  });
});

test("вопрос, начатый во время потока, сохраняет выбранную связь после завершения ответа", async ({ page }) => {
  await workspace(page);
  await question(page);
  await page.getByLabel("Вопрос").fill("Какие сроки?");
  await page.evaluate(() => {
    const room = window.rooms[0];
    room.messages = [
      { id: 1, role: "user", text: window.runs[0].input.text, status: "completed", evidence: [] },
      { id: 2, role: "assistant", text: "Проверим в пятницу", status: "completed", hasDependencies: true, evidence: [] },
    ];
    window.runs[0].finish(structuredClone(room));
  });
  await expect(page.getByLabel("Продолжить предыдущий ответ")).toBeChecked();
  await page.evaluate(() => {
    window.rooms[0].messages[1] = { id: 2, role: "assistant", status: "restricted", text: "", evidence: [] };
    window.dispatchEvent(new Event("focus"));
  });
  await expect(page.getByLabel("Сообщения")).toContainText("Содержимое скрыто");
  await expect(page.getByRole("button", { name: "Отправить", exact: true })).toBeDisabled();
});

test("ход работы открывает точную реплику другой встречи, возврат сохраняет ввод", async ({ page }) => {
  await linkedRoom(page);
  await page.getByLabel("Вопрос").fill("Уточнение");
  await expect(page.getByText("search_knowledge")).toBeHidden();
  await page.getByText("Ход работы", { exact: true }).click();
  await expect(page.getByText("search_knowledge")).toBeVisible();
  await expect(page.getByText("46 мс")).toBeVisible();
  await page.getByRole("button", { name: "Источник [1]" }).click();
  const source = page.getByRole("dialog", { name: "Протокол" });
  await expect(source.getByText("Реплика №13")).toBeVisible();
  await expect(source.locator("mark")).toHaveText("В пятницу проверим кнопки редактирования");
  await source.getByRole("button", { name: /Вернуться в чат/ }).click();
  await expect(page.getByLabel("Вопрос")).toHaveValue("Уточнение");
  await page.getByRole("button", { name: "[1]", exact: true }).click();
  await page.evaluate(() => {
    window.rooms[0].messages = [];
    window.dispatchEvent(new Event("focus"));
  });
  await expect(source).toHaveCount(0);
  await expect(page.getByText("В пятницу проверим кнопки редактирования")).toHaveCount(0);
});

test("удаление требует подтверждения, поздний ответ не возвращает чат, очистку можно повторить", async ({ page }) => {
  await workspace(page);
  await question(page);
  const open = async () => {
    await page.getByRole("button", { name: "Меню чата Обсуждение · a" }).click();
    await page.getByRole("button", { name: "Удалить чат", exact: true }).click();
  };
  const dialog = page.getByRole("dialog");
  await open();
  await expect(dialog).toContainText("Обсуждение · a");
  await expect(dialog).toContainText("Файлы звука и расшифровки");
  await dialog.getByText("Отмена", { exact: true }).click();
  await expect(page.getByRole("button", { name: "Отменить", exact: true })).toBeVisible();
  await open();
  await dialog.getByText("Удалить чат", { exact: true }).click();
  await page.getByRole("button", { name: "Повторить очистку" }).click();
  await expect(page.getByRole("status")).toContainText("Владелец неизвестен");
  await page.evaluate(() => {
    window.runs[0].channel.onmessage({ type: "delta", text: "Чужой текст" });
    window.runs[0].finish({ ...window.rooms[0], key: "a", name: "Стёртая встреча" });
  });
  await expect(page.getByRole("heading", { name: "Новая встреча" })).toBeVisible();
  await expect(page.getByText(/Чужой текст|Стёртая встреча/)).toHaveCount(0);
});

async function paste(page: Page, label: string, internal = false, text = "В пятницу проверим кнопки редактирования") {
  await page.getByLabel(label).evaluate((field, { internal, text }) => {
    const clipboardData = new DataTransfer();
    if (internal) {
      const source = document.querySelector("blockquote mark")!;
      const range = document.createRange();
      range.selectNodeContents(source);
      const selection = getSelection()!;
      selection.removeAllRanges();
      selection.addRange(range);
      source.dispatchEvent(new ClipboardEvent("copy", { bubbles: true, clipboardData, cancelable: true }));
      source.closest('[role="dialog"]')!.querySelector<HTMLButtonElement>(".primary")!.click();
    } else clipboardData.setData("text/plain", text);
    field.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, clipboardData, cancelable: true }));
  }, { internal, text });
}

async function mockClipboard(page: Page) {
  await page.evaluate(() => {
    document.execCommand = command => {
      if (command !== "copy") return false;
      const clipboardData = new DataTransfer();
      const event = new ClipboardEvent("copy", { clipboardData, bubbles: true, cancelable: true });
      document.activeElement!.dispatchEvent(event);
      window.copied = {
        text: clipboardData.getData("text/plain"),
        origin: clipboardData.getData("application/x-meetyai-origin"),
      };
      return event.defaultPrevented;
    };
  });
}

test("Markdown в вопросе и ответе, копирование исходника, открытие свёрнутых источников и отзыв доступа", async ({ page }) => {
  await workspace(page, "/frontend/tests/agent.html");
  await mockClipboard(page);
  const requests: string[] = [];
  await page.route("https://example.org/**", route => { requests.push(route.request().url()); return route.abort(); });
  const markdown = [
    "## Итоги", "", "1. **Подтвердить** дату [1]", "2. Сверить [документ](https://example.org/док)",
    "", "| Кто | Что |", "| --- | --- |", "| Дизайн | Макеты |",
    "", "```ts", "const x = '[1]';", "```", "", "> Цитата",
    "", "![Превью](https://example.org/tracking) [другое](javascript:alert) <img src=https://example.org/img>",
    "", "[1]: 42", "",
  ].join("\n");
  await page.evaluate(text => {
    const evidence: Evidence = { id: 100, fragmentId: 5, number: 1, meetingKey: null, meetingName: null, kind: "source",
      title: "Материалы встречи", quote: "Подтверждение даты", timeMs: null, link: "https://example.org/док" };
    window.rooms[0].messages = [
      { role: "user", text: "**Вопрос** о `релизе`", id: 1, evidence: [], status: "completed" },
      { role: "assistant", text, id: 2, origin: -2, hasDependencies: true, evidence: [evidence], status: "completed" },
    ];
  }, markdown);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  const answer = page.locator(".assistant .answer-text");
  await expect(page.locator(".user strong")).toHaveText("Вопрос");
  await expect(page.locator(".user code")).toHaveText("релизе");
  await expect(answer.getByRole("heading")).toHaveText("Итоги");
  await expect(answer.locator("ol li")).toHaveCount(2);
  await expect(answer.locator("tbody td")).toHaveText(["Дизайн", "Макеты"]);
  await expect(answer.locator("pre code")).toHaveText("const x = '[1]';");
  await expect(answer.locator("blockquote")).toHaveText("Цитата");
  await expect(answer.locator("img, a, script")).toHaveCount(0);
  await expect(answer).toContainText("[1]: 42");
  await expect(answer.getByRole("button", { name: "документ" })).toBeVisible();
  expect(requests).toEqual([]);
  const sources = page.getByRole("button", { name: "Источники · 1" });
  await expect(sources).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByText("Подтверждение даты")).toHaveCount(0);
  await sources.click();
  await page.getByRole("button", { name: /Материалы встречи/ }).click();
  await expect(page.getByRole("dialog").locator("mark")).toHaveText("Подтверждение даты");
  await page.keyboard.press("Escape");
  const copy = page.getByRole("button", { name: "Копировать", exact: true });
  const denied = await page.evaluate(() => window.agent.act({ steps: [{ ref: "Копировать", action: "press" }] }));
  expect(denied.ok).toBe(false);
  expect(await page.evaluate(() => window.copied)).toBeUndefined();
  await copy.click();
  await expect(page.getByText("Скопировано")).toBeVisible();
  expect(await page.evaluate(() => window.copied)).toEqual({ text: markdown, origin: JSON.stringify({ key: "a", origin: -2 }) });
  await page.getByLabel("Вопрос").evaluate(field => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", window.copied!.text);
    clipboardData.setData("application/x-meetyai-origin", window.copied!.origin);
    field.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, clipboardData, cancelable: true }));
  });
  await expect(page.locator(".attached blockquote")).toHaveText(markdown);
  await page.evaluate(() => {
    window.rooms[0].messages[1] = { role: "assistant", text: "", id: 2, evidence: [], status: "restricted" };
    window.dispatchEvent(new Event("focus"));
  });
  await expect(page.getByLabel("Сообщения")).toContainText("Содержимое скрыто");
  await expect(page.locator(".copy-answer,.attached,.evidence")).toHaveCount(0);
});

test("плавный вывод порции Markdown не задерживает копирование полного завершённого ответа", async ({ page }) => {
  await workspace(page);
  await mockClipboard(page);
  await question(page);
  await expect(page.locator(".copy-answer")).toHaveCount(0);
  const text = "**Решение**\n\n" + "Пункт плана. ".repeat(100) + "\n\nКонец.";
  await page.evaluate(text => {
    const run = window.runs[0];
    run.channel.onmessage({ type: "delta", text });
    const messages = document.querySelector(".messages")!;
    const observer = new MutationObserver(() => {
      const button = messages.querySelector<HTMLButtonElement>(".copy-answer");
      if (!button) return;
      observer.disconnect();
      messages.setAttribute("data-while-copying", messages.querySelector(".assistant .answer-text")!.textContent ?? "");
      button.click();
    });
    observer.observe(messages, { childList: true, subtree: true });
    run.finish({ ...window.rooms[0], messages: [
      { id: 1, role: "user", text: run.input.text, status: "completed", evidence: [] },
      { id: 2, role: "assistant", text, status: "completed", evidence: [] },
    ] });
  }, text);
  await expect.poll(() => page.evaluate(() => window.copied)).toEqual({ text, origin: "" });
  expect(await page.locator(".messages").getAttribute("data-while-copying")).not.toContain("Конец.");
  await expect(page.locator(".assistant .answer-text")).toContainText("Конец.");
  await page.evaluate(() => { document.execCommand = () => false; });
  await page.locator(".copy-answer").click();
  await expect(page.getByRole("alert")).toContainText("Не удалось скопировать ответ");
});

test("сочетания клавиш сохраняют черновики, работают с русской раскладкой и не мешают диалогам", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  const nav = page.getByRole("navigation", { name: "Сохранённые встречи" });
  const note = page.getByLabel("Текст заметки");
  const question = page.getByLabel("Вопрос");
  await note.fill("К демо");
  await page.keyboard.press("Control+Shift+n");
  await expect(note).toBeHidden();
  await expect(page.getByRole("button", { name: "Заметки", exact: true })).toBeFocused();
  await question.fill("Уточнение");
  await page.keyboard.press("Control+Shift+l");
  await expect(nav).toBeHidden();
  await expect(question).toBeFocused();
  await question.evaluate(field => {
    for (const [key, code] of [["Д", "KeyL"], ["Т", "KeyN"]]) {
      field.dispatchEvent(new KeyboardEvent("keydown", { ctrlKey: true, shiftKey: true, key, code, bubbles: true, cancelable: true }));
    }
  });
  await expect(nav).toBeVisible();
  await expect(note).toBeVisible();
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Control+Shift+l");
  await page.keyboard.press("Control+Shift+n");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.locator(".app")).toHaveAttribute("data-collapsed", "false");
  await expect(page.locator(".room-body")).toHaveAttribute("data-notes", "true");
  await page.setViewportSize({ width: 600, height: 540 });
  await page.keyboard.press("Control+Shift+l");
  await expect(nav).toBeVisible();
  await page.keyboard.press("Control+Shift+l");
  await expect(nav).toBeHidden();
  await page.keyboard.press("Control+Shift+n");
  await expect(note).toBeVisible();
  await expect(note).toHaveValue("К демо");
  await page.keyboard.press("Control+Shift+n");
  await expect(question).toBeVisible();
  await expect(question).toHaveValue("Уточнение");
});

test("однострочный ввод растёт до ограничения и отправляет Markdown по Enter", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  const field = page.getByLabel("Вопрос");
  const height = () => page.locator(".composer").evaluate(element => element.getBoundingClientRect().height);
  await expect(field).toBeVisible();
  const initial = await height();
  expect(initial).toBeLessThanOrEqual(60);
  await field.fill("**Задачи**");
  await field.press("Shift+Enter");
  await field.pressSequentially("- Проверить");
  await expect.poll(height).toBeGreaterThan(initial);
  await field.fill("Строка\n".repeat(40));
  expect(await height()).toBeLessThan(210);
  await field.fill("**Задачи**\n- Проверить");
  await field.press("Enter");
  await expect.poll(() => page.evaluate(() => window.runs[0]?.input.text)).toBe("**Задачи**\n- Проверить");
  await expect(page.locator(".messages .user li")).toHaveText("Проверить");
  await expect.poll(height).toBe(initial);
});

test("копирование контекста и зависимых частичных ответов не создаёт самостоятельную заметку", async ({ page }) => {
  await workspace(page);
  await page.evaluate(() => {
    const room = window.rooms[0];
    room.goal = "Свой закрытый контекст";
    room.entries = [{ id: 12, key: "agenda", kind: "prepared", quote: "Старая повестка", timeMs: null, anchorSource: null }];
    room.messages = [
      { id: 3, role: "assistant", status: "error", hasDependencies: true, text: "Ошибка после начала ответа", evidence: [] },
      { id: 7, role: "assistant", status: "interrupted", hasDependencies: true, text: "Прерванный ответ на вопрос", evidence: [] },
    ];
  });
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await page.getByRole("button", { name: "Контекст встречи" }).click();
  await expect(page.getByRole("button", { name: "Копировать" })).toHaveCount(0);
  for (const source of ["Свой закрытый контекст", "Старая повестка", "Ошибка после начала ответа", "Прерванный ответ на вопрос"]) {
    await page.getByText(source, { exact: true }).evaluate(element => {
      const range = document.createRange();
      range.selectNodeContents(element);
      range.setEnd(element.firstChild!, 6);
      const selection = getSelection()!;
      selection.removeAllRanges();
      selection.addRange(range);
      const clipboardData = new DataTransfer();
      clipboardData.setData("text/plain", selection.toString());
      element.dispatchEvent(new ClipboardEvent("copy", { bubbles: true, clipboardData, cancelable: true }));
      document.querySelector('[aria-label="Текст заметки"]')!.dispatchEvent(
        new ClipboardEvent("paste", { bubbles: true, clipboardData, cancelable: true }));
    });
    await expect(page.getByRole("dialog", { name: "Вставка отменена" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByLabel("Текст заметки")).toHaveValue("");
  }
});

test("цитата из другого чата сохраняется отдельно и не заменяет правку заметки", async ({ page }) => {
  await linkedRoom(page);
  const field = page.getByLabel("Текст заметки");
  await field.fill("Собственный текст");
  await page.getByRole("button", { name: "[1]", exact: true }).click();
  await paste(page, "Текст заметки", true);
  await page.getByRole("button", { name: "Сохранить отдельно" }).click();
  await expect(field).toHaveValue("Собственный текст");
  await page.getByRole("button", { name: "Сохранить заметку" }).click();
  expect(await page.evaluate(() => window.rooms[0].entries.map(entry => entry.origin ?? null))).toEqual([90, null]);
  await page.getByRole("button", { name: "Изменить", exact: true }).first().click();
  await expect(field).toHaveValue("В пятницу проверим кнопки редактирования");
  await paste(page, "Текст заметки", false, "Внешний фрагмент заметки");
  await page.getByRole("button", { name: "Самостоятельный текст" }).click();
  await page.getByRole("button", { name: "Сохранить отдельно" }).click();
  expect(await page.evaluate(() => window.lastEntry)).toMatchObject({
    text: "Внешний фрагмент заметки", confirmedIndependent: true,
  });
  await expect(field).toHaveValue("В пятницу проверим кнопки редактирования");
  await page.getByRole("button", { name: "Отменить правку" }).click();
  await page.getByLabel("Вопрос").fill("Мой вопрос");
  await page.getByRole("button", { name: "[1]", exact: true }).click();
  await paste(page, "Вопрос", true);
  await expect(page.getByLabel("Вопрос")).toHaveValue("Мой вопрос");
  await page.getByRole("button", { name: "Отправить", exact: true }).click();
  expect(await page.evaluate(() => window.runs[0].input)).toMatchObject({
    text: "Мой вопрос", excerpt: "В пятницу проверим кнопки редактирования", origin: 90, continuation: 2,
  });
});

test("обычная вставка совпавшей фразы требует выбора и сохраняет самостоятельный ввод", async ({ page }) => {
  await linkedRoom(page);
  await paste(page, "Вопрос");
  await expect(page.getByLabel("Вопрос")).toHaveValue("");
  await page.getByRole("button", { name: "Самостоятельный текст" }).click();
  await page.getByLabel("Продолжить предыдущий ответ").uncheck();
  await page.getByRole("button", { name: "Отправить", exact: true }).click();
  expect(await page.evaluate(() => window.runs[0].input)).toMatchObject({
    text: "В пятницу проверим кнопки редактирования", confirmedIndependent: true, continuation: null,
  });
});

test("общая цель не принимает ссылку из чата, самостоятельную фразу можно оставить", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: "Создать набор" }).click();
  const goal = page.getByLabel("Цель", { exact: true });
  await goal.fill("Цель проекта");
  await paste(page, "Цель");
  await page.getByRole("button", { name: /Из чата/ }).click();
  await expect(page.getByRole("alert")).toHaveText("Связанный текст нельзя переносить в общие поля.");
  await expect(goal).toHaveValue("Цель проекта");
  await page.keyboard.press("Escape");
  await goal.fill("");
  await paste(page, "Цель");
  await page.getByRole("button", { name: "Самостоятельный текст" }).click();
  await expect(goal).toHaveValue("В пятницу проверим кнопки редактирования");
});

test("сохранение позиции чтения при потоке, смене чата и изменении высоты", async ({ page }) => {
  await workspace(page);
  await page.evaluate(() => {
    window.rooms[0].messages = Array.from({ length: 30 }, (_, i) => ({
      id: i + 1, role: i % 2 ? "assistant" : "user", status: "completed", evidence: [], text: "История " + i,
    }));
  });
  await question(page);
  const feed = page.locator(".conversation");
  await feed.evaluate(element => { element.scrollTop = 440; });
  const latest = page.getByRole("button", { name: "К последнему сообщению" });
  await expect(latest).toBeVisible();
  const top = () => feed.evaluate(element => Math.round(element.scrollTop));
  await page.evaluate(() => {
    window.runs[0].channel.onmessage({ type: "delta", text: "Принято." });
    window.runs[0].channel.onmessage({ type: "delta", text: "\n\n" + "Блок данных. ".repeat(200) });
  });
  await expect(page.getByText("Принято.", { exact: true })).toBeAttached();
  await page.setViewportSize({ width: 1260, height: 670 });
  await expect.poll(top).toBe(440);
  await page.getByRole("button", { name: /^Обсуждение · c/ }).click();
  await expect(page.getByLabel("Сообщения")).toBeEmpty();
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await expect(latest).toBeVisible();
  await expect.poll(top).toBe(440);
  await latest.click();
  await expect(latest).toHaveCount(0);
  await expect.poll(() => feed.evaluate(element => element.scrollHeight - element.scrollTop - element.clientHeight)).toBeLessThan(2);
});

test("поток открывает только известные цитаты и ссылки до завершения ответа", async ({ page }) => {
  await workspace(page);
  await question(page);
  await page.evaluate(() => {
    const source: Evidence = {
      id: 101, fragmentId: 84, number: 1, kind: "source", title: "Описание API",
      quote: "У каждого действия свой адрес", timeMs: null, meetingKey: null, meetingName: null, link: "https://example.org/api",
    };
    window.rooms[0].messages = [{ id: 8, role: "assistant", text: "", status: "streaming", evidence: [source] }];
    const send = window.runs[0].channel.onmessage;
    send({ type: "sources", text: [source] });
    send({ type: "delta", text: "См. [1], [контракт](https://example.org/api), [9] и [лишнюю ссылку](https://example.org/extra)." });
  });
  const messages = page.getByLabel("Сообщения");
  await expect(messages.locator(".answer-text").getByRole("button")).toHaveText(["[1]", "контракт"]);
  await messages.getByRole("button", { name: "[1]", exact: true }).click();
  await expect(page.getByRole("dialog").locator("mark")).toHaveText("У каждого действия свой адрес");
  await page.keyboard.press("Escape");
  await messages.getByRole("button", { name: "контракт" }).click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.evaluate(() => window.runs[0].channel.onmessage({ type: "restricted", text: "" }));
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(messages.getByRole("button")).toHaveCount(0);
});

test("открытый ход работы и фокус сохраняются после завершения потока", async ({ page }) => {
  await workspace(page);
  await question(page);
  await page.evaluate(() => window.runs[0].channel.onmessage({ type: "delta", text: "Готово" }));
  const summary = page.getByRole("button", { name: "Ход работы" });
  await summary.click();
  await expect(summary).toBeFocused();
  await page.evaluate(() => {
    const run = window.runs[0];
    const room = window.rooms[0];
    room.messages = [
      { id: 51, role: "user", text: run.input.text, status: "completed", evidence: [] },
      { id: 52, role: "assistant", text: "Готово", status: "completed", evidence: [] },
    ];
    run.finish(structuredClone(room));
  });
  await expect(page.locator('[data-message="52"]')).toBeVisible();
  await expect(summary).toHaveAttribute("aria-expanded", "true");
  await expect(summary).toBeFocused();
});

test("поток завершён в другом чате, возврат сохраняет позицию в длинном ответе", async ({ page }) => {
  await workspace(page);
  await question(page);
  const text = "Текст ответа. ".repeat(500);
  await page.evaluate(text => window.runs[0].channel.onmessage({ type: "delta", text }), text);
  const feed = page.locator(".conversation");
  await expect(feed).toContainText("Текст ответа");
  await expect.poll(() => feed.evaluate(element => element.scrollHeight - element.clientHeight)).toBeGreaterThan(730);
  await feed.evaluate(element => { element.scrollTop = 680; });
  await expect(page.getByRole("button", { name: "К последнему сообщению" })).toBeVisible();
  await page.getByRole("button", { name: /^Обсуждение · c/ }).click();
  await expect(page.getByLabel("Сообщения")).toBeEmpty();
  await page.evaluate(text => {
    const run = window.runs[0];
    const room = window.rooms[0];
    room.messages = [
      { id: 42, role: "user", text: run.input.text, status: "completed", evidence: [] },
      { id: 43, role: "assistant", text, status: "completed", evidence: [] },
    ];
    run.finish(structuredClone(room));
  }, text);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await expect(feed).toContainText("Текст ответа");
  await expect.poll(() => feed.evaluate(element => Math.round(element.scrollTop))).toBe(680);
});

for (const retry of [false, true]) {
  test(`возврат фокуса закрывает отозванный поток ${retry ? "повтора" : "нового вопроса"} до следующего события`, async ({ page }) => {
    await workspace(page);
    await question(page);
    if (retry) {
      await page.getByRole("button", { name: "Отменить", exact: true }).click();
      await page.getByRole("button", { name: "Повторить", exact: true }).click();
    }
    await page.evaluate(() => {
      const send = window.runs.at(-1)!.channel.onmessage;
      send({ type: "preview", text: { title: "Документ", quote: "Предварительная выдержка" } });
      send({ type: "step", text: {
        id: 1, kind: "tool", server: "server", tool: "read", params: "", status: "running",
        detail: "Проверяем источник", durationMs: null, evidenceIds: [],
      } });
    });
    const messages = page.getByLabel("Сообщения");
    await expect(messages.getByText("Предварительная выдержка")).toBeVisible();
    await messages.getByText("Ход работы").click();
    await expect(messages.getByText("Проверяем источник")).toBeVisible();
    if (retry) {
      await page.evaluate(() => window.runs.at(-1)!.channel.onmessage({ type: "delta", text: "Частичный ответ" }));
      await expect(messages.getByText("Частичный ответ")).toBeVisible();
    }
    await page.evaluate(() => {
      window.rooms[0].messages = [
        { id: 1, role: "user", text: window.runs[0].input.text, status: "completed", evidence: [] },
        { id: 2, role: "assistant", text: "", status: "restricted", evidence: [] },
      ];
      window.dispatchEvent(new Event("focus"));
    });
    await expect(messages.locator(".assistant")).toHaveCount(0);
    await page.evaluate(() => window.runs.at(-1)!.channel.onmessage({ type: "delta", text: "Запоздалый ответ" }));
    await expect(messages.getByText(/Предварительная выдержка|Проверяем источник|Частичный ответ|Запоздалый ответ/)).toHaveCount(0);
    await expect(messages).toContainText("Содержимое скрыто");
    await expect(page.getByRole("button", { name: "Отменить", exact: true })).toHaveCount(0);
  });
}

test("сбой подключения MCP оставляет закрытый ответ скрытым и ведёт к проверке сервера", async ({ page }) => {
  await workspace(page);
  await question(page);
  await page.evaluate(() => {
    const run = window.runs[0];
    run.channel.onmessage({ type: "restricted", text: "" });
    window.rooms[0].messages = [
      { id: 1, role: "user", text: run.input.text, status: "completed", evidence: [] },
      { id: 2, role: "assistant", text: "Закрытая выдержка", status: "restricted", evidence: [],
        error: "Не удалось получить ответ MCP. Проверьте подключение в настройках." },
    ];
    run.finish(window.rooms[0]);
  });
  const messages = page.getByLabel("Сообщения");
  await expect(messages).toContainText("Не удалось получить ответ MCP");
  await expect(messages).not.toContainText("Закрытая выдержка");
  await messages.getByRole("button", { name: "Настройки MCP" }).click();
  await expect(page.getByRole("tab", { name: "MCP-серверы", exact: true })).toHaveAttribute("aria-selected", "true");
});

test("поток нового ответа не сбрасывается при возврате фокуса после старого отзыва", async ({ page }) => {
  await workspace(page);
  await page.evaluate(() => {
    window.rooms[0].messages = [{ id: 3, role: "assistant", text: "", status: "restricted", evidence: [] }];
  });
  await question(page);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.evaluate(() => window.runs[0].channel.onmessage({ type: "delta", text: "Новый ответ" }));
  await expect(page.getByText("Новый ответ", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Отменить", exact: true })).toBeVisible();
});

test("уменьшение движения, списки, незакрытый код, безопасные ссылки и отзыв во время потока", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await workspace(page);
  await question(page);
  const answer = page.getByLabel("Сообщения").locator(".assistant");
  await page.evaluate(() => {
    const send = window.runs[0].channel.onmessage;
    send({ type: "delta", text: "Решение.\n\n- Проверить\n- Открыть [документ](javascript:alert)\n" });
    send({ type: "delta", text: "\n```txt\n<img src=x onerror=alert(1)>" });
    send({ type: "step", text: {
      id: 7, kind: "tool", server: "project_handbook", tool: "handbook_project", params: "Проект",
      status: "running", detail: "Ожидание", durationMs: null, evidenceIds: [],
    } });
  });
  await expect(answer.locator("ul li")).toHaveCount(2);
  await expect(answer.locator("pre code")).toHaveText("<img src=x onerror=alert(1)>");
  await expect(answer.locator("img, a")).toHaveCount(0);
  expect(await answer.evaluate(element => getComputedStyle(element).animationName)).toBe("none");
  await answer.getByText("Ход работы").click();
  await expect(answer.getByText("Ожидание")).toBeVisible();
  await page.evaluate(() => window.runs[0].channel.onmessage({ type: "step", text: {
    id: 7, kind: "tool", server: "project_handbook", tool: "handbook_project", params: "Проект",
    status: "completed", detail: "Ревизия получена", durationMs: 54, evidenceIds: [11],
  } }));
  await expect(answer.getByText("Ревизия получена")).toBeVisible();
  await expect(answer.getByText("Ожидание")).toHaveCount(0);
  await expect(answer.getByRole("button", { name: "Источник 1" })).toBeVisible();
  await page.evaluate(() => {
    window.runs[0].channel.onmessage({ type: "restricted", text: "" });
    window.runs[0].channel.onmessage({ type: "delta", text: "Устаревший фрагмент" });
  });
  await expect(answer).toHaveCount(0);
  await expect(page.getByText("Устаревший фрагмент")).toHaveCount(0);
});

test("узкое окно сохраняет доступ к чату с клавиатуры и защищает несохранённую заметку", async ({ page }) => {
  await workspace(page);
  await page.setViewportSize({ width: 720, height: 610 });
  await page.getByRole("button", { name: "Встречи", exact: true }).press("Enter");
  await page.getByRole("button", { name: /^Обсуждение · a/ }).press("Enter");
  await page.getByRole("button", { name: "Заметки", exact: true }).press("Enter");
  await page.getByLabel("Текст заметки").fill("Черновик заметки");
  await page.getByRole("button", { name: "Встречи", exact: true }).press("Enter");
  await page.getByRole("button", { name: /^Обсуждение · c/ }).press("Enter");
  await expect(page.getByRole("dialog", { name: "Сохранить изменения встречи?" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByLabel("Текст заметки")).toHaveValue("Черновик заметки");
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(720);
});

test("крестик в настройках закрывает окно, а Назад возвращает к встрече", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await button("Назад").click();
  await expect(page.getByLabel("Название встречи")).toBeVisible();
  expect(await page.evaluate(() => window.destroyed)).toBe(0);
  await button("Настройки").click();
  await expect(button("Назад")).toBeVisible();
  await page.evaluate(() => window.requestClose());
  expect(await page.evaluate(() => window.destroyed)).toBe(1);
});

test("крестик в настройках сохраняет право отменить выход и проверить черновик заметки", async ({ page }) => {
  await linkedRoom(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await page.getByLabel("Текст заметки").fill("Моя заметка");
  await button("Настройки").click();
  await choose(page, "Сводка рассуждений", "Выключена");
  await page.evaluate(() => window.requestClose());
  await button("Остаться").click();
  await expect(page.getByRole("combobox", { name: "Сводка рассуждений" })).toHaveText("Выключена");
  await page.evaluate(() => {
    window.rooms[0].messages[1] = { id: 2, role: "assistant", status: "restricted", text: "", evidence: [] };
  });
  await page.evaluate(() => window.requestClose());
  await button("Выйти без сохранения").click();
  await expect(page.getByRole("dialog", { name: "Сохранить изменения встречи?" })).toBeVisible();
  await expect(page.getByLabel("Сообщения")).toContainText("Содержимое скрыто");
  await expect(page.getByText("В пятницу проверим кнопки редактирования")).toHaveCount(0);
  expect(await page.evaluate(() => window.destroyed)).toBe(0);
  await page.getByRole("dialog").getByRole("button", { name: "Сохранить встречу" }).click();
  await expect.poll(() => page.evaluate(() => window.destroyed)).toBe(1);
  expect(await page.evaluate(() => window.lastEntry?.text)).toBe("Моя заметка");
});

test("отзыв доступа сбрасывает правку сохранённой заметки без явной ссылки на источник", async ({ page }) => {
  await workspace(page);
  await page.evaluate(() => {
    window.rooms[0].entries.push({
      id: 1, key: "old", kind: "note", quote: "Закрытая заметка", origin: null, timeMs: null, anchorSource: "old-source",
    });
  });
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await page.getByRole("button", { name: "Изменить", exact: true }).click();
  const text = page.getByLabel("Текст заметки");
  await expect(text).toHaveValue("Закрытая заметка");
  await text.fill("Закрытая заметка с правкой");
  await page.evaluate(() => {
    window.rooms[0].entries = [];
    window.dispatchEvent(new Event("focus"));
  });
  await expect(text).toHaveValue("");
  await expect(page.getByRole("button", { name: "Сохранить заметку" })).toBeDisabled();
});

test("область поиска не заполняет текст, при смене контекста сохраняется повестка и отправляется только активное поле", async ({ page }) => {
  await workspace(page);
  await page.getByLabel("Название встречи").fill("Текстовая встреча");
  await choose(page, "Где искать материалы", "Редизайн");
  await expect(page.getByLabel("Текст контекста")).toHaveValue("");
  await choose(page, "Вставить заготовку", "Редизайн");
  await expect(page.getByLabel("Текст контекста")).toHaveValue("Цель шаблона\n\nСкрытая повестка");
  await page.getByRole("button", { name: "Связать с чатом", exact: true }).click();
  await page.getByLabel("Связать с чатом").fill("Обсу");
  await page.getByRole("option", { name: /Обсуждение · a/ }).click();
  await page.getByRole("button", { name: "Вернуться к тексту", exact: true }).click();
  await expect(page.getByLabel("Текст контекста")).toHaveValue("Цель шаблона\n\nСкрытая повестка");
  await page.getByLabel("Текст контекста").fill("Собственная цель");
  await page.getByRole("button", { name: "Начать встречу" }).click();
  await expect(page.getByRole("heading", { name: "Текстовая встреча" })).toBeVisible();
  expect(await page.evaluate(() => window.rooms.at(-1))).toMatchObject({ goal: "Собственная цель", linkedKey: null });
});

test("повтор заготовки и ручная правка имени требуют подтверждения точных значений", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const context = "Цель шаблона\n\nСкрытая повестка";
  await page.evaluate(value => { window.rooms[0].goal = value; }, context);
  await page.getByLabel("Название встречи").fill("Внешний фрагмент Б");
  await choose(page, "Вставить заготовку", "Редизайн");
  await button("Начать встречу").click();
  await expect(page.getByRole("dialog")).toContainText("Внешний фрагмент Б");
  await button("Самостоятельный текст").click();
  await button("Начать встречу").click();
  await expect(page.getByRole("dialog")).toContainText("Скрытая повестка");
  await button("Самостоятельный текст").click();
  await page.getByLabel("Название встречи").fill("Другая встреча");
  await button("Начать встречу").click();
  await expect(page.getByRole("heading", { name: "Другая встреча" })).toBeVisible();
  expect(await page.evaluate(() => window.confirmations.create_meeting)).toEqual([context]);
});

test("настройки проверяют модель и сохраняют звук для следующего запуска", async ({ page }) => {
  await workspace(page);
  await page.getByLabel("Название встречи").fill("Мой черновик");
  await page.getByRole("button", { name: "Настройки", exact: true }).click();
  await page.getByRole("button", { name: "Проверить подключение" }).click();
  await choose(page, "Модель Codex", "test-1");
  await choose(page, "Уровень рассуждения", "high");
  await choose(page, "Сводка рассуждений", "Выключена");
  await page.getByRole("tab", { name: "Звук", exact: true }).click();
  await choose(page, "Системный звук", "Тестовый выход");
  await choose(page, "Длительность выделения", "30 секунд");
  await page.getByLabel("Сохранять звук").check();
  await page.getByRole("button", { name: "Сохранить", exact: true }).click();
  await expect(page.getByLabel("Название встречи")).toHaveValue("Мой черновик");
  expect(await page.evaluate(() => window.savedSettings)).toMatchObject({
    codex: { model: "test-1", effort: "high", summary: "none" },
    audio: { output: "out", lookback: 30, saveAudio: true, microphoneEnabled: false },
  });
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await page.getByRole("dialog", { name: "Оставить черновик встречи?" }).getByRole("button", { name: "Выйти без сохранения" }).click();
  await page.getByRole("button", { name: "Профиль агента" }).click();
  await expect(page.getByText(/Codex · test-1 · high/)).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Расшифровка", exact: true }).click();
  await expect(page.getByRole("combobox", { name: "Системный звук" })).toHaveText("Тестовый выход");
  await expect(page.getByRole("combobox", { name: "Длительность выделения" })).toHaveText("30 с");
});

test("проверка правки общих настроек запрашивает подтверждение конкретного совпадения", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const text = "C:/Тест/Внешний фрагмент";
  await page.evaluate(value => { window.ambiguousText = value; }, text);
  await button("Настройки").click();
  await page.getByRole("tab", { name: "Звук", exact: true }).click();
  await page.getByLabel("Каталог модели T-one").fill(text);
  await button("Сохранить").click();
  await expect(page.getByRole("dialog")).toContainText(text);
  await button("Самостоятельный текст").click();
  await button("Сохранить").click();
  await expect(page.getByLabel("Название встречи")).toBeVisible();
  expect(await page.evaluate(() => window.confirmations.save_settings)).toEqual([text]);
});

test("запуск агента требует проверки файла и явного доверия, изменение аргументов сбрасывает доверие", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await page.getByRole("tab", { name: "Агенты", exact: true }).click();
  await button("Добавить CLI").click();
  await page.getByLabel("Название агента").fill("Гость");
  await page.getByLabel("Путь к программе .exe").fill("C:/QA/local.exe");
  await button("Добавить аргумент").click();
  await page.getByLabel("Аргумент 1", { exact: true }).fill("--one");
  await expect(button("Тестовый запрос")).toBeDisabled();
  await button("Найти программу").click();
  await button("Тестовый запрос").click();
  await expect(page.getByRole("dialog")).toContainText("--one");
  expect(await page.evaluate(() => window.checkedPrograms)).toEqual([]);
  await button("Доверяю, проверить").click();
  await choose(page, "Отвечает на вопросы", "Гость");
  await page.getByLabel("Аргумент 1", { exact: true }).fill("--two");
  await expect(button("Тестовый запрос")).toBeDisabled();
  await button("Сохранить").click();
  await expect(page.getByRole("alert")).toContainText("проверьте");
  await button("Отмена").click();
  await button("Выйти без сохранения").click();
  expect(await page.evaluate(() => window.savedSettings.activeAgent)).toBe("codex");
});

test("проверенный MCP доступен в вопросе, подтверждённая цитата в аргументах отклоняется", async ({ page }) => {
  await linkedRoom(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await page.getByRole("tab", { name: "MCP-серверы", exact: true }).click();
  await button("Локальный сервер").click();
  await page.getByLabel("Название сервера").fill("test_mcp");
  await page.getByLabel("Путь к программе .exe").fill("C:/QA/server.exe");
  await button("Проверить файл").click();
  await button("Проверить").click();
  await button("Доверяю, проверить").click();
  await page.getByLabel("read_note").check();
  await button("Сохранить").click();
  await choose(page, "Инструмент MCP", /read_note/);
  await button("[1]").click();
  await paste(page, "Параметры MCP", true);
  await expect(page.getByRole("alert")).toContainText("нельзя переносить");
  expect(await page.evaluate(() => window.runs.length)).toBe(0);
  await page.keyboard.press("Escape");
  await page.getByLabel("Вопрос").fill("Найди заметку");
  await page.getByLabel("Параметры MCP").fill("[]");
  await button("Отправить").click();
  await expect(page.getByRole("alert")).toContainText("JSON");
  await page.getByLabel("Параметры MCP").fill("");
  await paste(page, "Параметры MCP", false, '{"key":"Внешний фрагмент"}');
  await button("Самостоятельный текст").click();
  await page.getByLabel("Параметры MCP").fill('{"key":"qa"}');
  await button("Отправить").click();
  await expect.poll(() => page.evaluate(() => window.runs[0]?.input.tool)).toMatchObject({
    name: "read_note", version: "v1", arguments: { key: "qa" }, confirmedIndependent: false,
  });
  await button("Отменить").click();
  await button("Повторить").click();
  await expect(page.getByRole("dialog").getByLabel("Параметры MCP")).toHaveValue("");
  await paste(page, "Параметры MCP", false, '{"key":"Внешний фрагмент"}');
  await button("Самостоятельный текст").click();
  await page.getByRole("dialog").getByLabel("Параметры MCP").fill('{"key":"retry"}');
  await button("Повторить с параметрами").click();
  await expect.poll(() => page.evaluate(() => window.runs[1]?.input)).toMatchObject({
    retry: 2, tool: { name: "read_note", version: "v1", arguments: { key: "retry" }, confirmedIndependent: false },
  });
});

const handbook: Server = {
  key: "codex-project_handbook", kind: "codex", name: "project_handbook", version: "", fingerprint: "discovered",
  environmentId: null, allowedTools: [], enabled: false, tools: [], path: "", url: "", secretEnv: "", args: [],
};

const localServer: Server = {
  ...handbook, key: "local", kind: "stdio", name: "local", version: "v1", fingerprint: "checked",
  path: "C:/QA/demo.exe", enabled: true, allowedTools: ["read_note"], tools: [{ name: "read_note", inputSchema: {} }],
};

async function manualTool(page: Page) {
  await page.evaluate(server => { window.savedSettings.servers = [server]; window.savedSettings.revision++; }, localServer);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await button("Назад").click();
  await choose(page, "Инструмент MCP", /read_note/);
}

for (const manual of [false, true]) {
  test(`вопрос с цитатой требует подтверждения только текста вопроса ${manual ? "с ручным MCP" : "без MCP"}`, async ({ page }) => {
    await linkedRoom(page);
    const button = (name: string) => page.getByRole("button", { name, exact: true });
    const text = "Внешний фрагмент вопроса";
    if (manual) {
      await manualTool(page);
      await page.getByLabel("Параметры MCP").fill('{"key":"qa"}');
    } else {
      await page.evaluate(value => { window.ambiguousText = value; }, text);
    }
    await button("[1]").click();
    await paste(page, "Вопрос", true);
    await page.getByLabel("Вопрос").fill(text);
    await button("Отправить").click();
    await expect(page.getByRole("dialog").locator("blockquote")).toHaveText(text);
    expect(await page.evaluate(() => window.runs.length)).toBe(0);
    await button("Самостоятельный текст").click();
    await expect(page.getByLabel("Вопрос")).toHaveValue(text);
    await expect(button("Убрать цитату")).toBeVisible();
    await button("Отправить").click();
    await expect.poll(() => page.evaluate(() => window.runs[0]?.input)).toMatchObject({
      text, confirmedIndependent: true, origin: 90, excerpt: "В пятницу проверим кнопки редактирования", continuation: 2,
    });
    if (manual) expect(await page.evaluate(() => window.runs[0]?.input.tool?.arguments)).toEqual({ key: "qa" });
  });
}

test("подтверждение частичной вставки MCP не подтверждает другие поля при отправке и повторе", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await manualTool(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const parameters = page.getByLabel("Параметры MCP");
  const dialog = page.getByRole("dialog", { name: "Уточните источник текста" });
  await page.getByLabel("Вопрос").fill("Найди заметку");
  for (const [index, action] of ["Отправить", "Повторить с параметрами"].entries()) {
    if (index) {
      await button("Отменить").click();
      await button("Повторить").click();
    }
    const original = "Внешний фрагмент из другого поля";
    const inserted = "Внешний фрагмент из буфера";
    const args = { nested: [original], query: inserted };
    await parameters.fill(JSON.stringify({ ...args, query: "" }));
    await parameters.press("End");
    await parameters.press("ArrowLeft");
    await parameters.press("ArrowLeft");
    await paste(page, "Параметры MCP", false, inserted);
    await button("Самостоятельный текст").click();
    await expect(parameters).toHaveValue(JSON.stringify(args));
    await button(action).click();
    await expect(dialog).toContainText(JSON.stringify(args));
    expect(await page.evaluate(() => window.runs.length)).toBe(index);
    await button("Самостоятельный текст").click();
    await button(action).click();
    await expect.poll(() => page.evaluate(i => window.runs[i]?.input.tool, index)).toMatchObject({
      confirmedIndependent: true, arguments: args,
    });
  }
});

test("ручной MCP требует отдельного подтверждения вопроса и итогового JSON при отправке и повторе", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await manualTool(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await page.getByLabel("Вопрос").fill("Внешний фрагмент вопроса");
  await page.getByLabel("Параметры MCP").fill('{"query":"Внешний фрагмент параметра"}');
  await button("Отправить").click();
  await expect(page.getByRole("dialog")).toContainText("Внешний фрагмент вопроса");
  await button("Самостоятельный текст").click();
  await button("Отправить").click();
  await expect(page.getByRole("dialog")).toContainText("Внешний фрагмент параметра");
  await button("Самостоятельный текст").click();
  await page.getByLabel("Параметры MCP").fill('{"query":"Внешний фрагмент изменён"}');
  await button("Отправить").click();
  await expect(page.getByRole("dialog")).toContainText("Внешний фрагмент изменён");
  expect(await page.evaluate(() => window.runs.length)).toBe(0);
  await button("Самостоятельный текст").click();
  await button("Отправить").click();
  await expect.poll(() => page.evaluate(() => window.runs[0]?.input)).toMatchObject({
    confirmedIndependent: true, tool: { confirmedIndependent: true, arguments: { query: "Внешний фрагмент изменён" } },
  });
  await button("Отменить").click();
  await button("Повторить").click();
  await page.getByLabel("Параметры MCP").fill('{"query":"Внешний фрагмент повтора"}');
  await button("Повторить с параметрами").click();
  await expect(page.getByRole("dialog", { name: "Уточните источник текста" })).toContainText("Внешний фрагмент повтора");
  await button("Самостоятельный текст").click();
  await button("Повторить с параметрами").click();
  await expect.poll(() => page.evaluate(() => window.runs[1]?.input)).toMatchObject({ retry: 2, tool: { confirmedIndependent: true } });
});

test("изменения доступных инструментов обновляются даже при выходе из настроек без правок", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await expect(page.getByLabel("Инструмент MCP")).toHaveCount(0);
  await page.evaluate(server => {
    window.savedSettings.servers = [server];
    window.savedSettings.revision++;
  }, localServer);
  await page.getByRole("button", { name: "Настройки", exact: true }).click();
  await page.getByRole("button", { name: "Назад", exact: true }).click();
  await page.getByRole("combobox", { name: "Инструмент MCP" }).click();
  await expect(page.getByRole("option", { name: /read_note/ })).toBeVisible();
});

test("обнаруженный Handbook можно сохранить выключенным до проверки, но нельзя включить без неё", async ({ page }) => {
  await workspace(page);
  await page.evaluate(server => { window.codexServers = [server]; }, handbook);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await page.getByRole("tab", { name: "MCP-серверы", exact: true }).click();
  await button("Загрузить из Codex").click();
  await page.getByLabel("Включён").check();
  await button("Сохранить").click();
  await expect(page.getByRole("alert")).toContainText("Проверьте");
  await page.getByLabel("Включён").uncheck();
  await button("Сохранить").click();
  await expect.poll(() => page.evaluate(() => window.savedSettings.servers)).toEqual([handbook]);
  await button("Настройки").click();
  await page.getByRole("tab", { name: "MCP-серверы", exact: true }).click();
  await expect(page.getByText(/project_handbook/)).toBeVisible();
  await expect(page.getByLabel("Включён")).not.toBeChecked();
});

test("обнаруженная замена регистрации Codex не наследует разрешений прежнего сервера", async ({ page }) => {
  await workspace(page);
  await page.evaluate(server => {
    window.codexServers = [server];
    window.savedSettings.servers = [{ ...server, enabled: true, fingerprint: "old", environmentId: "old",
      version: "v1", allowedTools: ["read_note"], tools: [{ name: "read_note", inputSchema: {} }] }];
  }, handbook);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await page.getByRole("tab", { name: "MCP-серверы", exact: true }).click();
  await button("Загрузить из Codex").click();
  await expect(page.getByRole("alert")).toContainText("Регистрация");
  await button("Проверить").click();
  await expect(page.getByLabel("Включён")).not.toBeChecked();
  await expect(page.getByLabel("read_note")).not.toBeChecked();
  await button("Сохранить").click();
  await expect.poll(() => page.evaluate(() => window.savedSettings.servers[0])).toMatchObject({
    enabled: false, fingerprint: "discovered", allowedTools: [], environmentId: null,
  });
});

test("повторная проверка локального MCP сохраняет изменённые права", async ({ page }) => {
  await workspace(page);
  await page.evaluate(server => { window.savedSettings.servers = [server]; }, localServer);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await page.getByRole("tab", { name: "MCP-серверы", exact: true }).click();
  await button("Проверить файл").click();
  await page.getByLabel("read_note").uncheck();
  await page.getByLabel("Включён").uncheck();
  await button("Проверить").click();
  await button("Доверяю, проверить").click();
  await expect(page.getByText("Проверено", { exact: true })).toBeVisible();
  await button("Сохранить").click();
  await expect.poll(() => page.evaluate(() => window.savedSettings.servers[0]))
    .toMatchObject({ enabled: false, allowedTools: [] });
});

test("локальный MCP можно выключить после ошибки повторной проверки", async ({ page }) => {
  await workspace(page);
  await page.evaluate(server => { window.savedSettings.servers = [server]; window.failCheck = true; }, localServer);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await page.getByRole("tab", { name: "MCP-серверы", exact: true }).click();
  await button("Проверить файл").click();
  await button("Проверить").click();
  await button("Доверяю, проверить").click();
  await expect(page.getByRole("alert")).toContainText("Сервер не отвечает");
  await page.getByLabel("Включён").uncheck();
  await button("Сохранить").click();
  await expect.poll(() => page.evaluate(() => window.savedSettings.servers))
    .toEqual([{ ...localServer, enabled: false }]);
});

test("изменённый профиль CLI требует отдельного подтверждения при повторе запроса", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Настройки").click();
  await page.getByRole("tab", { name: "Агенты", exact: true }).click();
  await button("Добавить CLI").click();
  await page.getByLabel("Название агента").fill("Агент");
  await page.getByLabel("Путь к программе .exe").fill("C:/QA/agent.exe");
  await button("Найти программу").click();
  await button("Тестовый запрос").click();
  await button("Доверяю, проверить").click();
  await choose(page, "Отвечает на вопросы", "Агент");
  await button("Сохранить").click();
  await question(page);
  await button("Отменить").click();
  await button("Повторить").click();
  await expect(page.getByRole("dialog")).toContainText("Профиль внешнего агента мог измениться");
  expect(await page.evaluate(() => window.runs.length)).toBe(1);
  await button("Повторить с текущим профилем").click();
  await expect.poll(() => page.evaluate(() => window.runs[1]?.input)).toMatchObject({ retry: 2, confirmCliRetry: true });
});

test("узкие настройки оставляют видимыми все элементы управления без горизонтальной прокрутки", async ({ page }) => {
  await workspace(page);
  await page.setViewportSize({ width: 720, height: 600 });
  await page.getByRole("button", { name: "Встречи", exact: true }).click();
  await page.getByRole("button", { name: "Настройки", exact: true }).click();
  await page.getByRole("button", { name: "Проверить подключение" }).click();
  await expect(page.getByText("Вход выполнен")).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(720);
});

test("снятие связи соседнего чата не теряет поток, а удаление источника прерывает его", async ({ page }) => {
  await workspace(page);
  await page.evaluate(() => {
    const [current, source] = window.rooms;
    window.rooms.push({ ...source, key: "last", name: "Предыдущий чат" });
    source.linkedKey = "last";
    source.linkedName = "Предыдущий чат";
    current.linkedKey = source.key;
    current.linkedName = source.name;
  });
  await question(page);
  const button = (name: string) => page.getByRole("button", { name });
  await page.getByRole("button", { name: /^Обсуждение · c/ }).click();
  await button("Снять связь").click();
  await expect(button("Снять связь")).toHaveCount(0);
  await page.evaluate(() => window.runs[0].channel.onmessage({ type: "delta", text: "Активный поток" }));
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await expect(page.getByText("Активный поток")).toBeVisible();
  await button("Меню чата Обсуждение · c").click();
  await button("Удалить чат").click();
  await button("Удалить чат").click();
  await page.evaluate(() => window.runs[0].channel.onmessage({ type: "delta", text: "Позднее событие" }));
  await expect(page.getByText(/Позднее событие|Активный поток/)).toHaveCount(0);
});

test("совпадение без доступного источника можно отменить или подтвердить только как самостоятельный текст", async ({ page }) => {
  await workspace(page);
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await paste(page, "Вопрос", false, "Внешний фрагмент");
  await expect(button("Отмена")).toBeVisible();
  await expect(page.getByText(/Из чата/)).toHaveCount(0);
  await button("Отмена").click();
  const field = page.getByLabel("Вопрос");
  await expect(field).toHaveValue("");
  await paste(page, "Вопрос", false, "Внешний фрагмент");
  await button("Самостоятельный текст").click();
  await expect(field).toHaveValue("Внешний фрагмент");
  await field.fill("Внешний фрагмент изменён");
  await button("Отправить").click();
  expect(await page.evaluate(() => window.runs[0]?.input.confirmedIndependent)).toBeFalsy();
});

test("после правки совпадающий текст вопроса и заметки нужно подтвердить заново", async ({ page }) => {
  await linkedRoom(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const text = "В пятницу проверим кнопки редактирования и навигацию";
  await page.evaluate(value => { window.ambiguousText = value; }, text);
  await paste(page, "Текст заметки");
  await button("Самостоятельный текст").click();
  await page.getByLabel("Текст заметки").fill(text);
  await button("Сохранить заметку").click();
  await expect(page.getByRole("dialog")).toContainText(text);
  await button("Отмена").click();
  expect(await page.evaluate(() => window.lastEntry)).toBeUndefined();
  await expect(page.getByLabel("Текст заметки")).toHaveValue(text);
  await button("Сохранить заметку").click();
  await button("Самостоятельный текст").click();
  await button("Сохранить заметку").click();
  await expect.poll(() => page.evaluate(() => window.lastEntry)).toMatchObject({ text, confirmedIndependent: true });
  await page.getByLabel("Вопрос").fill(text);
  await button("Отправить").click();
  await expect(page.getByRole("dialog")).toContainText(text);
  await button("Самостоятельный текст").click();
  await expect(page.getByLabel("Вопрос")).toHaveValue(text);
  expect(await page.evaluate(() => window.runs.length)).toBe(0);
  await button("Отправить").click();
  await expect.poll(() => page.evaluate(() => window.runs[0]?.input)).toMatchObject({ text, confirmedIndependent: true });
});

test("подтверждение названия не разрешает другой текст и не переносит скрытый контекст", async ({ page }) => {
  await workspace(page);
  await paste(page, "Название встречи", false, " Внешний фрагмент ");
  await page.getByRole("button", { name: "Самостоятельный текст" }).click();
  await paste(page, "Текст контекста", false, "Внешний фрагмент в отдельном поле");
  await page.getByRole("button", { name: "Самостоятельный текст" }).click();
  await page.getByLabel("Текст контекста").fill("Другой текст");
  await page.getByRole("button", { name: "Начать встречу" }).click();
  await expect(page.getByRole("heading", { name: "Внешний фрагмент" })).toBeVisible();
  expect(await page.evaluate(() => window.confirmations.create_meeting)).toEqual(["Внешний фрагмент"]);
});

test("повторная вставка сбрасывает подтверждение заметки, настройки передают подтверждение только для текущих полей", async ({ page }) => {
  await workspace(page);
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await page.getByRole("button", { name: /^Обсуждение · a/ }).click();
  await paste(page, "Текст заметки", false, "Внешний фрагмент");
  await button("Самостоятельный текст").click();
  await paste(page, "Текст заметки", false, " Дополнение");
  await button("Сохранить заметку").click();
  expect(await page.evaluate(() => window.lastEntry?.confirmedIndependent)).toBe(false);
  await button("Настройки").click();
  await page.getByRole("tab", { name: "Агенты", exact: true }).click();
  await button("Добавить CLI").click();
  await paste(page, "Название агента", false, "Внешний фрагмент");
  await button("Самостоятельный текст").click();
  await page.getByLabel("Путь к программе .exe").fill("C:/QA/agent.exe");
  await button("Найти программу").click();
  await button("Тестовый запрос").click();
  await button("Доверяю, проверить").click();
  await button("Сохранить").click();
  await expect.poll(() => page.evaluate(() => window.confirmations)).toMatchObject({
    inspect_agent: ["Внешний фрагмент"], check_agent: ["Внешний фрагмент"], save_settings: ["Внешний фрагмент"],
  });
});
