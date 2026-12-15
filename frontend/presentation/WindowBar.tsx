import { useEffect, useState, type ReactNode } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Button } from "@ui-sdk/react/button";

export function WindowBar({ children, tools }: { children?: ReactNode; tools?: ReactNode }) {
  const [app] = useState(() => isTauri() ? getCurrentWindow() : null);
  const [maximized, setMaximized] = useState(false);
  const [error, setError] = useState("");
  const sizeLabel = maximized ? "Восстановить окно" : "Развернуть окно";

  useEffect(() => {
    if (!app) return;
    const sync = () => {
      void app.isMaximized().then(setMaximized, () => setError("Не удалось определить размер окна"));
    };
    sync();
    window.addEventListener("resize", sync);
    return () => window.removeEventListener("resize", sync);
  }, [app]);

  async function run(action: "minimize" | "toggleMaximize" | "startDragging" | "close") {
    if (!app) return;
    setError("");
    try {
      await app[action]();
    } catch (cause) {
      setError(String(cause));
    }
  }

  return <header className="window-bar">
    {children}
    <div className="window-drag" onMouseDown={event => {
      if (event.button !== 0 || (event.detail !== 1 && event.detail !== 2)) return;
      event.preventDefault();
      void run(event.detail === 2 ? "toggleMaximize" : "startDragging");
    }}/>
    {error && <div className="window-error" role="alert">
      <span title={error}>Не удалось выполнить действие с окном</span>
      <Button className="link" onClick={() => setError("")}>Скрыть</Button>
    </div>}
    {tools}
    <div className="window-actions">
      <Button aria-label="Свернуть окно" title="Свернуть" disabled={!app} onClick={() => run("minimize")}>
        <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true" stroke="currentColor">
          <path d="M2 7.5h10"/>
        </svg>
      </Button>
      <Button aria-label={sizeLabel} title={sizeLabel} disabled={!app} onClick={() => run("toggleMaximize")}>
        <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true" stroke="currentColor" fill="none">
          {maximized ? <path d="M1.5 4.5h8v8h-8zM4.5 4.5v-3h8v8h-3"/> : <rect x="2.5" y="2.5" width="9" height="9" rx="1"/>}
        </svg>
      </Button>
      <Button className="window-close" aria-label="Закрыть окно" title="Закрыть" disabled={!app}
        data-agent-confirm="Закрыть окно MeetyAI" onClick={() => run("close")}>
        <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true" stroke="currentColor" strokeWidth="1.2">
          <path d="m2 2 10 10M2 12 12 2"/>
        </svg>
      </Button>
    </div>
  </header>;
}
