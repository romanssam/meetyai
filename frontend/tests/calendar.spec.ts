import { expect, test, type Page } from "@playwright/test";
import { workspace } from "./workspace";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });

async function planned(page: Page) {
  await workspace(page);
  await page.getByLabel("Название встречи").waitFor();
  await page.evaluate(() => {
    const day = new Date();
    day.setDate(day.getDate() + 8);
    for (const hour of [15, 13, 12, 14]) {
      day.setHours(hour, 0, 0, 0);
      window.rooms.push({
        ...structuredClone(window.rooms[0]), phase: "planned", placement: "timed",
        key: "p" + hour, name: "План " + hour, planStartMs: day.getTime(), planEndMs: day.getTime() + 3600000,
        zone: Intl.DateTimeFormat().resolvedOptions().timeZone, callUrl: "https://call.example.test/team?invite=local",
      });
    }
    window.dispatchEvent(new Event("focus"));
  });
  await expect(page.locator(".upcoming-item strong")).toHaveText(["План 12", "План 13", "План 14"]);
}

test("ближайшие планы открывают неделю с выделением, старт и финиш сохраняют исходный слот", async ({ page }) => {
  await planned(page);
  await expect(page.locator(".sidebar")).not.toContainText("План");
  const start = await page.evaluate(() => window.rooms.find(m => m.key === "p13")!.planStartMs);
  await page.locator(".upcoming-item").nth(1).click();
  const card = page.locator('.calendar-selected[data-key="p13"]');
  await expect(card).toBeInViewport();
  await expect(page.locator(".calendar-panel")).toContainText("call.example.test");
  await expect(page.locator(".calendar-panel")).not.toContainText("invite=");
  expect(await page.evaluate(() => window.openedLinks)).toEqual([]);
  await button(page, "Перейти на созвон").click();
  expect(await page.evaluate(() => window.openedLinks)).toEqual(["p13"]);
  await button(page, "Начать встречу").click();
  await expect(page.locator(".room-head h1")).toHaveText("План 13");
  await expect(page.locator(".sidebar")).toContainText("План 13");
  await button(page, "Завершить встречу").click();
  await button(page, "Открыть в календаре").click();
  await expect(card).toBeInViewport();
  await expect(page.locator(".calendar-panel")).toContainText("Факт");
  await button(page, "Открыть чат").click();
  await expect(page.locator(".room-head h1")).toHaveText("План 13");
  const state = await page.evaluate(() => window.rooms.filter(m => m.name === "План 13"));
  expect(state).toMatchObject([{ key: "p13", planStartMs: start, phase: "finished" }]);
  expect(await page.evaluate(() => window.runs.length)).toBe(0);
});

test("спонтанный чат, старт с сохранением заметки и независимое завершение двух встреч", async ({ page }) => {
  await workspace(page);
  await page.getByLabel("Название встречи").fill("Разбор");
  await button(page, "Открыть чат").click();
  await expect(page.locator(".room-head h1")).toHaveText("Разбор");
  await expect(page.locator(".unfinished")).toHaveCount(0);
  expect(await page.evaluate(() => window.rooms.at(-1))).toMatchObject({ phase: "chat", placement: "none", startedMs: null });
  await page.getByLabel("Текст заметки").fill("Договорённости");
  await button(page, "Начать встречу в этом чате").click();
  await page.locator(".sheet").getByText("Сохранить встречу").click();
  await expect(page.locator(".unfinished")).toContainText("1");
  await button(page, "Новая встреча").click();
  await page.getByLabel("Название встречи").fill("Вторая");
  await button(page, "Начать встречу").click();
  await button(page, "Незавершённые встречи · 2").click();
  await page.locator(".unfinished-list > div").filter({ hasText: "Разбор" }).getByText("Перейти").click();
  await expect(page.locator(".room-head h1")).toHaveText("Разбор");
  await expect(page.locator(".notes")).toContainText("Договорённости");
  await button(page, "Незавершённые встречи · 2").click();
  await page.locator(".unfinished-list > div").filter({ hasText: "Вторая" }).getByText("Завершить").click();
  await expect(page.locator(".unfinished")).toContainText("1");
  await button(page, "Завершить встречу").click();
  await expect(page.locator(".unfinished")).toHaveCount(0);
  expect(await page.evaluate(() => window.rooms.slice(2).map(m => m.phase))).toEqual(["finished", "finished"]);
});

