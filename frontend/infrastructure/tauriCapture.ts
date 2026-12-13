import { Channel, invoke } from "@tauri-apps/api/core";
import type { CaptureGateway } from "../application/CaptureGateway";
import type { CaptureEvent, Devices } from "../domain/capture";

let pageId: number | undefined;

export const tauriCapture: CaptureGateway = {
  async devices() {
    const { pageId: current, ...devices } = await invoke<Devices & { pageId: number }>("devices");
    pageId = current;
    return devices;
  },
  start: (config, receive, attempt) => invoke<void>("start_session", { config, pageId, attempt, onEvent: new Channel<CaptureEvent>(receive) }),
  stop: attempt => invoke<void>("stop_session", { pageId, attempt }),
};
