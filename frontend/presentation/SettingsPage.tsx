import { useEffect, useRef, useState, type ClipboardEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Button } from "@ui-sdk/react/button";
import { Checkbox, CheckboxIndicator } from "@ui-sdk/react/checkbox";
import { Field, FieldLabel, FieldSet } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import { Tabs, TabsList, TabsPanel, TabsTab } from "@ui-sdk/react/tabs";
import { activeProfile, type Agent, type CodexInfo, type Server, type Settings } from "../domain/settings";
import type { CaptureConfiguration, Devices } from "../domain/capture";
import { originRequired } from "../domain/meeting";
import { preferences } from "../infrastructure/settings";
import { tauriCapture } from "../infrastructure/tauriCapture";
import { Choice } from "./Choice";
import { Icon } from "./Marks";
import { Sources } from "./Sources";
import { Dialog } from "./Dialog";
import { useSharedPaste } from "./Paste";
import { AgentList, ServerList } from "./Connections";

const sections = [
  { name: "Codex", icon: "cpu" }, { name: "Агенты", icon: "transcript" },
  { name: "MCP-серверы", icon: "chain" }, { name: "Звук", icon: "wave" },
] as const;

export type SettingsSection = typeof sections[number]["name"];

export type SharedPaste = (event: ClipboardEvent<HTMLInputElement | HTMLTextAreaElement>, set: (value: string) => void) => void;
export type Check = (action: () => Promise<void>, program?: Agent | Server) => void;

function Sound({ value, change, paste }: {
  value: CaptureConfiguration; change: (next: CaptureConfiguration) => void; paste: SharedPaste;
}) {
  const [devices, setDevices] = useState<Devices & { loading: boolean; error: string }>({ inputs: [], outputs: [], loading: true, error: "" });
  async function refresh() {
    setDevices(current => ({ ...current, loading: true }));
    try {
      setDevices({ ...await tauriCapture.devices(), loading: false, error: "" });
    } catch {
      setDevices({ inputs: [], outputs: [], loading: false, error: "Не удалось прочитать список устройств." });
    }
  }
  useEffect(() => { void refresh(); }, []);
  const missingOutput = value.output && !devices.outputs.some(item => item.id === value.output);
  const missingInput = value.microphoneEnabled && !devices.inputs.some(item => item.id === value.input);
  return <>
    <div className="section-heading"><h2>Устройства</h2>
      <Button className="small-action" onClick={() => void refresh()} disabled={devices.loading}><Icon name="refresh"/>Обновить устройства</Button>
    </div>
    <p>Настройки применятся к следующему захвату. Здесь запись не запускается.</p>
    <div className="audio-fields">
      <Sources capture={{ configuration: value, busy: devices.loading, devices,
        setOutput: output => change({ ...value, output }), setInput: input => change({ ...value, input }),
        setMicrophoneEnabled: microphoneEnabled => change({ ...value, microphoneEnabled }) }}/>
    </div>
    {devices.error && <div role="alert">{devices.error}</div>}
    {devices.warnings?.map(warning => <div role="alert" key={warning}>{warning}</div>)}
    {!devices.loading && (missingOutput || missingInput) &&
      <div role="alert">Выбранное устройство недоступно. Перед записью выберите другое устройство.</div>}
    <Field>
      <FieldLabel>Длительность выделения</FieldLabel>
      <Choice label="Длительность выделения" value={String(value.lookback)}
        items={[{ value: "20", label: "20 секунд" }, { value: "30", label: "30 секунд" }]}
        onValueChange={next => change({ ...value, lookback: next === "30" ? 30 : 20 })}/>
    </Field>
    <Field>
      <FieldLabel>Каталог модели T-one</FieldLabel>
      <Input value={value.model} placeholder="Системный путь по умолчанию" onValueChange={model => change({ ...value, model })}
        onPaste={event => paste(event, model => change({ ...value, model }))}/>
    </Field>
    <h2>Локальные файлы</h2>
    <label className="check-option">
      <Checkbox checked={value.saveAudio} onCheckedChange={checked => change({ ...value, saveAudio: checked === true })}
        data-agent-confirm="Изменить сохранение звука на диск"><CheckboxIndicator/></Checkbox>Сохранять звук
    </label>
    <label className="check-option">
      <Checkbox checked={value.saveTranscript} onCheckedChange={checked => change({ ...value, saveTranscript: checked === true })}
        data-agent-confirm="Изменить сохранение расшифровки на диск"><CheckboxIndicator/></Checkbox>Сохранять расшифровку
    </label>
  </>;
}

