import type { Capture } from "./format";
import { Icon } from "./Marks";

import type { Device } from "../domain/capture";

function DeviceOptions({ devices }: { devices: Device[] }) {
  return devices.map(device => {
    const peers = devices.filter(other => other.name === device.name && other.id !== device.id);
    let length = 7;
    while (length < device.id.length && peers.some(other => other.id.slice(-length) === device.id.slice(-length))) length++;
    const label = peers.length ? device.name + " · " + device.id.slice(-length) : device.name;
    return <option key={device.id} value={device.id} title={device.id}>{label}</option>;
  });
}

type SourceFields = Pick<Capture, "configuration" | "busy" | "devices" | "setOutput" | "setInput" | "setMicrophoneEnabled">;

export function Sources({ capture, prefix = "" }: { capture: SourceFields; prefix?: string }) {
  const outputId = prefix + "output";
  const { configuration, busy, devices, setOutput, setInput, setMicrophoneEnabled } = capture;
  const { output, input, microphoneEnabled } = configuration;
  return <>
    <div className="source-field">
      <label className="field-heading" htmlFor={outputId}><Icon name="system" size={15}/>Системный звук</label>
      <div className="select-wrap"><select id={outputId} value={output} disabled={busy || !devices.outputs.length} onChange={event => setOutput(event.target.value)}>
        <option value="">{devices.loading ? "Поиск устройств…" : devices.outputs.length ? "Выберите выход Windows" : "Нет доступных выходов"}</option>
        {output && !devices.outputs.some(item => item.id === output) && <option value={output}>Выход недоступен</option>}
        <DeviceOptions devices={devices.outputs} />
      </select><Icon name="chevron" size={13}/></div>
    </div>
    <div className="source-field">
      <label className="field-heading mic-switch"><Icon name="microphone" size={15}/>Микрофон
        <input type="checkbox" aria-label="Включить микрофон" checked={microphoneEnabled} disabled={busy} onChange={event => setMicrophoneEnabled(event.target.checked)}/>
        <span className="switch-track" aria-hidden="true"/>
      </label>
      <div className="select-wrap"><select id={prefix + "input"} aria-label="Вход микрофона" value={microphoneEnabled ? input : ""} disabled={busy || !microphoneEnabled || !devices.inputs.length} onChange={event => setInput(event.target.value)}>
        <option value="">{!microphoneEnabled ? "Выключен" : devices.inputs.length ? "Выберите вход Windows" : "Нет доступных входов"}</option>
        {input && !devices.inputs.some(item => item.id === input) && <option value={input}>Микрофон недоступен</option>}
        <DeviceOptions devices={devices.inputs} />
      </select><Icon name="chevron" size={13}/></div>
    </div>
  </>;
}
