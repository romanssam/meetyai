import type { ReactNode } from "react";
import type { Evidence, WorkStep } from "../domain/meeting";
import { Icon } from "./Marks";

type Links = { evidence: Evidence[]; open: (id: number) => void };

function inline(text: string, { evidence, open }: Links) {
  return text.split(/(\*\*[^*\n]+\*\*|`[^`\n]+`|\[[^\[\]\n]+\]\([^\s)]+\)|\[\d+\])/g).map((part, index) => {
    if (index % 2 === 0) return part;
    if (part.startsWith("**")) return <strong key={index}>{part.slice(2, -2)}</strong>;
    if (part.startsWith("`")) return <code key={index}>{part.slice(1, -1)}</code>;
    const link = /^\[(.+)\]\((.+)\)$/.exec(part);
    const item = link
      ? evidence.find(source => source.link === link[2] && /^https?:\/\//i.test(link[2]))
      : evidence.find(source => part === "[" + source.number + "]");
    if (!item) return link ? link[1] : part;
    return <button className="cite" key={index} onClick={() => open(item.id)} title={item.title}>{link ? link[1] : part}</button>;
  });
}

const bullet = /^\s*([-*+]|\d+[.)])\s+(.*)/;
const fence = /^\s*```/;

export function AnswerText({ text, streaming, ...links }: Links & { text: string; streaming: boolean }) {
  const lines = text.split(/\r?\n/);
  const blocks: ReactNode[] = [];
  for (let i = 0; i < lines.length;) {
    const start = i;
    const line = lines[i++];
    if (!line.trim()) continue;
    if (fence.test(line)) {
      const code = [];
      while (i < lines.length && !fence.test(lines[i])) code.push(lines[i++]);
      i++;
      blocks.push(<pre key={start}><code>{code.join("\n")}</code></pre>);
      continue;
    }
    const first = bullet.exec(line);
    if (first) {
      const ordered = /^\d/.test(first[1]);
      const items = [first[2]];
      while (i < lines.length) {
        const next = bullet.exec(lines[i]);
        if (!next || /^\d/.test(next[1]) !== ordered) break;
        items.push(next[2]);
        i++;
      }
      const content = items.map((item, index) => <li key={index}>{inline(item, links)}</li>);
      blocks.push(ordered ? <ol start={parseInt(first[1], 10)} key={start}>{content}</ol> : <ul key={start}>{content}</ul>);
      continue;
    }
    const paragraph = [line];
    while (i < lines.length && lines[i].trim() && !fence.test(lines[i]) && !bullet.test(lines[i])) paragraph.push(lines[i++]);
    blocks.push(<p key={start}>{inline(paragraph.join("\n"), links)}</p>);
  }
  return <div className={streaming ? "answer-text typing" : "answer-text"}>{blocks}</div>;
}

const labels = { running: "Выполняется", completed: "Готово", error: "Ошибка", interrupted: "Прервано" };

export function WorkHistory({ steps = [], evidence, open }: Links & { steps?: WorkStep[] }) {
  return <details className="work-history">
    <summary><Icon name="chevron" size={15}/><span>Ход работы</span></summary>
    {!steps.length && <small>Событий пока нет.</small>}
    <ol>{steps.map(step => <li key={step.id}>
      <div className="step-heading">
        {step.kind === "tool" && <strong>{step.server && <span>{step.server} · </span>}{step.tool}</strong>}
        {step.kind === "summary" && <strong>Сводка Codex</strong>}
        <span className={"step-" + step.status}>{labels[step.status]}</span>
        {step.durationMs != null && <time>{step.durationMs} мс</time>}
      </div>
      {step.params && <code>{step.params}</code>}
      {step.detail && <p>{step.detail}</p>}
      {step.evidenceIds.map((id, index) => {
        const item = evidence.find(source => source.id === id);
        return <button className="link" key={id} onClick={() => open(id)}>
          {item ? "Источник [" + item.number + "]" : "Источник " + (index + 1)} <Icon name="open" size={13}/>
        </button>;
      })}
    </li>)}</ol>
  </details>;
}