test("панель предупреждает о потере правок, сохраняет изменения только по команде", async ({ page }) => {
  await workspace(page);
  await button(page, "Календарь").click();
  await button(page, "Создать встречу").click();
  const panel = page.locator(".calendar-panel");
  await panel.getByLabel("Название встречи").fill("Сверка");
  await panel.getByLabel("Текст контекста").fill("Уточнить вопросы");
  await panel.getByLabel("Новая заметка").fill("Число участников");
  await panel.getByLabel("Новый текстовый материал").fill("План работ");
  await panel.getByLabel("Ссылка на созвон").fill("https://call.example.test/path");
  await page.keyboard.press("Escape");
  await expect(page.getByText("Отменить изменения?")).toBeVisible();
  await button(page, "Продолжить редактирование").click();
  await page.evaluate(() => window.requestClose());
  await button(page, "Продолжить редактирование").click();
  await button(page, "Главная").click();
  await button(page, "Продолжить редактирование").click();
  await expect(page.locator(".calendar-footer")).not.toContainText("Черновики");
  await expect(panel.getByLabel("Текст контекста")).toHaveValue("Уточнить вопросы");
  await button(page, "Сохранить").click();
  await expect(panel.locator("h2").filter({ hasText: "Сверка" })).toBeVisible();
  await button(page, "Изменить встречу").click();
  await panel.getByLabel("Текст контекста").fill("Уточнить цели");
  await button(page, "Сохранить").click();
  await button(page, "Начать встречу").click();
  await expect(page.locator(".notebook")).toContainText("Уточнить цели");
  await expect(page.locator(".notebook")).toContainText("План работ");
  await expect(page.locator(".notebook > .notes")).toContainText("Число участников");
  expect(await page.evaluate(() => [window.destroyed, window.rooms.length])).toEqual([0, 3]);
});

test("ручное назначение и снятие даты сохраняют чат, удаление требует подтверждения", async ({ page }) => {
  await workspace(page);
  await button(page, "Меню чата Обсуждение · a").click();
  await button(page, "Назначить дату").click();
  await expect(page.locator(".calendar-panel").getByLabel("Название встречи")).toHaveValue("Обсуждение");
  await button(page, "Сохранить").click();
  await expect(page.locator('.calendar-event[data-key="a"]')).toBeVisible();
  await button(page, "Убрать из расписания").click();
  await expect(page.locator('.calendar-event[data-key="a"]')).toHaveCount(0);
  await button(page, "Без даты · 2").click();
  await page.locator(".calendar-list button").first().click();
  await button(page, "Удалить встречу и чат").click();
  await button(page, "Отмена").click();
  expect(await page.evaluate(() => window.rooms[0])).toMatchObject({ key: "a", phase: "chat", placement: "undated" });
  await button(page, "Удалить встречу и чат").click();
  await button(page, "Удалить").click();
  await expect(page.locator(".calendar-panel")).toBeHidden();
  expect(await page.evaluate(() => window.rooms.map(m => m.key))).toEqual(["c"]);
});

