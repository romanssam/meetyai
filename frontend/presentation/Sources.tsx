import { Field, FieldLabel } from "@ui-sdk/react/field";
import { Switch, SwitchThumb } from "@ui-sdk/react/switch";
import type { Device } from "../domain/capture";
import { Choice } from "./Choice";
import type { Capture } from "./format";
import { Icon } from "./Marks";

function deviceOptions(devices: Device[], selected: string, placeholder: string, missing: string) {
  const items = devices.map(device => {
    const peers = devices.filter(other => other.name === device.name && other.id !== device.id);
    let length = 7;
    while (length < device.id.length && peers.some(other => other.id.slice(-length) === device.id.slice(-length))) length++;
    const label = peers.length ? device.name + " · " + device.id.slice(-length) : device.name;
    return { value: device.id, label, title: device.id };
  });
  if (selected && !devices.some(device => device.id === selected)) {
    items.unshift({ value: selected, label: missing, title: selected });
  }
  return [{ value: "", label: placeholder }, ...items];
}

type SourceFields = Pick<Capture, "configuration" | "busy" | "devices" | "setOutput" | "setInput" | "setMicrophoneEnabled">;

export function Sources({ capture }: { capture: SourceFields }) {
  const { configuration, busy, devices, setOutput, setInput, setMicrophoneEnabled } = capture;
  const { output, input, microphoneEnabled } = configuration;
  const outputHint = devices.loading ? "Поиск устройств…" : devices.outputs.length ? "Выберите выход Windows" : "Нет доступных выходов";
  const inputHint = !microphoneEnabled ? "Выключен" : devices.inputs.length ? "Выберите вход Windows" : "Нет доступных входов";
  return <>
    <Field className="source-field">
      <FieldLabel className="field-heading"><Icon name="system" size={15}/>Системный звук</FieldLabel>
      <div className="select-wrap">
        <Choice label="Системный звук" value={output} disabled={busy || !devices.outputs.length} onValueChange={setOutput}
          items={deviceOptions(devices.outputs, output, outputHint, "Выход недоступен")}/>
      </div>
    </Field>
    <div className="source-field">
      <label className="field-heading mic-switch"><Icon name="microphone" size={15}/>Микрофон
        <Switch aria-label="Включить микрофон" checked={microphoneEnabled} disabled={busy} onCheckedChange={setMicrophoneEnabled}
          data-agent-confirm="Изменить использование микрофона при захвате"><SwitchThumb/></Switch>
      </label>
      <div className="select-wrap">
        <Choice label="Вход микрофона" value={microphoneEnabled ? input : ""} disabled={busy || !microphoneEnabled || !devices.inputs.length}
          onValueChange={setInput} items={deviceOptions(devices.inputs, input, inputHint, "Микрофон недоступен")}/>
      </div>
    </div>
  </>;
}
