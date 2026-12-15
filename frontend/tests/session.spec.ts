import { expect, test, type Page } from "@playwright/test";
import { choose } from "./choose";
import type { CaptureEvent as SessionEvent } from "../domain/capture";

type MockSession = { pageId: number, config: { microphone: string | null }, onEvent: { onmessage(event: SessionEvent): void } };

declare global {
  interface Window {
    mockSessions: MockSession[];
  }
}

async function openApp(page: Page, hasDevices = true, microphoneWarning = "", duplicateOutputs = false) {
  await page.addInitScript(({ available, warning, duplicates }) => {
    window.mockSessions = [];
    Object.defineProperty(window, "__TAURI_INTERNALS__", { value: {
      transformCallback: () => 1,
      invoke: async (command: string, args: MockSession) => {
        if (command === "devices") return {
          pageId: 12,
          outputs: available ? (duplicates ? [{ id: "device-A-matching", name: "Наушники" }, { id: "device-B-matching", name: "Наушники" }] : [{ id: "out", name: "Тестовые наушники" }]) : [],
          inputs: available && !warning ? [{ id: "mic", name: "Тестовый вход" }] : [],
          warnings: warning ? [warning] : [],
        };
        if ((command === "start_session" || command === "stop_session") && args.pageId !== 12) throw Error("Неверная страница");
        if (command === "start_session") window.mockSessions.push(args);
        if (command === "stop_session") window.mockSessions.at(-1)?.onEvent.onmessage({ type: "status", state: "stopped", message: "" });
        if (command !== "start_session" && command !== "stop_session") throw Error(command);
      },
    } });
  }, { available: hasDevices, warning: microphoneWarning, duplicates: duplicateOutputs });
  await page.goto("/");
}

test("отказ перечислить входы предупреждает пользователя и оставляет доступным захват наушников", async ({ page }) => {
  const warning = "Микрофон недоступен. Проверьте разрешение Windows.";
  await openApp(page, true, warning);
  await expect(page.getByText(warning)).toBeVisible();
  await choose(page, "Системный звук", "Тестовые наушники");
  await page.getByRole("button", { name: "Начать" }).click();
  await expect.poll(() => page.evaluate(() => window.mockSessions.length)).toBe(1);
  expect(await page.evaluate(() => window.mockSessions[0].config)).toMatchObject({ microphone: null, output: "out" });
});

async function send(page: Page, event: SessionEvent, session = 0) {
  await page.evaluate(({ event, session }) => window.mockSessions[session].onEvent.onmessage(event), { event, session });
}

test("без устройств окно открывается с закрытым захватом", async ({ page }) => {
  await openApp(page, false);
  await expect(page.getByRole("heading", { name: "Живая расшифровка" })).toBeVisible({ timeout: 2000 });
  await expect(page.getByRole("button", { name: "Начать", exact: true })).toBeDisabled();
  await expect(page.getByLabel("Включить микрофон")).not.toBeChecked();
  await expect(page.getByRole("button", { name: "Обновить устройства" })).toBeEnabled();
  expect(await page.evaluate(() => window.mockSessions.length)).toBe(0);
});

