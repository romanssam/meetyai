import { invoke } from "@tauri-apps/api/core";
import type { Agent, CodexInfo, Server, Settings } from "../domain/settings";

export const preferences = {
  read: () => invoke<Settings>("get_settings"),
  save: (settings: Settings, confirmedValues: string[]) => invoke<Settings>("save_settings", { settings, confirmedValues }),
  codex: () => invoke<CodexInfo>("check_codex"),
  login: () => invoke<void>("login_codex"),
  inspect: (agent: Agent, confirmedValues: string[]) =>
    invoke<Agent>("inspect_agent", { agent, confirmedValues }),
  inspectServer: (server: Server, confirmedValues: string[]) =>
    invoke<Server>("inspect_mcp", { server, confirmedValues }),
  agent: (agent: Agent, trusted: boolean, confirmedValues: string[]) =>
    invoke<Agent>("check_agent", { agent, trusted, confirmedValues }),
  server: (server: Server, trusted: boolean, confirmedValues: string[]) =>
    invoke<Server>("check_mcp", { server, trusted, confirmedValues }),
};
