import { useEffect, useRef, useState } from "react";
import type { Conversation } from "../application/useConversation";
import { useReadingPosition, type ReadingPosition } from "../application/useReadingPosition";
import { evidenceOrigin, type Ask, type Evidence, type Message } from "../domain/meeting";
import { activeProfile, agentName, type Settings } from "../domain/settings";
import { meetings } from "../infrastructure/meetings";
import { Dialog } from "./Dialog";
import { AnswerText, WorkHistory } from "./Answer";
import { ConfirmDraft, usePaste } from "./Paste";
import { EmptyMark, Icon } from "./Marks";
import { sourceName, time } from "./format";

function origin(source: Evidence) {
  if (source.kind === "mcp") return "MCP";
  if (source.meetingName) return source.meetingName;
  if (source.kind === "source") return "База знаний";
  return "Встреча";
}

function toolParameters(value: string): Record<string, unknown> | null {
  try {
    const args = JSON.parse(value || "{}");
    return args && typeof args === "object" && !Array.isArray(args) ? args : null;
  } catch { return null; }
}

function argumentStrings(args: Record<string, unknown>) {
  const fields: string[] = [];
  JSON.stringify(args, (name, value) => {
    if (name) fields.push(name);
    if (typeof value === "string") fields.push(value);
    return value;
  });
  return fields;
}

function RetryDialog({ attempt, settings, close, send }: {
  attempt: NonNullable<Message["attempt"]>; settings: Settings; close: () => void;
  send: (tool?: Ask["tool"], cli?: boolean) => void;
}) {
  const transfer = usePaste();
  const [text, edit] = useState("");
  const [confirmed, confirm] = useState(false);
  const cli = attempt.agent !== "codex";
  const grant = attempt.manual ? attempt.tool : null;
  const server = grant && settings.servers.find(item => item.key === grant.serverKey && item.version === grant.version
    && item.enabled && item.allowedTools.includes(grant.tool));
  const tool = server?.tools.find(item => item.name === grant?.tool);
  const denied = attempt.agent !== settings.activeAgent || (attempt.manual && !tool);
  const args = toolParameters(text);
  async function submit() {
    if (tool && args && !confirmed && !await transfer.verify(text, () => confirm(true), argumentStrings(args))) return;
    close();
    send(server && tool && args ? { serverKey: server.key, version: server.version, name: tool.name,
      arguments: args, confirmedIndependent: confirmed } : undefined, cli);
  }
  return <Dialog title="Повторить запрос?" close={close}>
    {denied ? <p role="alert">Предыдущее подключение изменилось. Задайте новый вопрос.</p> : <>
      {cli && <p>Профиль внешнего агента мог измениться. При повторе будет использован его текущий профиль.</p>}
      {tool && <div className="fields">
        <p>Параметры {server?.name} · {tool.name} не сохраняются. Укажите их повторно.</p>
        <label>Параметры MCP<textarea value={text} placeholder="Объект JSON" readOnly={transfer.busy}
          onChange={event => { edit(event.target.value); confirm(false); }}
          onPaste={event => void transfer.paste(event, (value, independent) => { edit(value); confirm(independent); })}/></label>
        {!args && <p role="alert">Нужен объект JSON.</p>}
        <details><summary>Схема параметров</summary><pre>{JSON.stringify(tool.inputSchema, null, 2)}</pre></details>
      </div>}
    </>}
    <div className="dialog-actions">
      <button className="small-action" onClick={close}>Отмена</button>
      {!denied && <button className="primary" disabled={!args || transfer.busy} onClick={submit}>
        {cli ? "Повторить с текущим профилем" : "Повторить с параметрами"}
      </button>}
    </div>
    {transfer.dialog}
  </Dialog>;
}

