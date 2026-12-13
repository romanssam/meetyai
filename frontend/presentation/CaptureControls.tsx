import type { Capture } from "./format";
import { phaseName, time } from "./format";
import { Icon } from "./Marks";
import { Sources } from "./Sources";

export function CaptureControls({ capture }: { capture: Capture }) {
  const { session, devices, configuration, busy, canStart, start, stop, refreshDevices, setLookback, setModel } = capture;
  const feedback = [devices.error, ...(devices.warnings ?? []), session.message, session.notice].filter(Boolean);
  return <section className="console" aria-labelledby="sources-title">
    <div className="console-top">
      <div className="source-status"><h2 id="sources-title">Источники звука</h2>
        <span className={`status ${session.phase}`} role="status"><i />{phaseName[session.phase]}</span>
      </div>
      <div className="console-tools">
        <button type="button" onClick={() => void refreshDevices()} disabled={busy || devices.loading} aria-label="Обновить устройства" title="Обновить устройства">
          <Icon name="refresh" size={14}/><span>Обновить устройства</span>
        </button>
        <details className="model-settings"><summary title="Каталог модели" aria-label="Каталог модели"><Icon name="settings" size={16}/><span>Каталог модели</span></summary>
          <label>Путь к локальной T-one<input type="text" disabled={busy} value={configuration.model} onChange={event => setModel(event.target.value)} placeholder="По умолчанию" /></label>
        </details>
      </div>
    </div>
    <div className="transport">
      <Sources capture={capture} />
      <button className={busy ? "transport-button stop" : "transport-button"} type="button"
        disabled={busy ? session.phase === "stopping" : !canStart} onClick={() => void (busy ? stop() : start())}>
        <Icon name={busy ? "stop" : "play"} size={16}/>{busy ? (session.phase === "stopping" ? "Остановка…" : "Остановить") : "Начать"}
      </button>
    </div>
    {feedback.length > 0 && <div className={`feedback ${devices.error || session.phase === "error" ? "failure" : ""}`} role="status">{feedback.map((message, i) => <p key={i}>{message}</p>)}</div>}
    <div className="shortcuts" aria-label="Сохранение захвата">
      <label><input type="checkbox" disabled={busy} checked={configuration.saveAudio}
        onChange={event => capture.setSaveAudio(event.target.checked)} /> Сохранить звук в WAV</label>
      <label><input type="checkbox" disabled={busy} checked={configuration.saveTranscript}
        onChange={event => capture.setSaveTranscript(event.target.checked)} /> Сохранить полную расшифровку</label>
    </div>
    {(configuration.saveAudio || configuration.saveTranscript) && <p className="feedback">Папка записей · %LOCALAPPDATA%\meetyai\recordings</p>}
    <div className="shortcuts">
      <Icon name="keyboard" size={17}/>
      <div className="shortcut"><kbd>Ctrl+Alt+F9</kbd><span>Последние</span><select aria-label="Длительность выделения" disabled={busy} value={configuration.lookback}
        onChange={event => setLookback(event.target.value === "30" ? 30 : 20)}><option value="20">20 с</option><option value="30">30 с</option></select></div>
      <span className="shortcut-divider" aria-hidden="true"/>
      <div className="shortcut"><kbd>Ctrl+Alt+F10</kbd><span className={session.manualStart !== null ? "manual-open" : ""}>{session.manualStart !== null ? "Интервал открыт с " + time(session.manualStart) : "Начало и конец интервала"}</span></div>
    </div>
  </section>;
}
