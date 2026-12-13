import { useState } from "react";
import type { Agent, Program, Server, Settings } from "../domain/settings";
import { preferences } from "../infrastructure/settings";
import type { Check, SharedPaste } from "./SettingsPage";
import { Dialog } from "./Dialog";
import { Icon } from "./Marks";

type Props = {
  draft: Settings; set: (settings: Settings) => void; paste: SharedPaste; run: Check;
  confirmedValues: (program: Agent | Server) => string[];
};

function emptyProgram(): Program {
  return { key: crypto.randomUUID(), name: "", path: "", args: [], fingerprint: "" };
}

function ProgramFields({ value, change, paste, args }: {
  value: Program; change: (next: Partial<Program>) => void; paste: SharedPaste; args: boolean;
}) {
  function replace(index: number, text: string) {
    change({ args: value.args.map((arg, i) => index === i ? text : arg) });
  }
  return <>
    <label>Путь к программе .exe<input value={value.path} onChange={event => change({ path: event.target.value })}
      onPaste={event => paste(event, path => change({ path }))}/></label>
    {args && <div className="program-args">
      {value.args.map((arg, index) => <div key={index} className="inline-actions">
        <input aria-label={"Аргумент " + (index + 1)} value={arg} onChange={event => replace(index, event.target.value)}
          onPaste={event => paste(event, text => replace(index, text))}/>
        <button className="icon-button" aria-label={"Удалить аргумент " + (index + 1)}
          onClick={() => change({ args: value.args.filter((_, i) => i !== index) })}><Icon name="close"/></button>
      </div>)}
      <button className="link" onClick={() => change({ args: [...value.args, ""] })}><Icon name="add"/>Добавить аргумент</button>
    </div>}
  </>;
}

function Trust({ value, close, start }: { value: Agent | Server; close: () => void; start: () => void }) {
  return <Dialog title="Доверять подключению?" close={close}>
    <p>{value.name}</p>
    <blockquote>{value.kind === "https" ? value.url : [value.path, ...value.args.map(arg => JSON.stringify(arg))].join("\n")}</blockquote>
    {value.kind !== "https" && <p>Программа будет запущена с вашими правами. Подключайте только проверенные программы.</p>}
    {value.kind === "https" || value.kind === "stdio"
      ? <p>Сервер получит параметры выбранного инструмента. Заявление сервера о чтении не гарантирует его поведение.</p>
      : <p>Сейчас агент получит тестовый вопрос. В дальнейшем он может передавать разрешённые данные своему провайдеру и хранить их по собственным правилам.</p>}
    <div className="dialog-actions"><button className="small-action" onClick={close}>Отмена</button>
      <button className="primary" onClick={() => { close(); start(); }}>Доверяю, проверить</button>
    </div>
  </Dialog>;
}