test("минимальное окно, все виды и подтверждение сохранения в UI SDK", async ({ page }) => {
  await workspace(page, "/frontend/tests/agent.html");
  await page.setViewportSize({ width: 600, height: 540 });
  await button(page, "Календарь").click();
  for (const [name, view] of [["Месяц", "dayGridMonth"], ["День", "timeGridDay"], ["Неделя", "timeGridWeek"]]) {
    await button(page, name).click();
    await expect(page.locator(".calendar-grid")).toHaveAttribute("data-view", view);
    await expect(page.locator(".calendar-toolbar")).toBeInViewport({ ratio: 1 });
  }
  await button(page, "Создать встречу").click();
  await page.locator(".calendar-panel").getByLabel("Название встречи").fill("План");
  await expect(button(page, "Сохранить")).toBeInViewport({ ratio: 1 });
  const denied = await page.evaluate(() => window.agent.act({ steps: [{ ref: "Сохранить", action: "press" }] }));
  expect(denied.error?.message).toContain("The person said no");
  expect(await page.evaluate(() => window.rooms.length)).toBe(2);
  await button(page, "Отмена").click();
  await button(page, "Отменить изменения").click();
  await expect(page.locator(".calendar-panel")).toBeHidden();
  await expect(page.locator(".calendar-footer")).not.toContainText("Черновики");
  await button(page, "Создать встречу").click();
  await expect(page.locator(".calendar-panel").getByLabel("Название встречи")).toHaveValue("");
  const field = page.locator(".calendar-panel").getByLabel("Название встречи");
  await field.fill("Временный текст");
  await field.fill("");
  await page.keyboard.press("Escape");
  await expect(page.locator(".calendar-panel")).toBeHidden();
  await button(page, "Создать встречу").click();
  await field.fill("Не сохранять");
  await button(page, "Закрыть панель").click();
  await button(page, "Отменить изменения").click();
  await expect(page.locator(".calendar-panel")).toBeHidden();
  expect(await page.evaluate(() => window.rooms.length)).toBe(2);
});

test("мышь выделяет полтора часа и меняет слот, Escape и ошибка записи возвращают время", async ({ page }) => {
  await workspace(page);
  await button(page, "Календарь").click();
  const grid = page.locator(".calendar-grid");
  const tick = grid.locator('.calendar-tick[data-time="14:00:00"]');
  await expect(tick).toBeInViewport();
  await tick.hover();
  const origin = (await tick.boundingBox())!;
  const endTick = (await grid.locator('.calendar-tick[data-time="15:30:00"]').boundingBox())!;
  const x = origin.x + origin.width + 38;
  const y = origin.y + 4;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x, endTick.y - 6, { steps: 10 });
  await page.mouse.up();
  await page.locator(".calendar-panel").getByLabel("Название встречи").fill("Ревью");
  await button(page, "Сохранить").click();
  await expect(page.locator(".calendar-panel")).toContainText("14:00 – 15:30");
  await button(page, "Закрыть панель").click();
  const card = grid.locator(".calendar-event");
  await expect(card).toHaveCount(1);
  const start = () => page.evaluate(() => window.rooms.at(-1)!.planStartMs!);
  const end = () => page.evaluate(() => window.rooms.at(-1)!.planEndMs!);
  const initial = await start();

  async function drag(resize = false, cancel = false) {
    await card.hover();
    const box = (await card.boundingBox())!;
    const x = box.x + box.width / 2;
    const y = box.y + (resize ? box.height - 2 : 12);
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x, y + (endTick.y - origin.y) / 3, { steps: 12 });
    if (cancel) await page.keyboard.press("Escape");
    await page.mouse.up();
  }
  await drag();
  await expect.poll(start).toBe(initial + 1800000);
  await expect.poll(end).toBe(initial + 7200000);
  await expect(card).toContainText("14:30–16:00");
  await drag(true);
  await expect.poll(end).toBe(initial + 9000000);
  await expect(card).toContainText("14:30–16:30");
  await drag(false, true);
  await expect(page.locator(".calendar-notice")).toContainText("отменён");
  await expect(card).toContainText("14:30–16:30");
  await page.evaluate(() => { window.failMove = true; });
  await drag();
  await expect(page.locator(".calendar-notice")).toContainText("Не удалось");
  await expect(card).toContainText("14:30–16:30");
  expect(await start()).toBe(initial + 1800000);
  expect(await end()).toBe(initial + 9000000);
});

