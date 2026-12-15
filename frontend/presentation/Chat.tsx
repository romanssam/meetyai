import { useEffect, useRef, useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Checkbox } from "@ui-sdk/react/checkbox";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Popover, PopoverContent, PopoverTrigger } from "@ui-sdk/react/popover";
import { Textarea } from "@ui-sdk/react/textarea";
import type { Conversation } from "../application/useConversation";
import { useReadingPosition, type ReadingPosition } from "../application/useReadingPosition";
import { evidenceOrigin, type Ask, type Evidence, type Message } from "../domain/meeting";
import { activeProfile, agentName, type Settings, type Tool } from "../domain/settings";
import { meetings } from "../infrastructure/meetings";
import { Choice } from "./Choice";
import { Dialog } from "./Dialog";
import { AnswerText, WorkHistory } from "./Answer";
import { ConfirmDraft, copyMarkdown, usePaste } from "./Paste";
import { Icon } from "./Marks";
import { sourceName, time } from "./format";

function origin(source: Evidence) {
  if (source.kind === "mcp") return "MCP";
  if (source.meetingName) return source.meetingName;
  if (source.kind === "source") return "База знаний";
  return "Встреча";
}

function CopyAnswer({ message, meetingKey }: { message: Message; meetingKey: string }) {
  const [result, setResult] = useState<"ok" | "failed">();
  const timer = useRef<number>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  function copy() {
    clearTimeout(timer.current);
    const copied = copyMarkdown(message.text, meetingKey, message.origin);
    setResult(copied ? "ok" : "failed");
    timer.current = window.setTimeout(() => setResult(undefined), copied ? 1800 : 4000);
  }
  return <>
    <Button className="copy-answer" data-copied={result === "ok"} onClick={copy}
      title="Скопировать весь ответ в Markdown" data-agent-confirm="Запишет весь ответ в буфер обмена в формате Markdown">
      <Icon name={result === "ok" ? "check" : "copy"}/>
      <span aria-live="polite">{result === "ok" ? "Скопировано" : "Копировать"}</span>
    </Button>
    {result === "failed" && <span role="alert">Не удалось скопировать ответ. Проверьте доступ к буферу обмена.</span>}
  </>;
}

function AnswerActions({ message, meetingKey, open }: {
  message: Message; meetingKey: string; open: (id: number) => Promise<void>;
}) {
  return <div className="answer-actions">
    {message.status === "completed" && message.text.trim() && <CopyAnswer message={message} meetingKey={meetingKey}/>}
    {message.status !== "streaming" && message.evidence.length > 0 && <Collapsible className="sources">
      <CollapsibleTrigger><Icon name="layers"/>Источники · {message.evidence.length}<Icon name="chevron" size={14}/></CollapsibleTrigger>
      <CollapsiblePanel>
        <div className="source-list">
          {message.evidence.map(item => <Button key={item.id} className="evidence"
            data-origin={evidenceOrigin(item, meetingKey, message.origin)} onClick={() => open(item.id)} pendingAnnouncement="Открываем источник">
            <strong><Icon name={item.kind === "mcp" ? "cpu" : "doc"}/>[{item.number}] {origin(item)} · {item.title}
              {item.timeMs != null && " · " + time(item.timeMs)}<Icon name="open" size={14}/></strong>
            <span>{item.quote}</span>
          </Button>)}
        </div>
      </CollapsiblePanel>
    </Collapsible>}
    <WorkHistory steps={message.steps} evidence={message.evidence} open={open}/>
  </div>;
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

function ToolSchema({ tool }: { tool: Tool }) {
  return <Collapsible>
    <CollapsibleTrigger>Схема параметров</CollapsibleTrigger>
    <CollapsiblePanel><pre>{JSON.stringify(tool.inputSchema, null, 2)}</pre></CollapsiblePanel>
  </Collapsible>;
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
        <Field>
          <FieldLabel>Параметры MCP</FieldLabel>
          <Textarea value={text} placeholder="Объект JSON" readOnly={transfer.busy}
            onValueChange={value => { edit(value); confirm(false); }}
            onPaste={event => void transfer.paste(event, (value, independent) => { edit(value); confirm(independent); })}/>
        </Field>
        {!args && <p role="alert">Нужен объект JSON.</p>}
        <ToolSchema tool={tool}/>
      </div>}
    </>}
    <div className="dialog-actions">
      <Button className="small-action" onClick={close}>Отмена</Button>
      {!denied && <Button className="primary" disabled={!args || transfer.busy} onClick={submit}
        data-agent-confirm="Повторно отправит запрос с текущим профилем и параметрами" pendingAnnouncement="Проверяем параметры">
        {cli ? "Повторить с текущим профилем" : "Повторить с параметрами"}
      </Button>}
    </div>
    {transfer.dialog}
  </Dialog>;
}

