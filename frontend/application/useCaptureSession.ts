import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import {
  availableConfiguration, captureInProgress, captureRequest, emptySession, initialConfiguration, updateSession,
  type CaptureConfiguration, type Devices, type Lookback,
} from "../domain/capture";
import { CaptureConnection } from "./CaptureConnection";
import type { CaptureGateway } from "./CaptureGateway";

const noDevices: Devices = { outputs: [], inputs: [] };

export function useCaptureSession(gateway: CaptureGateway, meetingKey?: string, defaults = initialConfiguration) {
  const [session, dispatch] = useReducer(updateSession, emptySession);
  const [configuration, setConfiguration] = useState(defaults);
  const [devices, setDevices] = useState({ ...noDevices, loading: true, error: "" });
  const deviceRequest = useRef(0);
  const connection = useMemo(() => new CaptureConnection(gateway, dispatch), [gateway]);
  const busy = captureInProgress(session.phase);
  useEffect(() => {
    if (!connection.active) setConfiguration(defaults);
  }, [defaults, connection]);

  const refreshDevices = useCallback(async () => {
    if (connection.active) return;
    const request = ++deviceRequest.current;
    setDevices(previous => ({ ...previous, loading: true, error: "" }));
    let next = noDevices;
    let error = "";
    try {
      next = await gateway.devices();
    } catch (cause) {
      error = "Не удалось получить список устройств. " + String(cause);
    }
    if (request !== deviceRequest.current) return;
    setDevices({ ...next, loading: false, error });
    setConfiguration(previous => availableConfiguration(previous, next));
  }, [gateway, connection]);

  useEffect(() => {
    void refreshDevices();
    return () => {
      deviceRequest.current++;
      connection.disconnect();
    };
  }, [connection, refreshDevices]);

  function configure(patch: Partial<CaptureConfiguration>) {
    if (!connection.active) setConfiguration(previous => ({ ...previous, ...patch }));
  }

  const request = captureRequest(availableConfiguration(configuration, devices));
  const canStart = !busy && !devices.loading && request !== null;
  return {
    session, devices, configuration, canStart, busy, refreshDevices,
    setOutput: (output: string) => configure({ output }),
    setInput: (input: string) => configure({ input }),
    setModel: (model: string) => configure({ model }),
    setLookback: (lookback: Lookback) => configure({ lookback }),
    setMicrophoneEnabled: (microphoneEnabled: boolean) => configure({ microphoneEnabled }),
    setSaveAudio: (saveAudio: boolean) => configure({ saveAudio }),
    setSaveTranscript: (saveTranscript: boolean) => configure({ saveTranscript }),
    start: async () => { if (canStart && request) await connection.start({ ...request, meetingKey }); },
    stop: () => connection.stop(),
  };
}