export function AgentList({ draft, set, paste, run, confirmedValues }: Props) {
  const [inspected, inspect] = useState<Agent>();
  const [trust, ask] = useState<Agent>();
  function put(value: Agent) {
    set({ ...draft, agents: draft.agents.map(agent => agent.key === value.key ? value : agent) });
  }
  return <>
    <h2>Активный агент</h2>
    <label>Отвечает на вопросы<select value={draft.activeAgent} onChange={event => set({ ...draft, activeAgent: event.target.value })}>
      <option value="codex">Codex</option>
      {draft.agents.map(agent => <option key={agent.key} value={agent.key} disabled={!agent.fingerprint}>{agent.name || "Новый агент"}</option>)}
    </select></label>
    <p>Модель и уровень рассуждения внешнего агента определяются его профилем. Устанавливать программы нужно отдельно.</p>
    {draft.agents.map(agent => {
      const found = inspected?.key === agent.key ? inspected : undefined;
      function edit(patch: Partial<Agent>) {
        inspect(undefined);
        put({ ...agent, ...patch, fingerprint: "" });
      }
      return <section key={agent.key} className="connection fields">
        <div className="section-heading"><h3>{agent.kind === "claude" ? "Claude Code" : "Локальный CLI"}</h3>
          <button className="link" onClick={() => set({ ...draft,
            activeAgent: draft.activeAgent === agent.key ? "codex" : draft.activeAgent,
            agents: draft.agents.filter(item => item.key !== agent.key),
          })}><Icon name="trash"/>Удалить</button>
        </div>
        <label>Название агента<input value={agent.name} onChange={event => edit({ name: event.target.value })}
          onPaste={event => paste(event, name => edit({ name }))}/></label>
        <ProgramFields value={agent} change={edit} paste={paste} args={agent.kind === "cli"}/>
        {agent.kind === "claude" && <p>Для автоматического поиска оставьте путь пустым. Изоляция Claude Code не подтверждена.</p>}
        <div className="inline-actions">
          <button className="small-action" onClick={() => run(async () => {
            inspect(undefined);
            const checked = await preferences.inspect(agent, confirmedValues(agent));
            put({ ...checked, fingerprint: "" });
            inspect(checked);
          }, agent)}>Найти программу</button>
          <button className="small-action" disabled={!found} onClick={() => ask(found)}>Тестовый запрос</button>
        </div>
        <small>{agent.fingerprint ? "Тестовый запрос выполнен" : found ? "Программа найдена. Запрос ещё не проверен." : "Наличие не проверено"}</small>
      </section>;
    })}
    <div className="inline-actions">
      {(["claude", "cli"] as const).map(kind => <button className="small-action" key={kind} onClick={() => set({
        ...draft, agents: [...draft.agents, { ...emptyProgram(), name: kind === "claude" ? "Claude Code" : "", kind }],
      })}><Icon name="add"/>{kind === "claude" ? "Claude Code" : "Добавить CLI"}</button>)}
    </div>
    {trust && <Trust value={trust} close={() => ask(undefined)} start={() => run(async () => {
      put(await preferences.agent(trust, true, confirmedValues(trust)));
      inspect(undefined);
    }, trust)}/>}
  </>;
}

