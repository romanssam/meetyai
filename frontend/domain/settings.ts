import type { CaptureConfiguration } from "./capture";

export type Program = {
  key: string;
  name: string;
  path: string;
  args: string[];
  fingerprint: string;
};
export type Agent = Program & { kind: "claude" | "cli" };
export type Tool = { name: string; inputSchema: Record<string, unknown> };
export type Server = Program & {
  kind: "codex" | "stdio" | "https";
  url: string;
  secretEnv: string;
  environmentId: string | null;
  enabled: boolean;
  allowedTools: string[];
  version: string;
  tools: Tool[];
};
export type Settings = {
  revision: number;
  codex: { model: string; effort: string; summary: "auto" | "none" };
  activeAgent: string;
  agents: Agent[];
  servers: Server[];
  audio: CaptureConfiguration;
};
export type CodexInfo = {
  signedIn: boolean;
  models: { id: string; efforts: string[]; defaultEffort: string }[];
  servers: Server[];
};

export function agentName(settings: Settings, key = settings.activeAgent) {
  if (key === "codex") return "Codex";
  return settings.agents.find(agent => agent.key === key)?.name ?? "Внешний агент";
}

export function activeProfile(settings: Settings) {
  if (settings.activeAgent !== "codex") return agentName(settings) + " · Модель и рассуждение определяются агентом";
  return ["Codex", settings.codex.model || "Автовыбор модели", settings.codex.effort].join(" · ");
}
