import { useEffect, useRef, useState, type ClipboardEvent } from "react";
import { Button } from "@ui-sdk/react/button";
import type { PasteSource } from "../domain/meeting";
import { meetings } from "../infrastructure/meetings";
import { Dialog } from "./Dialog";

const format = "application/x-meetyai-origin";
type Field = HTMLInputElement | HTMLTextAreaElement;

function writeText(data: DataTransfer, text: string, key: string, origin?: number | null) {
  if (origin != null) data.setData(format, JSON.stringify({ key, origin }));
  data.setData("text/plain", text);
}

export function copyMarkdown(text: string, key: string, origin?: number | null) {
  let written = false;
  function copy(event: globalThis.ClipboardEvent) {
    event.preventDefault();
    event.stopPropagation();
    if (!event.clipboardData) return;
    writeText(event.clipboardData, text, key, origin);
    written = true;
  }
  document.addEventListener("copy", copy, { capture: true, once: true });
  try {
    return document.execCommand("copy") && written;
  } catch {
    return false;
  } finally {
    document.removeEventListener("copy", copy, true);
  }
}

export function copyWithOrigin(event: ClipboardEvent<HTMLElement>, key: string) {
  const target = event.target;
  let owner: HTMLElement | null = null;
  let text = "";
  if (target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement) {
    owner = target.closest("[data-origin]");
    if (!owner) return;
    text = target.value.slice(target.selectionStart ?? 0, target.selectionEnd ?? 0);
  } else {
    const selection = getSelection();
    if (!selection?.rangeCount) return;
    const range = selection.getRangeAt(0);
    const parts = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("[data-origin]"))
      .filter(element => range.intersectsNode(element));
    owner = parts.findLast(element => element.contains(range.commonAncestorContainer)) ?? null;
    if (!owner && !parts.length) return;
    text = selection.toString();
  }
  if (!text) return;
  event.preventDefault();
  writeText(event.clipboardData, text, key, Number(owner?.dataset.origin) || 0);
}

type Insert = (value: string, confirmed: boolean, pasted: { text: string; confirmedIndependent: boolean }) => void;
type Choice = { source: PasteSource; select: (linked: boolean) => void };

export function ConfirmDraft({ text, close, confirm }: { text: string; close: () => void; confirm: () => void }) {
  return <Dialog title="Уточните источник текста" close={close}>
    <p>Часть текста совпадает с другим материалом. Если это цитата, вернитесь к правке и вставьте её отдельно из источника.</p>
    <blockquote data-origin={0}>{text}</blockquote>
    <p>Если вы написали весь текст самостоятельно, подтвердите это и повторите действие.</p>
    <div className="dialog-actions">
      <Button className="small-action" onClick={close}>Отмена</Button>
      <Button className="primary" data-agent-confirm="Подтвердит, что весь текст написан самостоятельно"
        onClick={() => { confirm(); close(); }}>Самостоятельный текст</Button>
    </div>
  </Dialog>;
}

