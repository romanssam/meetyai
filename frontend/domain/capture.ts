export type Source = "system" | "microphone";
export type Lookback = 20 | 30;
export type Device = { id: string; name: string };
export type Devices = { outputs: Device[]; inputs: Device[]; warnings?: string[] };

export type CaptureConfiguration = {
  output: string;
  input: string;
  microphoneEnabled: boolean;
  saveAudio: boolean;
  saveTranscript: boolean;
  lookback: Lookback;
  model: string;
};

export const initialConfiguration: CaptureConfiguration = {
  output: "", input: "", microphoneEnabled: false, saveAudio: false, saveTranscript: false, lookback: 20, model: "",
};

export type CaptureRequest = {
  meetingKey?: string;
  output: string;
  microphone: string | null;
  lookback: Lookback;
  model: string;
  saveAudio?: boolean;
  saveTranscript?: boolean;
};

export function availableConfiguration(config: CaptureConfiguration, devices: Devices): CaptureConfiguration {
  return {
    ...config,
    output: devices.outputs.some(device => device.id === config.output) ? config.output : "",
    input: devices.inputs.some(device => device.id === config.input) ? config.input : "",
  };
}

export function captureRequest(config: CaptureConfiguration): CaptureRequest | null {
  if (!config.output || (config.microphoneEnabled && !config.input)) return null;
  return {
    output: config.output,
    microphone: config.microphoneEnabled ? config.input : null,
    lookback: config.lookback,
    model: config.model.trim(),
    ...(config.saveAudio && { saveAudio: true }),
    ...(config.saveTranscript && { saveTranscript: true }),
  };
}

export type CapturePhase = "idle" | "starting" | "running" | "stopping" | "stopped" | "error";
export type TranscriptLine = { source: Source; id: number; text: string; finalText: boolean };
export type Selection = { source: Source; id: number; text: string; startMs: number; endMs: number };
export type CaptureEvent =
  | ({ type: "line" } & TranscriptLine)
  | ({ type: "selection" } & Selection)
  | { type: "status"; state: "starting" | "running" | "stopped" | "error"; message: string }
  | { type: "manual"; open: boolean; atMs: number }
  | { type: "notice"; message: string };

export type CaptureSession = {
  phase: CapturePhase;
  message: string;
  notice: string;
  lines: TranscriptLine[];
  selections: Selection[];
  manualStart: number | null;
};

export const emptySession: CaptureSession = {
  phase: "idle", message: "", notice: "", lines: [], selections: [], manualStart: null,
};

export function captureInProgress(phase: CapturePhase) {
  return phase === "starting" || phase === "running" || phase === "stopping";
}

export type SessionAction = CaptureEvent
  | { type: "begin" | "stop" }
  | { type: "stopFailed"; phase: "starting" | "running"; message: string };

export function updateSession(state: CaptureSession, action: SessionAction): CaptureSession {
  if (action.type === "begin") return captureInProgress(state.phase) ? state : { ...emptySession, phase: "starting" };
  if (!captureInProgress(state.phase)) return state;
  if (action.type === "stop") return { ...state, phase: "stopping", notice: "" };
  if (action.type === "stopFailed") return { ...state, phase: action.phase, notice: action.message };
  if (action.type === "status") {
    if (action.state === "stopped" || action.state === "error") {
      return { ...state, phase: action.state, manualStart: null, message: action.message };
    }
    if (state.phase === "stopping" || (state.phase === "running" && action.state === "starting")) return state;
    return { ...state, phase: action.state, message: action.message };
  }
  if (state.phase === "stopping" && (action.type === "line" || action.type === "manual")) return state;
  switch (action.type) {
    case "notice": return { ...state, notice: action.message };
    case "manual": return { ...state, manualStart: action.open ? action.atMs : null };
    case "line": {
      if (!action.text.trim()) return state;
      const { type: _, ...line } = action;
      const index = state.lines.findLastIndex(current => current.source === line.source && current.id === line.id);
      if (index < 0) return { ...state, lines: [...state.lines, line] };
      if (state.lines[index].finalText) return state;
      const lines = state.lines.slice();
      lines[index] = line;
      return { ...state, lines };
    }
    case "selection": {
      const { type: _, ...selection } = action;
      if (state.selections.some(current => current.id === selection.id && current.source === selection.source)) return state;
      return { ...state, selections: [selection, ...state.selections] };
    }
  }
}
