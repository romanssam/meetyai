import { expect, test } from "@playwright/test";
import { AnswerStream } from "../application/AnswerStream";

test("первая порция ответа раскрывается постепенно с одинаковой скоростью на разных экранах", () => {
  const text = "Пункт плана. ".repeat(500);
  const lengths = [8, 16, 32].map(interval => {
    const stream = new AnswerStream();
    stream.append(text, 0);
    let previous = "";
    for (let time = interval; time <= 128; time += interval) {
      const visible = stream.advance(time, false);
      expect(visible.startsWith(previous)).toBe(true);
      expect(visible.length).toBeGreaterThan(previous.length);
      expect(visible.length).toBeLessThan(text.length);
      previous = visible;
    }
    expect(stream.advance(260, false)).toBe(text);
    return previous.length;
  });
  expect(Math.max(...lengths) - Math.min(...lengths)).toBeLessThanOrEqual(1);
});

test("новые порции не сбрасывают показанный текст и не разделяют составные символы", () => {
  const parts = ["е\u0308", "👩🏽‍💻", "🇷🇺", "!", " "];
  const text = parts.join("");
  const prefixes = parts.map((_, index) => parts.slice(0, index + 1).join(""));
  const stream = new AnswerStream();
  stream.append(parts[0] + parts[1], 0);
  expect(stream.advance(1, false)).toBe(parts[0]);
  stream.append(parts.slice(2).join(""), 2);
  for (let time = 3; time < 260; time += 7) {
    const previous = stream.visible;
    const visible = stream.advance(time, false);
    expect(visible.startsWith(previous)).toBe(true);
    expect(prefixes).toContain(visible);
  }
  expect(stream.visible).toBe(text);
});

test("уменьшение движения и отмена сразу показывают накопленный Markdown", () => {
  const stream = new AnswerStream();
  const text = "**Заголовок**\n\n- [x] Проверить";
  stream.append(text, 0);
  expect(stream.advance(0, true)).toBe(text);
  stream.append(" протокол", 1000);
  expect(stream.advance(1001, false)).toBe(text + " ");
  expect(stream.finish()).toBe(text + " протокол");
  stream.append(".", 2000);
  expect(stream.advance(2016, false)).toBe(text + " протокол.");
});