export function usePaste(key?: string, allow?: (origin: number) => boolean, scope?: string) {
  const [choice, choose] = useState<Choice>();
  const [review, ask] = useState<{ text: string; confirm: () => void }>();
  const [error, setError] = useState("");
  const [checking, check] = useState(false);
  const version = useRef(0);
  useEffect(() => {
    choose(undefined);
    ask(undefined);
    check(false);
    return () => { version.current++; };
  }, [scope]);
  useEffect(() => {
    if (choice?.source.evidenceId && allow && !allow(choice.source.evidenceId)) choose(undefined);
  }, [choice, allow]);

  async function verify(text: string, confirm: () => void, fields = [text], editing?: string) {
    const current = version.current;
    check(true);
    try {
      for (const value of new Set(fields)) {
        if (!value.trim()) continue;
        const source = await meetings.checkPaste(value, key, editing);
        if (current !== version.current) return false;
        if (source) {
          ask({ text, confirm });
          return false;
        }
      }
      return true;
    } catch {
      if (current === version.current) setError("Не удалось проверить источник. Повторите действие.");
      return false;
    } finally {
      if (current === version.current) check(false);
    }
  }

  async function paste(event: ClipboardEvent<Field>, insert: Insert, link?: (text: string, origin: number) => void) {
    event.preventDefault();
    const text = event.clipboardData.getData("text/plain");
    if (!text || checking) return;
    const field = event.currentTarget;
    const { value, selectionStart, selectionEnd } = field;
    const marker = event.clipboardData.getData(format);
    function apply(origin?: number, confirmed = false) {
      choose(undefined);
      if (!field.isConnected || field.value !== value) return;
      if (origin != null) {
        if (!link) return setError("Связанный текст нельзя переносить в общие поля.");
        if (!allow?.(origin)) return setError("Источник изменился или доступ к нему закрыт.");
        return link(text, origin);
      }
      const start = selectionStart ?? value.length;
      const next = value.slice(0, start) + text + value.slice(selectionEnd ?? start);
      if (field.maxLength >= 0 && next.length > field.maxLength) return setError("Текст слишком длинный для этого поля.");
      insert(next, confirmed && next === text, { text, confirmedIndependent: confirmed });
      requestAnimationFrame(() => {
        if (field.isConnected) field.setSelectionRange(start + text.length, start + text.length);
      });
    }
    check(true);
    try {
      if (marker) {
        const data = JSON.parse(marker);
        if (!key) return setError("Связанный текст нельзя переносить в общие поля.");
        if (data?.origin === 0) return setError("Этот фрагмент нельзя переносить из исходного контекста или незавершённого ответа.");
        if (data?.key !== key || !Number.isSafeInteger(data.origin) || !data.origin) {
          return setError("Вставьте один разрешённый фрагмент в том же чате.");
        }
        return apply(data.origin);
      }
      const source = await meetings.checkPaste(text, key);
      if (source) choose({ source, select: linked => apply(linked ? source.evidenceId : undefined, true) });
      else apply();
    } catch {
      setError("Не удалось проверить источник. Вставка отменена.");
    } finally {
      check(false);
    }
  }

  const dialog = review ? <ConfirmDraft {...review} close={() => ask(undefined)}/>
    : choice ? <Dialog title="Уточните источник текста" close={() => choose(undefined)}>
    {choice.source.evidenceId === 0
      ? <p>Вставка совпадает с фрагментом другого чата. Используйте её, только если это ваш самостоятельный текст.</p>
      : <p>Вставка совпадает с фрагментом чата «{choice.source.meetingName}». Выберите происхождение текста.</p>}
    {!key && <p>В общих полях нельзя сохранять связанные цитаты.</p>}
    <div className="dialog-actions">
      {choice.source.evidenceId === 0
        ? <Button className="small-action" onClick={() => choose(undefined)}>Отмена</Button>
        : <Button className="small-action" onClick={() => choice.select(true)}>Из чата «{choice.source.meetingName}»</Button>}
      <Button className="primary" data-agent-confirm="Подтвердит, что вставленный текст написан самостоятельно"
        onClick={() => choice.select(false)}>Самостоятельный текст</Button>
    </div>
  </Dialog> : error ? <Dialog title="Вставка отменена" close={() => setError("")}>
    <p role="alert">{error}</p>
  </Dialog> : null;

  return { paste, verify, dialog, busy: checking || !!choice || !!review };
}

export function useSharedPaste() {
  const transfer = usePaste();
  const [confirmed, setConfirmed] = useState<string[]>([]);
  function approve(value: string) {
    setConfirmed(current => current.includes(value) ? current : [...current, value]);
  }
  function paste(event: ClipboardEvent<Field>, apply: (value: string) => void) {
    void transfer.paste(event, (value, independent) => {
      apply(value);
      if (independent) approve(value);
    });
  }
  function confirmedValues(...fields: string[]) {
    return fields.filter(value => value && confirmed.includes(value));
  }
  async function verifyPreparation(editing: string | undefined, ...fields: string[]) {
    for (const value of fields) {
      if (value && !confirmed.includes(value) && !await transfer.verify(value, () => approve(value), [value], editing)) return false;
    }
    return true;
  }
  function verify(...fields: string[]) {
    return verifyPreparation(undefined, ...fields);
  }
  return { ...transfer, paste, verify, verifyPreparation, confirmedValues, reset: () => setConfirmed([]) };
}
