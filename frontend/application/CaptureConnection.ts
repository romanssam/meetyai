import type { CaptureEvent, CaptureRequest, SessionAction } from "../domain/capture";
import type { CaptureGateway } from "./CaptureGateway";

type Status = Extract<CaptureEvent, { type: "status" }>;
type Run = {
  attempt: string;
  started: Promise<void>;
  stopping?: Promise<void>;
  terminalReceived?: () => void;
  phase: "starting" | "running";
  terminal?: Status;
};

export class CaptureConnection {
  private current: Run | null = null;

  constructor(
    private readonly gateway: CaptureGateway,
    private readonly publish: (event: SessionAction) => void,
  ) {}

  get active() { return this.current !== null; }

  private finish(run: Run, status: Status) {
    if (this.current !== run) return;
    this.current = null;
    this.publish(status);
  }

  private receive(run: Run, event: CaptureEvent) {
    if (this.current !== run || run.terminal) return;
    if (event.type === "status") {
      if (event.state === "stopped" || event.state === "error") {
        run.terminal = event;
        run.terminalReceived?.();
        if (!run.stopping) this.finish(run, event);
        return;
      }
      run.phase = event.state;
    }
    this.publish(event);
  }

  async start(config: CaptureRequest) {
    if (this.current) return;
    const run: Run = { attempt: crypto.randomUUID(), started: Promise.resolve(), phase: "starting" };
    this.current = run;
    this.publish({ type: "begin" });
    run.started = Promise.resolve().then(() => this.gateway.start(config, event => this.receive(run, event), run.attempt));
    try {
      await run.started;
    } catch (error) {
      this.finish(run, { type: "status", state: "error", message: String(error) });
    }
  }

  async stop() {
    const run = this.current;
    if (!run || run.stopping) return;
    this.publish({ type: "stop" });
    const eventsDrained = new Promise<void>(resolve => { run.terminalReceived = resolve; });
    run.stopping = run.started.then(async () => {
      if (!run.terminal) await this.gateway.stop(run.attempt);
      await eventsDrained;
    });
    try {
      await run.stopping;
      if (run.terminal) this.finish(run, run.terminal);
    } catch (error) {
      if (this.current !== run) return;
      if (run.terminal) return this.finish(run, run.terminal);
      run.stopping = undefined;
      run.terminalReceived = undefined;
      this.publish({ type: "stopFailed", phase: run.phase, message: "Не удалось остановить захват. " + String(error) });
    }
  }

  disconnect() {
    const run = this.current;
    this.current = null;
    run?.terminalReceived?.();
    if (run && !run.stopping) void run.started.then(() => this.gateway.stop(run.attempt)).catch(() => {});
  }
}
