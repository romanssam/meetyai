import { useState } from "react";
import { Button } from "@ui-sdk/react/button";
import { Checkbox, CheckboxIndicator } from "@ui-sdk/react/checkbox";
import { Field, FieldDescription, FieldLabel } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import type { Agent, Program, Server, Settings } from "../domain/settings";
import { preferences } from "../infrastructure/settings";
import type { Check, SharedPaste } from "./SettingsPage";
import { Choice } from "./Choice";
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
    <Field>
      <FieldLabel>Путь к программе .exe</FieldLabel>
      <Input value={value.path} onValueChange={path => change({ path })} onPaste={event => paste(event, path => change({ path }))}/>
    </Field>
    {args && <div className="program-args">
      {value.args.map((arg, index) => <div key={index} className="inline-actions">
        <Input aria-label={"Аргумент " + (index + 1)} value={arg} onValueChange={text => replace(index, text)}
          onPaste={event => paste(event, text => replace(index, text))}/>
        <Button className="icon-button" aria-label={"Удалить аргумент " + (index + 1)}
          onClick={() => change({ args: value.args.filter((_, i) => i !== index) })}><Icon name="close"/></Button>
      </div>)}
      <Button className="link" onClick={() => change({ args: [...value.args, ""] })}><Icon name="add"/>Добавить аргумент</Button>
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
    <div className="dialog-actions"><Button className="small-action" onClick={close}>Отмена</Button>
      <Button className="primary" data-agent-confirm={"Доверять подключению «" + value.name + "» и запустить проверку"}
        onClick={() => { close(); start(); }}>Доверяю, проверить</Button>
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
    <Field>
      <FieldLabel>Отвечает на вопросы</FieldLabel>
      <Choice label="Отвечает на вопросы" value={draft.activeAgent} onValueChange={activeAgent => set({ ...draft, activeAgent })}
        items={[
          { value: "codex", label: "Codex" },
          ...draft.agents.map(agent => ({ value: agent.key, label: agent.name || "Новый агент", disabled: !agent.fingerprint })),
        ]}/>
    </Field>
    <p>Модель и уровень рассуждения внешнего агента определяются его профилем. Устанавливать программы нужно отдельно.</p>
    {draft.agents.map(agent => {
      const found = inspected?.key === agent.key ? inspected : undefined;
      function edit(patch: Partial<Agent>) {
        inspect(undefined);
        put({ ...agent, ...patch, fingerprint: "" });
      }
      return <section key={agent.key} className="connection fields">
        <div className="section-heading"><h3>{agent.kind === "claude" ? "Claude Code" : "Локальный CLI"}</h3>
          <Button className="link" data-agent-confirm={"Удалить агента «" + agent.name + "»"} onClick={() => set({ ...draft,
            activeAgent: draft.activeAgent === agent.key ? "codex" : draft.activeAgent,
            agents: draft.agents.filter(item => item.key !== agent.key),
          })}><Icon name="trash"/>Удалить</Button>
        </div>
        <Field>
          <FieldLabel>Название агента</FieldLabel>
          <Input value={agent.name} onValueChange={name => edit({ name })} onPaste={event => paste(event, name => edit({ name }))}/>
        </Field>
        <ProgramFields value={agent} change={edit} paste={paste} args={agent.kind === "cli"}/>
        {agent.kind === "claude" && <p>Для автоматического поиска оставьте путь пустым. Изоляция Claude Code не подтверждена.</p>}
        <div className="inline-actions">
          <Button className="small-action" onClick={() => run(async () => {
            inspect(undefined);
            const checked = await preferences.inspect(agent, confirmedValues(agent));
            put({ ...checked, fingerprint: "" });
            inspect(checked);
          }, agent)}>Найти программу</Button>
          <Button className="small-action" disabled={!found} onClick={() => ask(found)}>Тестовый запрос</Button>
        </div>
        <small>{agent.fingerprint ? "Тестовый запрос выполнен" : found ? "Программа найдена. Запрос ещё не проверен." : "Наличие не проверено"}</small>
      </section>;
    })}
    <div className="inline-actions">
      {(["claude", "cli"] as const).map(kind => <Button className="small-action" key={kind} onClick={() => set({
        ...draft, agents: [...draft.agents, { ...emptyProgram(), name: kind === "claude" ? "Claude Code" : "", kind }],
      })}><Icon name="add"/>{kind === "claude" ? "Claude Code" : "Добавить CLI"}</Button>)}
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
    <div className="section-heading"><h2>Подключения</h2><Button className="small-action" onClick={connect}>Загрузить из Codex</Button></div>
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
          <label className="check-option">
            <Checkbox checked={server.enabled} onCheckedChange={checked => put({ ...server, enabled: checked === true })}
              data-agent-confirm={"Изменить доступ к серверу «" + server.name + "»"}><CheckboxIndicator/></Checkbox>Включён
          </label>
        </div>
        {changed && <div role="alert">{registration
          ? "Регистрация сервера изменилась. Проверьте подключение и заново выберите разрешённые инструменты."
          : "Регистрация недоступна. Обновите список серверов Codex."}</div>}
        {server.kind !== "codex" && <>
          <Field>
            <FieldLabel>Название сервера</FieldLabel>
            <Input value={server.name} onValueChange={name => edit({ name })} onPaste={event => paste(event, name => edit({ name }))}/>
            <FieldDescription>Используйте латинские буквы, цифры, дефис, точку или подчёркивание.</FieldDescription>
          </Field>
          {server.kind === "https" ? <Field>
            <FieldLabel>Адрес HTTPS</FieldLabel>
            <Input value={server.url} placeholder="https://example.org/mcp"
              onValueChange={url => edit({ url })} onPaste={event => paste(event, url => edit({ url }))}/>
          </Field>
            : <ProgramFields value={server} change={edit} paste={paste} args/>}
          <Field>
            <FieldLabel>Имя переменной для авторизации</FieldLabel>
            <Input value={server.secretEnv} placeholder="MEETYAI_MCP_…"
              onValueChange={secretEnv => edit({ secretEnv })} onPaste={event => paste(event, secretEnv => edit({ secretEnv }))}/>
            <FieldDescription>Оставьте пустым, если авторизация не нужна. Секрет вводить нельзя.</FieldDescription>
          </Field>
        </>}
        <div className="inline-actions">
          {server.kind === "stdio" && <Button className="small-action" onClick={() => run(async () => {
            inspect(undefined);
            mark(current => current.filter(key => key !== server.key));
            inspect(await preferences.inspectServer(server, confirmedValues(server)));
          }, server)}>Проверить файл</Button>}
          <Button className="small-action" disabled={(server.kind === "stdio" && !file) || (changed && !registration)}
            data-agent-confirm={server.kind === "codex" ? "Проверить сервер «" + server.name + "»" : undefined}
            onClick={verify}>Проверить</Button>
          {server.kind !== "codex" && <Button className="link" data-agent-confirm={"Удалить сервер «" + server.name + "»"} onClick={() =>
            set({ ...draft, servers: draft.servers.filter(item => item.key !== server.key) })}><Icon name="trash"/>Удалить</Button>}
          <small>{checked.includes(server.key)
            ? (server.tools.length ? "Проверено" : "Нет разрешённых инструментов чтения")
            : file ? "Файл найден. Подключение не проверено." : "Подключение не проверено"}</small>
        </div>
        {server.tools.map(tool => <label className="check-option" key={tool.name}>
          <Checkbox disabled={!server.enabled} checked={server.allowedTools.includes(tool.name)}
            data-agent-confirm={"Изменить доступ к инструменту «" + tool.name + "» сервера «" + server.name + "»"}
            onCheckedChange={checked => put({ ...server, allowedTools: checked === true
              ? [...server.allowedTools, tool.name] : server.allowedTools.filter(name => name !== tool.name) })}>
            <CheckboxIndicator/>
          </Checkbox>
          {tool.name}
        </label>)}
      </section>;
    })}
    <div className="inline-actions">
      {(["https", "stdio"] as const).map(kind => <Button className="small-action" key={kind} onClick={() => set({
        ...draft, servers: [...draft.servers, {
          ...emptyProgram(), kind, url: "", secretEnv: "", environmentId: null, enabled: true, allowedTools: [], version: "", tools: [],
        }],
      })}><Icon name="add"/>{kind === "https" ? "Добавить HTTPS" : "Локальный сервер"}</Button>)}
    </div>
    {trust && <Trust value={trust} close={() => ask(undefined)} start={() => check(trust)}/>}
  </>;
}
