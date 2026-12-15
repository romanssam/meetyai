import { useEffect, useRef, useState, type ClipboardEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { activeProfile, type Agent, type CodexInfo, type Server, type Settings } from "../domain/settings";
import type { CaptureConfiguration, Devices } from "../domain/capture";
import { originRequired } from "../domain/meeting";
import { preferences } from "../infrastructure/settings";
import { tauriCapture } from "../infrastructure/tauriCapture";
import { Icon } from "./Marks";
import { Sources } from "./Sources";
import { Dialog } from "./Dialog";
import { useSharedPaste } from "./Paste";
import { AgentList, ServerList } from "./Connections";

const sections = [
  { name: "Codex", icon: "cpu" }, { name: "Агенты", icon: "transcript" },
  { name: "MCP-серверы", icon: "chain" }, { name: "Звук", icon: "wave" },
] as const;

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
      <button className="small-action" onClick={() => void refresh()} disabled={devices.loading}><Icon name="refresh"/>Обновить устройства</button>
    </div>
    <p>Настройки применятся к следующему захвату. Здесь запись не запускается.</p>
    <div className="audio-fields">
      <Sources prefix="settings-" capture={{ configuration: value, busy: devices.loading, devices,
        setOutput: output => change({ ...value, output }), setInput: input => change({ ...value, input }),
        setMicrophoneEnabled: microphoneEnabled => change({ ...value, microphoneEnabled }) }}/>
    </div>
    {devices.error && <div role="alert">{devices.error}</div>}
    {devices.warnings?.map(warning => <div role="alert" key={warning}>{warning}</div>)}
    {!devices.loading && (missingOutput || missingInput) &&
      <div role="alert">Выбранное устройство недоступно. Перед записью выберите другое устройство.</div>}
    <label>Длительность выделения<select value={value.lookback} onChange={event => change({ ...value, lookback: event.target.value === "30" ? 30 : 20 })}>
      <option value="20">20 секунд</option><option value="30">30 секунд</option>
    </select></label>
    <label>Каталог модели T-one<input value={value.model} placeholder="Системный путь по умолчанию"
      onChange={event => change({ ...value, model: event.target.value })}
      onPaste={event => paste(event, model => change({ ...value, model }))}/></label>
    <h2>Локальные файлы</h2>
    <label className="check-option"><input type="checkbox" checked={value.saveAudio} onChange={event => change({ ...value, saveAudio: event.target.checked })}/>Сохранять звук</label>
    <label className="check-option"><input type="checkbox" checked={value.saveTranscript} onChange={event => change({ ...value, saveTranscript: event.target.checked })}/>Сохранять расшифровку</label>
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
      <button className="small-action" onClick={connect}><Icon name="refresh"/>{info ? "Проверить снова" : "Проверить подключение"}</button>
      {info && !info.signedIn && <button className="small-action" onClick={() => run(preferences.login)}>Войти в Codex <Icon name="open"/></button>}
    </div>
    {info && !info.signedIn && <p>После входа повторите проверку.</p>}
    {info?.signedIn && !info.models.length && <div role="alert">Нет доступных моделей. Повторите проверку.</div>}
    <h2>Ответы</h2>
    <label>Модель Codex<select value={value.model} disabled={!info?.signedIn}
      onChange={event => {
        const model = info?.models.find(item => item.id === event.target.value);
        change({ ...value, model: model?.id ?? "", effort: model && !model.efforts.includes("low") ? model.defaultEffort : "low" });
      }}>
      <option value="">Автоматически</option>
      {value.model && !selected && <option value={value.model}>{value.model}</option>}
      {info?.models.map(model => <option key={model.id}>{model.id}</option>)}
    </select></label>
    {info?.signedIn && value.model && !selected && <div role="alert">Модель недоступна. Выберите другую.</div>}
    <div className="audio-fields">
      <label>Уровень рассуждения<select value={value.effort} disabled={!selected} onChange={event => change({ ...value, effort: event.target.value })}>
        {efforts.map(effort => <option key={effort}>{effort}</option>)}
      </select></label>
      <label>Сводка рассуждений<select value={value.summary} onChange={event => change({ ...value, summary: event.target.value === "none" ? "none" : "auto" })}>
        <option value="auto">Автоматически</option><option value="none">Выключена</option>
      </select></label>
    </div>
    {!value.model && <p>Для ручного выбора уровня укажите модель после проверки подключения.</p>}
    <p>Для быстрых ответов выберите low. Для более подробного разбора подойдут medium, high и xhigh. Чем выше уровень, тем дольше может готовиться ответ.</p>
  </>;
}

export function SettingsPage({ initial, initialSection, close, exit, saved }: {
  initialSection: "Codex" | "MCP-серверы";
  initial: Settings; close: () => void; exit: () => void; saved: (next: Settings) => Promise<void>;
}) {
  const [draft, set] = useState(initial);
  const [section, select] = useState<string>(initialSection);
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
  return <section className="settings-page">
    <header>
      <button autoFocus className="link" onClick={back} disabled={checking}><Icon name="chevron"/>Назад</button>
      <h1>Настройки</h1>
      <p>{activeProfile(draft)}</p>
    </header>
    <nav aria-label="Разделы настроек">{sections.map(item => <button key={item.name} aria-pressed={section === item.name}
      disabled={checking} onClick={() => { select(item.name); report(""); }}><Icon name={item.icon}/>{item.name}</button>)}</nav>
    <div className="settings-scroll" key={section}>
      <fieldset disabled={checking} className="fields">
        {section === "Codex" && <CodexSettings info={info} value={draft.codex} change={codex => set({ ...draft, codex })} connect={connect} run={run}/>}
        {section === "Агенты" && <AgentList {...props}/>}
        {section === "MCP-серверы" && <ServerList {...props} connect={connect} discovered={info?.servers}/>}
        {section === "Звук" && <Sound value={draft.audio} change={audio => set({ ...draft, audio })} paste={paste}/>}
      </fieldset>
    </div>
    <footer>
      <div>{checking && <span role="status">Подождите…</span>}{error && <span role="alert">{error}</span>}</div>
      <button className="small-action" onClick={back} disabled={checking}>Отмена</button>
      <button className="primary" disabled={checking || transfer.busy || !changed} onClick={() => run(async () => {
        if (draft.agents.some(agent => !agent.fingerprint)) throw Error("Найдите и проверьте добавленных агентов.");
        if (draft.servers.some(server => server.kind !== "codex" && !server.fingerprint)) throw Error("Проверьте добавленные MCP-серверы.");
        if (draft.servers.some(server => server.enabled && !server.tools.length)) throw Error("Проверьте включённые MCP-серверы или отключите их.");
        const approved = [...transfer.confirmedValues(draft.audio.model), ...draft.agents.flatMap(confirmedValues), ...draft.servers.flatMap(confirmedValues)];
        await saved(await preferences.save(draft, approved));
      })}>Сохранить</button>
    </footer>
    {transfer.dialog}
    {leave && <Dialog title="Выйти без сохранения?" close={() => confirmLeave(undefined)}>
      <p>Изменения настроек будут потеряны.</p>
      <div className="dialog-actions">
        <button className="small-action" onClick={() => confirmLeave(undefined)}>Остаться</button>
        <button className="cancel" disabled={checking} onClick={leave}>Выйти без сохранения</button>
      </div>
    </Dialog>}
  </section>;
}