function CodexSettings({ info, value, change, connect, run }: {
  info?: CodexInfo; value: Settings["codex"]; change: (next: Settings["codex"]) => void; connect: () => void; run: Check;
}) {
  const selected = info?.models.find(model => model.id === value.model);
  const efforts = selected?.efforts ?? [value.effort];
  return <>
    <div className="section-heading"><h2>Подключение Codex</h2>
      <span className={"status " + (info?.signedIn ? "running" : "")}><i/>{info ? info.signedIn ? "Вход выполнен" : "Требуется вход" : "Не проверено"}</span>
    </div>
    <p>Проверка прочитает состояние входа, доступные модели и серверы текущего профиля Codex.</p>
    {info?.servers.some(server => server.name === "project_handbook") &&
      <p>Проверьте доступ к Project Handbook в разделе «MCP-серверы». Выключенный сервер останется выключенным после сохранения.</p>}
    <div className="inline-actions">
      <Button className="small-action" onClick={connect}><Icon name="refresh"/>{info ? "Проверить снова" : "Проверить подключение"}</Button>
      {info && !info.signedIn && <Button className="small-action" data-agent-confirm="Открыть вход в Codex"
        onClick={() => run(preferences.login)}>Войти в Codex <Icon name="open"/></Button>}
    </div>
    {info && !info.signedIn && <p>После входа повторите проверку.</p>}
    {info?.signedIn && !info.models.length && <div role="alert">Нет доступных моделей. Повторите проверку.</div>}
    <h2>Ответы</h2>
    <Field>
      <FieldLabel>Модель Codex</FieldLabel>
      <Choice label="Модель Codex" value={value.model} disabled={!info?.signedIn}
        items={[
          { value: "", label: "Автоматически" },
          ...(value.model && !selected ? [{ value: value.model, label: value.model }] : []),
          ...(info?.models ?? []).map(({ id }) => ({ value: id, label: id })),
        ]}
        onValueChange={id => {
          const model = info?.models.find(item => item.id === id);
          change({ ...value, model: model?.id ?? "", effort: model && !model.efforts.includes("low") ? model.defaultEffort : "low" });
        }}/>
    </Field>
    {info?.signedIn && value.model && !selected && <div role="alert">Модель недоступна. Выберите другую.</div>}
    <div className="audio-fields">
      <Field>
        <FieldLabel>Уровень рассуждения</FieldLabel>
        <Choice label="Уровень рассуждения" value={value.effort} disabled={!selected}
          items={efforts.map(effort => ({ value: effort, label: effort }))}
          onValueChange={effort => change({ ...value, effort })}/>
      </Field>
      <Field>
        <FieldLabel>Сводка рассуждений</FieldLabel>
        <Choice label="Сводка рассуждений" value={value.summary}
          items={[{ value: "auto", label: "Автоматически" }, { value: "none", label: "Выключена" }]}
          onValueChange={next => change({ ...value, summary: next === "none" ? "none" : "auto" })}/>
      </Field>
    </div>
    {!value.model && <p>Для ручного выбора уровня укажите модель после проверки подключения.</p>}
    <p>Для быстрых ответов выберите low. Для более подробного разбора подойдут medium, high и xhigh. Чем выше уровень, тем дольше может готовиться ответ.</p>
  </>;
}