test("конфликт версии сохраняет ввод и требует явного переноса правок", async ({ page }) => {
  await planned(page);
  await page.locator(".upcoming-item").first().click();
  await button(page, "Изменить встречу").click();
  await page.locator(".calendar-panel").getByLabel("Текст контекста").fill("Уточнить смету");
  await page.evaluate(() => {
    const plan = window.rooms.find(item => item.key === "p12")!;
    plan.revision++;
    plan.name = "Смета";
    window.dispatchEvent(new Event("focus"));
  });
  await expect(button(page, "Сохранить")).toBeDisabled();
  await button(page, "Перенести мои правки").click();
  await expect(page.locator(".calendar-panel").getByLabel("Название встречи")).toHaveValue("Смета");
  await button(page, "Сохранить").click();
  await expect(page.locator(".calendar-details")).toContainText("Уточнить смету");
  await button(page, "Удалить план").click();
  await button(page, "Удалить").click();
  await expect(page.locator(".calendar-panel")).toBeHidden();
  expect(await page.evaluate(() => window.rooms.some(m => m.key === "p12"))).toBe(false);
});

test("в месяце можно раскрыть пересечения и выбрать последнюю из двадцати встреч", async ({ page }) => {
  await workspace(page);
  await page.getByLabel("Название встречи").waitFor();
  await page.evaluate(() => {
    const noon = new Date().setHours(12, 0, 0, 0);
    for (let i = 1; i <= 20; i++) window.rooms.push({
      ...structuredClone(window.rooms[0]), key: "key" + i, phase: "planned", placement: "timed", name: "Разбор " + i,
      planStartMs: noon, planEndMs: noon + 3600000, zone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    });
  });
  await page.setViewportSize({ width: 600, height: 540 });
  await button(page, "Календарь").click();
  await button(page, "Месяц").click();
  await page.locator(".calendar-more").first().click();
  const cards = page.locator(".calendar-overflow .calendar-event");
  await expect(cards).toHaveCount(20);
  const title = await cards.last().locator("b").innerText();
  await cards.last().click();
  await expect(page.locator(".calendar-details h2")).toHaveText(title);
  await expect(page.locator(".calendar-overflow")).toBeHidden();
});

test("календарь блокирует правки до ответа на проверку введённого текста", async ({ page }) => {
  await workspace(page);
  await button(page, "Календарь").click();
  await button(page, "Создать встречу").click();
  await page.locator(".calendar-panel").getByLabel("Название встречи").fill("Обсуждение сметы");
  await page.evaluate(() => { window.holdPaste = true; });
  await button(page, "Сохранить").click();
  await page.waitForFunction(() => !!window.continuePaste);
  await expect(page.locator(".calendar-edit")).toHaveJSProperty("inert", true);
  await button(page, "Закрыть панель").click();
  await expect(page.locator(".calendar-panel")).toBeVisible();
  await page.evaluate(() => { window.holdPaste = false; window.continuePaste?.(); });
  await expect(page.locator(".calendar-details h2")).toHaveText("Обсуждение сметы");
});

test("после конфликта старта и завершения приложение получает актуальные версии", async ({ page }) => {
  await planned(page);
  await page.locator(".upcoming-item").first().click();
  await expect(page.locator(".calendar-details h2")).toHaveText("План 12");
  await page.evaluate(() => { window.rooms.find(m => m.key === "p12")!.revision++; });
  await button(page, "Начать встречу").click();
  await expect(page.locator(".room-error")).toContainText("Версия устарела");
  await button(page, "Начать встречу").click();
  await expect(page.locator(".room-head h1")).toHaveText("План 12");
  await page.evaluate(() => { window.rooms.find(m => m.key === "p12")!.revision++; });
  await button(page, "Завершить встречу").click();
  await expect(page.locator(".room-error")).toContainText("Версия устарела");
  await button(page, "Завершить встречу").click();
  await expect(page.locator(".unfinished")).toHaveCount(0);
});
