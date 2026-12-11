import type { CapturePhase, Source } from "../domain/capture";
import type { useCaptureSession } from "../application/useCaptureSession";

export type Capture = ReturnType<typeof useCaptureSession>;
export const sourceName: Record<Source, string> = {
  system: "Системный звук",
  microphone: "Микрофон",
};
export const phaseName: Record<CapturePhase, string> = {
  idle: "Захват выключен",
  starting: "Запуск",
  running: "Захват включён",
  stopping: "Остановка",
  stopped: "Захват остановлен",
  error: "Ошибка захвата",
};

export function time(ms: number) {
  const seconds = Math.floor(ms / 1000);
  const mm = Math.floor(seconds / 60).toString().padStart(2, "0");
  const ss = (seconds % 60).toString().padStart(2, "0");
  return `${mm}:${ss},${Math.floor((ms % 1000) / 100)}`;
}