export function SettingsPage({ initial, initialSection, close, exit, saved }: {
  initialSection: SettingsSection;
  initial: Settings; close: () => void; exit: () => void; saved: (next: Settings) => Promise<void>;
}) {
  const [draft, set] = useState(initial);
  const [info, connected] = useState<CodexInfo>();
  const [error, report] = useState("");
  const [checking, busy] = useState(false);
  const [leave, confirmLeave] = useState<() => void>();
  const transfer = useSharedPaste();
  const { paste } = transfer;
  const changed = draft !== initial;
  const block = useRef(false);
  const onExit = useRef(exit);
  onExit.current = exit;
  block.current = changed || checking;
  useEffect(() => {
    const app = getCurrentWindow();
    const listening = app.onCloseRequested(event => {
      event.preventDefault();
      if (block.current) confirmLeave(() => onExit.current);
      else onExit.current();
    });
    return () => { void listening.then(remove => remove()); };
  }, []);
  function fields(program: Agent | Server) {
    if (program.kind === "codex") return [];
    return [program.name, program.path, ...program.args, ...("url" in program ? [program.url, program.secretEnv] : [])];
  }
  function confirmedValues(program: Agent | Server) {
    return transfer.confirmedValues(...fields(program));
  }
  const run: Check = async (action, program) => {
    if (checking) return;
    report("");
    busy(true);
    try { await action(); }
    catch (cause) {
      if (cause === originRequired) {
        const values = program ? fields(program) : [draft.audio.model, ...draft.agents.flatMap(fields), ...draft.servers.flatMap(fields)];
        if (!await transfer.verify(...values)) return;
      }
      report(String(cause));
    }
    finally { busy(false); }
  };
  function connect() {
    connected(undefined);
    run(async () => {
      const status = await preferences.codex();
      connected(status);
      const servers = [...draft.servers];
      for (const server of status.servers) {
        const index = servers.findIndex(item => item.key === server.key && item.kind === "codex");
        if (index < 0) servers.push(server);
      }
      if (servers.length !== draft.servers.length) set({ ...draft, servers });
    });
  }
  function back() {
    if (changed) confirmLeave(() => close);
    else close();
  }
  const props = { draft, set, paste, run, confirmedValues };
  return <Tabs render={<section/>} className="settings-page" defaultValue={initialSection}
    onValueChange={(next, details) => {
      if (checking || !next) return details.cancel();
      report("");
    }}>
    <header>
      <Button autoFocus className="link" onClick={back} disabled={checking}><Icon name="chevron"/>Назад</Button>
      <div className="settings-heading"><h1>Настройки</h1><p>{activeProfile(draft)}</p></div>
    </header>
    <TabsList render={<nav/>} aria-label="Разделы настроек">
      {sections.map(item => <TabsTab key={item.name} value={item.name} disabled={checking}>
        <Icon name={item.icon}/>{item.name}
      </TabsTab>)}
    </TabsList>
    {sections.map(({ name: section }) => <TabsPanel className="settings-scroll" key={section} value={section}>
      <FieldSet disabled={checking} className="fields" aria-label={section}>
        {section === "Codex" && <CodexSettings info={info} value={draft.codex} change={codex => set({ ...draft, codex })} connect={connect} run={run}/>}
        {section === "Агенты" && <AgentList {...props}/>}
        {section === "MCP-серверы" && <ServerList {...props} connect={connect} discovered={info?.servers}/>}
        {section === "Звук" && <Sound value={draft.audio} change={audio => set({ ...draft, audio })} paste={paste}/>}
      </FieldSet>
    </TabsPanel>)}
    <footer>
      <div>{checking && <span role="status">Подождите…</span>}{error && <span role="alert">{error}</span>}</div>
      <Button className="small-action" onClick={back} disabled={checking}>Отмена</Button>
      <Button className="primary" data-agent-confirm="Сохранить настройки MeetyAI" disabled={checking || transfer.busy || !changed} onClick={() => run(async () => {
        if (draft.agents.some(agent => !agent.fingerprint)) throw Error("Найдите и проверьте добавленных агентов.");
        if (draft.servers.some(server => server.kind !== "codex" && !server.fingerprint)) throw Error("Проверьте добавленные MCP-серверы.");
        if (draft.servers.some(server => server.enabled && !server.tools.length)) throw Error("Проверьте включённые MCP-серверы или отключите их.");
        const approved = [...transfer.confirmedValues(draft.audio.model), ...draft.agents.flatMap(confirmedValues), ...draft.servers.flatMap(confirmedValues)];
        await saved(await preferences.save(draft, approved));
      })}>Сохранить</Button>
    </footer>
    {transfer.dialog}
    {leave && <Dialog title="Выйти без сохранения?" close={() => confirmLeave(undefined)}>
      <p>Изменения настроек будут потеряны.</p>
      <div className="dialog-actions">
        <Button className="small-action" onClick={() => confirmLeave(undefined)}>Остаться</Button>
        <Button className="cancel" data-agent-confirm="Отменить изменения настроек" disabled={checking} onClick={leave}>Выйти без сохранения</Button>
      </div>
    </Dialog>}
  </Tabs>;
}
