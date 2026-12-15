import { Button } from "@ui-sdk/react/button";
import type { Selection } from "../domain/capture";
import { Icon } from "./Marks";
import { sourceName, time } from "./format";

export function Fragments({ clips, send, disabled }: { clips: Selection[]; send?: (clip: Selection) => void; disabled?: boolean }) {
  const count = new Set(clips.map(clip => clip.id)).size;
  return <aside className="fragments pane" aria-labelledby="fragments-title">
    <header className="pane-head"><Icon name="bookmark"/><h2 id="fragments-title">Фрагменты</h2><span className="count">{count}</span></header>
    {clips.length ? <ol className="clip-list" aria-label="Выделенные фрагменты">{clips.map(clip => <li key={clip.id + ":" + clip.source}>
      <span className="clip-range">{time(clip.startMs)} – {time(clip.endMs)}</span>
      <span className={`clip-source ${clip.source}`}><Icon name={clip.source} size={13} />{sourceName[clip.source]}</span>
      <p>{clip.text || "Нет распознанной речи"}</p>
      {send && clip.text.trim() && <Button className="small-action" disabled={disabled} data-agent-confirm="Отправить фрагмент расшифровки в чат"
        onClick={() => send(clip)}>В чат <Icon name="send" size={13}/></Button>}
    </li>)}</ol> : <div className="clips-empty"><span className="bookmark-outline"><Icon name="bookmark" size={19}/></span><p>Пока нет фрагментов</p><small>Здесь будут текст и границы выделенных интервалов.</small></div>}
  </aside>;
}
