import { Button } from "@ui-sdk/react/button";
import { Checkbox, CheckboxIndicator } from "@ui-sdk/react/checkbox";
import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Input } from "@ui-sdk/react/input";
import { Popover, PopoverContent, PopoverTrigger } from "@ui-sdk/react/popover";
import { Separator } from "@ui-sdk/react/separator";
import { Choice } from "./Choice";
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
        <Button onClick={() => void refreshDevices()} disabled={busy || devices.loading} aria-label="Обновить устройства" title="Обновить устройства">
          <Icon name="refresh" size={14}/><span>Обновить устройства</span>
        </Button>
        <Popover>
          <PopoverTrigger title="Каталог модели" aria-label="Каталог модели"><Icon name="settings" size={16}/><span>Каталог модели</span></PopoverTrigger>
          <PopoverContent aria-label="Каталог модели" className="model-settings" side="top" align="end" sideOffset={6}>
            <Field>
              <FieldLabel>Путь к локальной T-one</FieldLabel>
              <Input disabled={busy} value={configuration.model} onValueChange={setModel} placeholder="По умолчанию"/>
            </Field>
          </PopoverContent>
        </Popover>
      </div>
    </div>
    <div className="transport">
      <Sources capture={capture} />
      <Button className={busy ? "transport-button stop" : "transport-button"}
        data-agent-confirm={busy ? undefined : configuration.microphoneEnabled ? "Начать захват системного звука и микрофона" : "Начать захват системного звука"}
        disabled={busy ? session.phase === "stopping" : !canStart} onClick={() => void (busy ? stop() : start())}>
        <Icon name={busy ? "stop" : "play"} size={16}/>{busy ? (session.phase === "stopping" ? "Остановка…" : "Остановить") : "Начать"}
      </Button>
    </div>
    {feedback.length > 0 && <div className={`feedback ${devices.error || session.phase === "error" ? "failure" : ""}`} role="status">{feedback.map((message, i) => <p key={i}>{message}</p>)}</div>}
    <div className="shortcuts" aria-label="Сохранение захвата">
      <label>
        <Checkbox disabled={busy} checked={configuration.saveAudio} data-agent-confirm="Изменить сохранение звука на диск"
          onCheckedChange={checked => capture.setSaveAudio(checked === true)}><CheckboxIndicator/></Checkbox>Сохранить звук в WAV
      </label>
      <label>
        <Checkbox disabled={busy} checked={configuration.saveTranscript} data-agent-confirm="Изменить сохранение расшифровки на диск"
          onCheckedChange={checked => capture.setSaveTranscript(checked === true)}><CheckboxIndicator/></Checkbox>Сохранить полную расшифровку
      </label>
    </div>
    {(configuration.saveAudio || configuration.saveTranscript) && <p className="feedback">Папка записей · %LOCALAPPDATA%\meetyai\recordings</p>}
    <div className="shortcuts">
      <Icon name="keyboard" size={17}/>
      <div className="shortcut"><kbd>Ctrl+Alt+F9</kbd><span>Последние</span>
        <Choice label="Длительность выделения" disabled={busy} value={String(configuration.lookback)}
          items={[{ value: "20", label: "20 с" }, { value: "30", label: "30 с" }]}
          onValueChange={value => setLookback(value === "30" ? 30 : 20)}/>
      </div>
      <Separator className="shortcut-divider" orientation="vertical" decorative/>
      <div className="shortcut"><kbd>Ctrl+Alt+F10</kbd><span className={session.manualStart !== null ? "manual-open" : ""}>{session.manualStart !== null ? "Интервал открыт с " + time(session.manualStart) : "Начало и конец интервала"}</span></div>
    </div>
  </section>;
}
