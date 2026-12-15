import { createContext, useContext, useMemo } from "react";
import Markdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import type { Parent, RootContent } from "hast";
import type { Root } from "mdast";
import { Button } from "@ui-sdk/react/button";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import type { Evidence, WorkStep } from "../domain/meeting";
import { Icon } from "./Marks";
import "../markdown.css";

type Links = { evidence: Evidence[]; open: (id: number) => void };
const Sources = createContext<Links | null>(null);

function numericNotes() {
  return (tree: Root) => {
    tree.children = tree.children.map(node => {
      if (node.type !== "definition" || !/^\d+$/.test(node.identifier) || /^https?:\/\//i.test(node.url)) return node;
      return { type: "paragraph", children: [{ type: "text", value: "[" + node.identifier + "]: " + node.url + (node.title ? " " + node.title : "") }] };
    });
  };
}

function sourceAddress(url?: string | null) {
  if (!url || !/^https?:\/\//i.test(url)) return;
  try { return new URL(url).href; }
  catch { return; }
}

function numberedSources() {
  return function visit(parent: Parent) {
    parent.children = parent.children.flatMap<RootContent>(node => {
      if (node.type === "element" && !["a", "code", "pre"].includes(node.tagName)) visit(node);
      if (node.type !== "text" || !node.value.includes("[")) return node;
      return node.value.split(/(\[\d+\])/).map<RootContent>((value, index) => {
        const text = { type: "text" as const, value };
        return index % 2 === 0 ? text : {
          type: "element", tagName: "a", properties: { citation: value }, children: [text],
        };
      });
    });
  };
}

const components: Components = {
  a: function SourceLink({ node, href, children }) {
    const links = useContext(Sources);
    const citation = node?.properties.citation;
    const address = sourceAddress(href);
    const source = links?.evidence.find(item => citation
      ? citation === "[" + item.number + "]"
      : address && address === sourceAddress(item.link));
    if (!links || !source) return children;
    return <Button className="cite" onClick={() => links.open(source.id)} title={source.title}
      pendingAnnouncement="Открываем источник">{children}</Button>;
  },
  img: ({ alt }) => alt,
  table: ({ children }) => <div className="markdown-table"><table>{children}</table></div>,
};

export function AnswerText({ text, streaming, ...links }: Links & { text: string; streaming: boolean }) {
  const content = useMemo(() =>
    <Markdown components={components} remarkPlugins={[remarkGfm, numericNotes]} rehypePlugins={[numberedSources]}>
      {text}
    </Markdown>, [text]);
  return <div className={streaming ? "answer-text typing" : "answer-text"}>
    <Sources value={links}>{content}</Sources>
  </div>;
}

const labels = { running: "Выполняется", completed: "Готово", error: "Ошибка", interrupted: "Прервано" };

export function WorkHistory({ steps = [], evidence, open }: Links & { steps?: WorkStep[] }) {
  return <Collapsible className="work-history">
    <CollapsibleTrigger><Icon name="chevron" size={15}/><span>Ход работы</span></CollapsibleTrigger>
    <CollapsiblePanel>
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
          return <Button className="link" key={id} onClick={() => open(id)} pendingAnnouncement="Открываем источник">
            {item ? "Источник [" + item.number + "]" : "Источник " + (index + 1)} <Icon name="open" size={13}/>
          </Button>;
        })}
      </li>)}</ol>
    </CollapsiblePanel>
  </Collapsible>;
}
