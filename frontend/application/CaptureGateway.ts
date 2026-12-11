import type { CaptureEvent, CaptureRequest, Devices } from "../domain/capture";

export interface CaptureGateway {
  devices(): Promise<Devices>;
  start(config: CaptureRequest, receive: (event: CaptureEvent) => void): Promise<void>;
  stop(): Promise<void>;
}