export function ServerList({ draft, set, paste, run, confirmedValues, connect, discovered }: Props & { connect: () => void; discovered?: Server[] }) {
  const [trust, ask] = useState<Server>();
  const [inspected, inspect] = useState<Server>();
  const [checked, mark] = useState<string[]>([]);
  function put(value: Server) {
    set({ ...draft, servers: draft.servers.map(server => server.key === value.key ? value : server) });
  }
  function check(server: Server) {
    mark(current => current.filter(key => key !== server.key));
    run(async () => {
      const next = await preferences.server(server, server.kind !== "codex", confirmedValues(server));
      put({ ...next, enabled: server.enabled, allowedTools: server.allowedTools.filter(name => next.tools.some(tool => tool.name === name)) });
      mark(current => [...current, server.key]);
    }, server);
  }
  return <>
    <div className="section-heading"><h2>Подключения</h2><button className="small-action" onClick={connect}>Загрузить из Codex</button></div>
    <p>Проверка запрашивает список инструментов без вызова. Разрешите только нужные инструменты чтения.</p>
    <p>После перезапуска нажмите «Проверить» для своих серверов, чтобы снова увидеть связанные с ними ответы. Серверы Codex можно сохранить выключенными без проверки.</p>
    {draft.servers.map(server => {
      const registration = discovered?.find(item => item.key === server.key);
      const changed = server.kind === "codex" && discovered && registration?.fingerprint !== server.fingerprint;
      const file = inspected?.key === server.key ? inspected : undefined;
      function verify() {
        if (server.kind === "codex") {
          check(changed && registration ? { ...registration, enabled: false, allowedTools: [] } : server);
        } else if (server.kind === "stdio") {
          if (file) ask({ ...server, fingerprint: file.fingerprint });
        } else ask(server);
      }
      function edit(patch: Partial<Server>) {
        inspect(undefined);
        mark(current => current.filter(key => key !== server.key));
        put({ ...server, ...patch, fingerprint: "", tools: [], allowedTools: [],
          secretEnv: ("path" in patch || "args" in patch || "url" in patch) ? "" : patch.secretEnv ?? server.secretEnv });
      }
      return <section key={server.key} className="connection fields">
        <div className="section-heading"><h3>{server.name || "Новый сервер"} · {server.kind}
          {server.environmentId && " · " + server.environmentId}</h3>
          <label className="check-option"><input type="checkbox" checked={server.enabled}
            onChange={event => put({ ...server, enabled: event.target.checked })}/>Включён</label>
        </div>
        {changed && <div role="alert">{registration
          ? "Регистрация сервера изменилась. Проверьте подключение и заново выберите разрешённые инструменты."
          : "Регистрация недоступна. Обновите список серверов Codex."}</div>}
        {server.kind !== "codex" && <>
          <label>Название сервера<input value={server.name} onChange={event => edit({ name: event.target.value })}
            onPaste={event => paste(event, name => edit({ name }))}/></label>
          <small>Используйте латинские буквы, цифры, дефис, точку или подчёркивание.</small>
          {server.kind === "https" ? <label>Адрес HTTPS<input type="text" value={server.url} placeholder="https://example.org/mcp"
            onChange={event => edit({ url: event.target.value })} onPaste={event => paste(event, url => edit({ url }))}/></label>
            : <ProgramFields value={server} change={edit} paste={paste} args/>}
          <label>Имя переменной для авторизации<input value={server.secretEnv} placeholder="MEETYAI_MCP_…"
            onChange={event => edit({ secretEnv: event.target.value })} onPaste={event => paste(event, secretEnv => edit({ secretEnv }))}/></label>
          <small>Оставьте пустым, если авторизация не нужна. Секрет вводить нельзя.</small>
        </>}
        <div className="inline-actions">
          {server.kind === "stdio" && <button className="small-action" onClick={() => run(async () => {
            inspect(undefined);
            mark(current => current.filter(key => key !== server.key));
            inspect(await preferences.inspectServer(server, confirmedValues(server)));
          }, server)}>Проверить файл</button>}
          <button className="small-action" disabled={(server.kind === "stdio" && !file) || (changed && !registration)}
            onClick={verify}>Проверить</button>
          {server.kind !== "codex" && <button className="link" onClick={() =>
            set({ ...draft, servers: draft.servers.filter(item => item.key !== server.key) })}><Icon name="trash"/>Удалить</button>}
          <small>{checked.includes(server.key)
            ? (server.tools.length ? "Проверено" : "Нет разрешённых инструментов чтения")
            : file ? "Файл найден. Подключение не проверено." : "Подключение не проверено"}</small>
        </div>
        {server.tools.map(tool => <label className="check-option" key={tool.name}>
          <input type="checkbox" disabled={!server.enabled} checked={server.allowedTools.includes(tool.name)} onChange={event =>
            put({ ...server, allowedTools: event.target.checked
              ? [...server.allowedTools, tool.name] : server.allowedTools.filter(name => name !== tool.name) })}/>
          {tool.name}
        </label>)}
      </section>;
    })}
    <div className="inline-actions">
      {(["https", "stdio"] as const).map(kind => <button className="small-action" key={kind} onClick={() => set({
        ...draft, servers: [...draft.servers, {
          ...emptyProgram(), kind, url: "", secretEnv: "", environmentId: null, enabled: true, allowedTools: [], version: "", tools: [],
        }],
      })}><Icon name="add"/>{kind === "https" ? "Добавить HTTPS" : "Локальный сервер"}</button>)}
    </div>
    {trust && <Trust value={trust} close={() => ask(undefined)} start={() => check(trust)}/>}
  </>;
}
