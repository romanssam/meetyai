import type { CaptureEvent, CaptureRequest, Devices } from "../domain/capture";

export interface CaptureGateway {
  devices(): Promise<Devices>;
  start(config: CaptureRequest, receive: (event: CaptureEvent) => void, attempt: string): Promise<void>;
  stop(attempt: string): Promise<void>;
}