test("черновики, клавиши, остановка и новый сеанс", async ({ page }) => {
  await openApp(page);
  await choose(page, "Системный звук", "Тестовые наушники");
  await page.getByRole("switch", { name: "Включить микрофон" }).press("Space");
  await expect(page.getByLabel("Включить микрофон")).toBeChecked();
  await expect(page.getByRole("button", { name: "Начать" })).toBeDisabled();
  await choose(page, "Вход микрофона", "Тестовый вход");
  await choose(page, "Длительность выделения", "30 с");
  await page.getByRole("button", { name: "Начать" }).click();
  await expect.poll(() => page.evaluate(() => window.mockSessions.length)).toBe(1);
  expect(await page.evaluate(() => window.mockSessions[0].config)).toMatchObject({ output: "out", microphone: "mic", lookback: 30 });
  await send(page, { type: "status", state: "running", message: "" });
  await send(page, { type: "manual", open: true, atMs: 600 });
  await expect(page.getByText("Интервал открыт с 00:00,6")).toBeVisible();
  const feed = page.getByLabel("Лента реплик");
  const system = { type: "line", id: 1, source: "system", finalText: false } as const;
  await send(page, { ...system, text: "начнём" });
  await expect(feed.getByText("начнём", { exact: true })).toBeVisible();
  await send(page, { ...system, source: "microphone", text: "слышу" });
  await send(page, { ...system, text: "начнём проверку" });
  await expect(feed.getByRole("listitem")).toHaveCount(2);
  await expect(feed.getByText("слышу", { exact: true })).toBeVisible();
  await expect(feed.getByText("начнём проверку")).toBeVisible();
  await send(page, { ...system, text: "начинаем проверку", finalText: true });
  await send(page, { ...system, source: "microphone", text: "слышу тебя", finalText: true });
  await send(page, { type: "manual", open: false, atMs: 3100 });
  await send(page, { type: "selection", id: 8, source: "system", startMs: 600, endMs: 3100, text: "проверку" });
  await send(page, { type: "selection", id: 8, source: "microphone", startMs: 600, endMs: 3100, text: "слышу тебя" });
  const clips = page.getByRole("list", { name: "Выделенные фрагменты" });
  await expect(clips.getByText("00:00,6 – 00:03,1")).toHaveCount(2);
  await expect(clips.getByText("проверку", { exact: true })).toBeVisible();
  await expect(feed.getByRole("listitem")).toHaveCount(2);
  await send(page, { ...system, id: 2, text: "" });
  await expect(feed.getByRole("listitem")).toHaveCount(2);
  await send(page, { ...system, id: 2, text: "вторая фраза" });
  await expect(feed.getByRole("listitem")).toHaveCount(3);
  await page.getByRole("button", { name: "Остановить" }).click();
  await expect(page.getByText("Захват остановлен")).toBeVisible();
  await send(page, { ...system, id: 2, text: "опоздавшее событие" });
  await expect(feed.getByText("вторая фраза")).toBeVisible();
  await page.getByRole("switch", { name: "Включить микрофон" }).press("Space");
  await expect(page.getByLabel("Включить микрофон")).not.toBeChecked();
  await page.getByRole("button", { name: "Начать" }).click();
  await expect.poll(() => page.evaluate(() => window.mockSessions.length)).toBe(2);
  expect(await page.evaluate(() => window.mockSessions[1].config.microphone)).toBeNull();
  await send(page, { ...system, id: 2, text: "старое событие" });
  await expect(feed.getByRole("listitem")).toHaveCount(0);
  await expect(clips).toHaveCount(0);
  await send(page, { type: "status", state: "error", message: "Ctrl+Alt+F9 уже занято. Освободите сочетание." }, 1);
  await expect(page.getByText("Ctrl+Alt+F9 уже занято. Освободите сочетание.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Начать" })).toBeEnabled();
  await page.reload();
  await expect(feed.getByRole("listitem")).toHaveCount(0);
  await expect(page.getByLabel("Включить микрофон")).not.toBeChecked();
});

test("у выходов с одинаковым именем различимы метки и ID", async ({ page }) => {
  await openApp(page, true, "", true);
  await page.getByRole("combobox", { name: "Системный звук" }).click();
  const output = page.getByRole("listbox");
  await expect(output.getByRole("option")).toHaveCount(3);
  const names = await output.getByRole("option").allTextContents();
  expect(names.slice(1)).toEqual(["Наушники · A-matching", "Наушники · B-matching"]);
  await output.getByRole("option", { name: names[2], exact: true }).click();
  await page.getByRole("button", { name: "Начать", exact: true }).click();
  expect(await page.evaluate(() => window.mockSessions[0].config)).toMatchObject({ output: "device-B-matching", microphone: null });
});
