import { useEffect, useRef } from "react";
import { ScrollArea, ScrollAreaContent, ScrollAreaViewport } from "@ui-sdk/react/scroll-area";
import { SoundWave, Icon } from "./Marks";
import { sourceName, type Capture } from "./format";

function emptyHint({ session, devices, configuration }: Capture) {
  switch (session.phase) {
    case "starting": return "Подключаем выбранные источники звука.";
    case "running": return "Строка появится, когда T-one распознает первые слова.";
    case "stopping": return "Закрываем выбранные источники звука.";
    case "stopped": return "В этом сеансе не было распознанной речи.";
    case "error": return "Проверьте сообщение в панели источников и повторите запуск.";
  }
  if (devices.loading) return "Получаем список устройств Windows.";
  if (!devices.outputs.length) return "Подключите устройство вывода и обновите список.";
  if (!configuration.output) return "Выберите выход Windows и нажмите «Начать».";
  if (configuration.microphoneEnabled && !configuration.input) return "Выберите вход микрофона или выключите его.";
  return "Нажмите «Начать» и включите видео или звонок.";
}

export function Transcript({ capture }: { capture: Capture }) {
  const { session } = capture;
  const { lines, phase } = session;
  const scroll = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  useEffect(() => {
    if (!lines.length) follow.current = true;
    const el = scroll.current;
    if (el && follow.current) el.scrollTop = el.scrollHeight;
  }, [lines]);
  const running = phase === "running" || phase === "starting";
  const emptyTitle = phase === "running" ? "Ожидание речи" : phase === "stopped" ? "Реплик пока нет" : "Здесь появится речь";
  return <section className="transcript pane">
    <header className="pane-head"><Icon name="transcript"/><h2 id="feed-title">Лента реплик</h2><span className="count">{lines.length}</span></header>
    <ScrollArea className="transcript-scroll">
      <ScrollAreaViewport className="feed" ref={scroll} role="region" aria-label="Лента реплик" tabIndex={0} onScroll={e => {
        const el = e.currentTarget;
        follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
      }}>
        {lines.length ? <ScrollAreaContent render={<ol/>} className="lines">
          {lines.map(line => <li key={line.source + ":" + line.id} className={`line ${line.source}`}>
            <span className="line-icon"><Icon name={line.source}/></span>
            <div><span className="source-name">{sourceName[line.source]}</span>
              <p>{line.text}{running && !line.finalText && <span className="cursor" aria-label="Речь продолжается" />}</p>
            </div>
          </li>)}
        </ScrollAreaContent> : <ScrollAreaContent className="feed-empty">
          <SoundWave/><h3>{emptyTitle}</h3><p>{emptyHint(capture)}</p>
        </ScrollAreaContent>}
      </ScrollAreaViewport>
    </ScrollArea>
  </section>;
}