export function Chat({ meetingKey, meetingName, chat, refresh, saving, position, settings, openMcp }: {
  meetingKey: string; chat: Conversation; refresh: () => Promise<void>; saving: boolean;
  meetingName: string; position: ReadingPosition;
  settings: Settings; openMcp: () => void;
}) {
  const { pending, messages, send, draft, change } = chat;
  const scope = [settings.revision, chat.access, saving].join("/");
  const transfer = usePaste(meetingKey, chat.available, scope);
  const toolTransfer = usePaste(undefined, undefined, scope);
  const reviewing = transfer.busy || toolTransfer.busy;
  const canSend = !saving && !pending && !reviewing && !chat.staleContinuation && !!(draft.text.trim() || draft.excerpt);
  const tools = settings.servers.filter(server => server.enabled).flatMap(server =>
    server.tools.filter(tool => server.allowedTools.includes(tool.name)).map(tool => ({ tool, server })));
  const [manual, select] = useState<{ key: string; text: string; confirmed?: boolean }>();
  const chosen = tools.find(({ server, tool }) => server.key + "/" + tool.name === manual?.key);
  const [retry, setRetry] = useState<number>();
  const attempt = messages.find(message => message.id === retry)?.attempt;
  useEffect(() => {
    select(undefined);
    setRetry(undefined);
  }, [settings.revision, chat.access]);
  const [opened, show] = useState<Evidence | null>(null);
  const owner = opened && messages.find(message => message.status !== "restricted" && (
    message.evidence.some(item => item.id === opened.id) || message.steps?.some(step => step.evidenceIds.includes(opened.id))
  ));
  const source = owner ? opened : null;
  const linked = source?.meetingKey && source.meetingKey !== meetingKey;
  const [error, setError] = useState("");
  const { feed, above, latest, remember } = useReadingPosition(position);
  const request = useRef(0);
  function close() {
    request.current++;
    show(null);
  }
  useEffect(() => {
    window.addEventListener("focus", close);
    return () => {
      window.removeEventListener("focus", close);
      request.current++;
    };
  }, []);

  async function open(id: number, external = false) {
    setError("");
    const token = ++request.current;
    try {
      const result = await meetings.evidence(meetingKey, id, external);
      if (token === request.current) show(result);
    } catch (cause) {
      if (token !== request.current) return;
      show(null);
      setError(String(cause));
      await refresh();
    }
  }

  async function submit() {
    if (!canSend) return;
    setError("");
    let tool: Ask["tool"];
    if (manual) {
      if (!chosen) return setError("Выберите доступный инструмент.");
      const args = toolParameters(manual.text);
      if (!args) return setError("Параметры инструмента должны быть объектом JSON.");
      if (!draft.confirmedIndependent &&
        !await transfer.verify(draft.text, () => change({ ...draft, confirmedIndependent: true }))) return;
      if (!manual.confirmed && !await toolTransfer.verify(manual.text, () => select({ ...manual, confirmed: true }), argumentStrings(args))) return;
      tool = { serverKey: chosen.server.key, version: chosen.server.version, name: chosen.tool.name,
        arguments: args, confirmedIndependent: manual.confirmed };
    }
    select(undefined);
    void send(undefined, undefined, tool);
  }

  return <section className="chat">
    <div className="conversation" ref={feed} onScroll={remember}>
      {!messages.length && <div className="feed-empty"><EmptyMark/><h3>О чём спросить {agentName(settings)}?</h3>
        <p>Введите вопрос или отправьте фрагмент из расшифровки.</p></div>}
      <ol className="messages" aria-label="Сообщения">
        {messages.map((message, index) => message.status === "restricted"
          ? <li key={message.id} data-message={message.id} className="muted">Содержимое скрыто. {message.error
            ? <>{message.error} <button className="link" disabled={saving || !!pending} onClick={openMcp}>Настройки MCP</button></>
            : "Источник изменился или доступ отозван."}</li>
          : <li key={message.role + index} data-message={message.id} className={message.role}
          data-origin={message.role === "user" && message.excerpt ? undefined :
            message.status === "streaming" || (message.status !== "completed" && message.hasDependencies) ? 0 : message.origin}>
          {message.role === "assistant" && <div className="author"><Icon name="cpu"/>{agentName(settings, message.attempt?.agent ?? (message.status === "streaming" ? settings.activeAgent : "codex"))}
            {message.attempt && <small>{message.attempt.model
              ? [message.attempt.model, message.attempt.effort].filter(Boolean).join(" · ") : "Определяется агентом"}</small>}
            {message.status === "streaming" && <span className="thinking">{message.text ? "Отвечает" : pending?.status}</span>}
          </div>}
          {message.speechTimeMs != null && <small className="clip-range">
            {message.speechSource && sourceName[message.speechSource]} · {time(message.speechTimeMs)}
            {message.speechEndMs != null && " – " + time(message.speechEndMs)}
          </small>}
          {message.excerpt && <blockquote data-origin={message.origin}>{message.excerpt}</blockquote>}
          {message.text && (message.role === "assistant"
            ? <AnswerText text={message.text} streaming={message.status === "streaming"} evidence={message.evidence} open={open}/>
            : <p>{message.text}</p>)}
          {message.status === "streaming" && !message.text && pending?.preview && <div className="evidence preview">
            <strong>{pending.preview.title}</strong><span>{pending.preview.quote}</span>
          </div>}
          {message.status !== "streaming" && message.evidence.map(item => <button key={item.id} className="evidence"
            data-origin={evidenceOrigin(item, meetingKey, message.origin)} onClick={() => void open(item.id)}>
            <strong><Icon name={item.kind === "mcp" ? "cpu" : "doc"}/>[{item.number}] {origin(item)} · {item.title}
              {item.timeMs != null && " · " + time(item.timeMs)}<Icon name="open" size={14}/></strong>
            <span>{item.quote}</span>
          </button>)}
          {message.role === "assistant" &&
            <WorkHistory steps={message.steps} evidence={message.evidence} open={open}/>}
          {(message.status === "error" || message.status === "interrupted") && <div className="retry">
            <span>{message.error || "Ответ прерван"}</span>
            {index === messages.length - 1 && <button className="small-action" disabled={saving} onClick={() => {
              if (message.attempt && (message.attempt.agent !== "codex" || message.attempt.manual)) setRetry(message.id);
              else void send(undefined, message.id);
            }}><Icon name="refresh"/>Повторить</button>}
          </div>}
        </li>)}
      </ol>
    </div>
    {above && <div className="jump"><button className="small-action" onClick={latest}><Icon name="down"/>К последнему сообщению</button></div>}
    {(error || chat.error) && <p role="alert">{error || chat.error}</p>}
    <form className="composer" onSubmit={event => { event.preventDefault(); submit(); }}>
      <div className="agent-row">
        <small className="current-agent">{activeProfile(settings)}</small>
        {tools.length > 0 && !pending && <select aria-label="Инструмент MCP" disabled={reviewing} value={manual?.key ?? ""} onChange={event =>
          select(event.target.value ? { key: event.target.value, text: "" } : undefined)}>
          <option value="">MCP · Автовыбор</option>
          {tools.map(({ server, tool }) => <option value={server.key + "/" + tool.name} key={server.key + "/" + tool.name}>
            {server.name}{server.environmentId && " · " + server.environmentId} · {tool.name}
          </option>)}
        </select>}
      </div>
      {manual && chosen && <div className="tool-arguments">
        <textarea aria-label="Параметры MCP" placeholder="Параметры MCP · объект JSON" rows={2}
          value={manual.text} readOnly={reviewing} onChange={event => select({ key: manual.key, text: event.target.value, confirmed: false })}
          onPaste={event => void toolTransfer.paste(event, (text, confirmed) => select({ ...manual, text, confirmed }))}/>
        <details><summary>Схема параметров</summary><pre>{JSON.stringify(chosen.tool.inputSchema, null, 2)}</pre></details>
      </div>}
      {chat.blocked && <small>В другом чате ещё готовится ответ.</small>}
      {!pending && chat.staleContinuation ? <div className="continuation">
        <span>Предыдущий ответ недоступен.</span>
        <button type="button" className="link" onClick={() => change({ ...draft, continuation: null })}>Подтвердить самостоятельный вопрос</button>
      </div> : chat.suggestion && <label className="continuation">
        <input type="checkbox" checked={!!chat.continuation} onChange={event => change({ ...draft, continuation: event.target.checked ? chat.suggestion : null })}/>
        Продолжить предыдущий ответ
      </label>}
      {draft.excerpt && <div className="attached" data-origin={draft.origin}>
        <blockquote>{draft.excerpt}</blockquote>
        <button type="button" className="icon-button" aria-label="Убрать цитату" onClick={() => change({ ...draft, excerpt: null, origin: null })}><Icon name="close"/></button>
      </div>}
      <textarea value={draft.text} rows={2} aria-label="Вопрос" readOnly={reviewing} placeholder={"Задайте вопрос " + agentName(settings) + "…"}
        onChange={e => change({ ...draft, text: e.target.value, confirmedIndependent: false })}
        onPaste={event => void transfer.paste(event, (text, confirmed) => change({ ...draft, text, confirmedIndependent: confirmed }),
          (excerpt, origin) => {
            if (draft.excerpt) setError("В вопросе уже есть цитата. Уберите её перед вставкой новой.");
            else change({ ...draft, excerpt, origin });
          })}
        onKeyDown={e => {
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            submit();
          }
        }}/>
      <div><small>Enter · отправить　 Shift + Enter · новая строка</small>
        {pending
          ? <button className="cancel" type="button" disabled={pending.cancelling} onClick={chat.cancel}><Icon name="stop" size={14}/>Отменить</button>
          : <button className="primary" disabled={!canSend} aria-label="Отправить"><Icon name="send" size={19}/></button>}
      </div>
    </form>
    {transfer.dialog}
    {toolTransfer.dialog}
    {chat.needsConfirmation && <ConfirmDraft text={draft.text} close={chat.dismissError}
      confirm={() => change({ ...draft, confirmedIndependent: true })}/>}
    {attempt && <RetryDialog attempt={attempt} settings={settings} close={() => setRetry(undefined)}
      send={(tool, cli) => void send(undefined, retry, tool, cli)}/>}
    {source && <Dialog title={origin(source)} close={close}>
      {linked && <div className="source-path"><Icon name="chain"/>{meetingName} → {source.meetingName}</div>}
      <h3>{linked ? (source.kind === "message" ? "Реплика" : "Заметка") + " №" + source.fragmentId : source.title}
        {source.timeMs != null && " · " + time(source.timeMs)}</h3>
      <blockquote data-origin={evidenceOrigin(source, meetingKey, owner?.origin)}><mark>{source.quote}</mark></blockquote>
      {linked && <button className="primary" onClick={close}>Вернуться в чат «{meetingName}»</button>}
      {source.kind !== "mcp" && source.link && /^https?:\/\//i.test(source.link) && <button className="primary" onClick={() => void open(source.id, true)}>
        Открыть документ <Icon name="open"/>
      </button>}
    </Dialog>}
  </section>;
}