export function Chat({ meetingKey, meetingName, chat, refresh, saving, position, settings, openMcp, openProfile }: {
  meetingKey: string; chat: Conversation; refresh: () => Promise<void>; saving: boolean;
  meetingName: string; position: ReadingPosition;
  settings: Settings; openMcp: () => void; openProfile: () => void;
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
  const lastAttempt = messages.at(-1)?.attempt;
  const reviewRetry = lastAttempt && (lastAttempt.agent !== "codex" || lastAttempt.manual);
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
  const question = useRef<HTMLTextAreaElement>(null);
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
      {!messages.length && <div className="feed-empty"><Icon name="wave" size={30}/><h3>О чём спросить {agentName(settings)}?</h3>
        <p>Введите вопрос или отправьте фрагмент из расшифровки.</p>
        {!draft.text && !draft.excerpt && !manual && !reviewing && <div className="prompt-list">
          {["Составь повестку встречи", "Какие вопросы стоит обсудить?"].map(text =>
            <Button key={text} className="small-action" onClick={() => {
              change({ ...draft, text, confirmedIndependent: false });
              question.current?.focus();
            }}>{text}<Icon name="next" size={14}/></Button>)}
        </div>}
      </div>}
      <ol className="messages" aria-label="Сообщения">
        {messages.map((message, index) => message.status === "restricted"
          ? <li key={message.id} data-message={message.id} className="muted">Содержимое скрыто. {message.error
            ? <>{message.error} <Button className="link" disabled={saving || !!pending} onClick={openMcp}>Настройки MCP</Button></>
            : "Источник изменился или доступ отозван."}</li>
          : <li key={message.role + index} data-message={message.id} className={message.role}
          data-origin={message.role === "user" && message.excerpt ? undefined :
            message.status === "streaming" || (message.status !== "completed" && message.hasDependencies) ? 0 : message.origin}>
          {message.role === "assistant" && <div className="author"><Icon name="wave" size={18}/>{agentName(settings, message.attempt?.agent ?? (message.status === "streaming" ? settings.activeAgent : "codex"))}
            {message.attempt && <small>{message.attempt.model
              ? [message.attempt.model, message.attempt.effort].filter(Boolean).join(" · ") : "Определяется агентом"}</small>}
            {message.status === "streaming" && <span className="thinking">{message.text ? "Отвечает" : pending?.status}</span>}
          </div>}
          {message.speechTimeMs != null && <small className="clip-range">
            {message.speechSource && sourceName[message.speechSource]} · {time(message.speechTimeMs)}
            {message.speechEndMs != null && " – " + time(message.speechEndMs)}
          </small>}
          {message.excerpt && <blockquote data-origin={message.origin}>{message.excerpt}</blockquote>}
          {message.text && <AnswerText text={chat.reveal?.id === message.id ? chat.reveal.text : message.text}
            streaming={message.status === "streaming" || chat.reveal?.id === message.id}
            evidence={message.role === "assistant" ? message.evidence : []} open={open}/>}
          {message.status === "streaming" && !message.text && pending?.preview && <div className="evidence preview">
            <strong>{pending.preview.title}</strong><span>{pending.preview.quote}</span>
          </div>}
          {message.role === "assistant" && <AnswerActions message={message} meetingKey={meetingKey} open={open}/>}
          {(message.status === "error" || message.status === "interrupted") && <div className="retry">
            <span>{message.error || "Ответ прерван"}</span>
            {index === messages.length - 1 && <Button className="small-action" disabled={saving}
              data-agent-confirm={reviewRetry ? undefined : "Повторит запрос к агенту"}
              onClick={() => reviewRetry ? setRetry(message.id) : void send(undefined, message.id)}>
              <Icon name="refresh"/>Повторить
            </Button>}
          </div>}
        </li>)}
      </ol>
    </div>
    {above && <div className="jump"><Button className="small-action" onClick={latest}><Icon name="down"/>К последнему сообщению</Button></div>}
    {(error || chat.error) && <p role="alert">{error || chat.error}</p>}
    <form className="composer" onSubmit={event => { event.preventDefault(); submit(); }}>
      {manual && chosen && <div className="tool-arguments">
        <Textarea aria-label="Параметры MCP" placeholder="Параметры MCP · объект JSON" rows={2}
          value={manual.text} readOnly={reviewing} onValueChange={text => select({ key: manual.key, text, confirmed: false })}
          onPaste={event => void toolTransfer.paste(event, (text, confirmed) => select({ ...manual, text, confirmed }))}/>
        <ToolSchema tool={chosen.tool}/>
      </div>}
      {chat.blocked && <small>В другом чате ещё готовится ответ.</small>}
      {!pending && chat.staleContinuation && <div className="continuation">
        <span>Предыдущий ответ недоступен.</span>
        <Button className="link" data-agent-confirm="Подтвердит, что вопрос не зависит от предыдущего ответа"
          onClick={() => change({ ...draft, continuation: null })}>Подтвердить самостоятельный вопрос</Button>
      </div>}
      {draft.excerpt && <div className="attached" data-origin={draft.origin}>
        <blockquote>{draft.excerpt}</blockquote>
        <Button className="icon-button" aria-label="Убрать цитату" onClick={() => change({ ...draft, excerpt: null, origin: null })}><Icon name="close"/></Button>
      </div>}
      <div className="input-row">
        {chat.suggestion && !chat.staleContinuation && <Checkbox className="continue-answer"
          aria-label="Продолжить предыдущий ответ" checked={!!chat.continuation}
          title={chat.continuation ? "Учитывать предыдущий ответ. Нажмите, чтобы задать отдельный вопрос" : "Продолжить предыдущий ответ"}
          onCheckedChange={checked => change({ ...draft, continuation: checked === true ? chat.suggestion : null })}>
          <Icon name="chain" size={17}/>
        </Checkbox>}
        {tools.length > 0 && !pending && <Choice label="Инструмент MCP" disabled={reviewing} value={manual?.key ?? ""}
          onValueChange={key => select(key ? { key, text: "" } : undefined)}
          items={[{ value: "", label: "MCP" }, ...tools.map(({ server, tool }) => ({
            value: server.key + "/" + tool.name,
            label: [server.name, server.environmentId, tool.name].filter(Boolean).join(" · "),
          }))]}/>}
        <Textarea ref={question} value={draft.text} rows={1} aria-label="Вопрос" readOnly={reviewing} placeholder="Задайте вопрос…"
          submitShortcut="enter" onValueChange={text => change({ ...draft, text, confirmedIndependent: false })}
          onPaste={event => void transfer.paste(event, (text, confirmed) => change({ ...draft, text, confirmedIndependent: confirmed }),
            (excerpt, origin) => {
              if (draft.excerpt) setError("В вопросе уже есть цитата. Уберите её перед вставкой новой.");
              else change({ ...draft, excerpt, origin });
            })}/>
        <Popover>
          <PopoverTrigger className="current-agent" aria-label="Профиль агента" title={activeProfile(settings)}>
            <span>{agentName(settings)}</span><Icon name="chevron" size={14}/>
          </PopoverTrigger>
          <PopoverContent aria-label="Профиль агента" className="agent-details" side="top" align="end" sideOffset={10}>
            <strong>{activeProfile(settings)}</strong>
            <Button className="small-action" disabled={!!pending || saving} onClick={openProfile}>
              <Icon name="settings"/>Настройки агента
            </Button>
            <small>Enter отправляет вопрос. Shift + Enter переносит строку.</small>
          </PopoverContent>
        </Popover>
        {pending
          ? <Button className="cancel" disabled={pending.cancelling} onClick={chat.cancel} pendingAnnouncement="Отменяем запрос"
              aria-label="Отменить" title="Остановить ответ"><Icon name="stop" size={17}/></Button>
          : <Button className="primary" type="submit" disabled={!canSend} aria-label="Отправить" title="Отправить (Enter)"
              data-agent-confirm="Отправит вопрос выбранному агенту"><Icon name="send" size={19}/></Button>}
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
      {linked && <Button className="primary" onClick={close}>Вернуться в чат «{meetingName}»</Button>}
      {source.kind !== "mcp" && source.link && /^https?:\/\//i.test(source.link) && <Button className="primary"
        data-agent-confirm="Откроет внешнюю ссылку на документ" onClick={() => open(source.id, true)} pendingAnnouncement="Открываем документ">
        Открыть документ <Icon name="open"/>
      </Button>}
    </Dialog>}
  </section>;
}
