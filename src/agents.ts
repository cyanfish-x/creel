import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Strings } from "./locales/en";
import type { ModeOption } from "./models";

export type AgentId = string;
export type ProfileChannel = "cli" | "desktop" | string;

export type PermissionModeDescriptor = {
  value: string;
  tone?: "danger" | string;
};

export type ProfileDescriptor = {
  id: string;
  channel: ProfileChannel;
  canCreate: boolean;
  defaultCreate: boolean;
  appDataDir?: string;
};

export type CliCommandsDescriptor = {
  login: string;
  update?: string;
  install?: string;
  installAlt?: string;
};

export type AgentCapabilities = {
  streaming: boolean;
  cancel: boolean;
  historyList: boolean;
  historyLoad: boolean;
  historyPagination: boolean;
  models: boolean;
  reasoningEffort: boolean;
  approvals: boolean;
  images: boolean;
  skills: boolean;
  steer?: boolean;
  structuredSkillInput: boolean;
  slashCommands: boolean;
  nativeSearch: boolean;
  quotaUsage: boolean;
  tokenStats: boolean;
  selfInstall: boolean;
  selfUpdate: boolean;
  supportsProfiles: boolean;
  needsHistoryCwdForStats: boolean;
};

export type AgentDescriptor = {
  id: AgentId;
  name: string;
  icon: string;
  custom?: boolean;
  defaultPermissionMode: string;
  permissionModes: PermissionModeDescriptor[];
  defaultSource: string;
  profiles: ProfileDescriptor[];
  cli: CliCommandsDescriptor;
  capabilities: AgentCapabilities;
};

export type CustomAgentConfig = {
  id: string;
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  enabled: boolean;
};

export const BUILTIN_AGENTS: AgentDescriptor[] = [
  {
    id: "codex",
    name: "Codex",
    icon: "codex",
    defaultPermissionMode: "read-only",
    permissionModes: [
      { value: "read-only" },
      { value: "on-request" },
      { value: "auto" },
      { value: "full", tone: "danger" },
    ],
    defaultSource: "codex_cli",
    profiles: [
      {
        id: "codex_cli",
        channel: "cli",
        canCreate: true,
        defaultCreate: true,
      },
      {
        id: "codex_desktop",
        channel: "desktop",
        canCreate: false,
        defaultCreate: false,
      },
    ],
    cli: {
      login: "codex login",
      install:
        'powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex"',
      installAlt: "npm install -g @openai/codex",
    },
    capabilities: {
      streaming: true,
      cancel: true,
      historyList: true,
      historyLoad: true,
      historyPagination: true,
      models: true,
      reasoningEffort: true,
      approvals: true,
      images: true,
      skills: true,
      steer: true,
      structuredSkillInput: true,
      slashCommands: false,
      nativeSearch: true,
      quotaUsage: true,
      tokenStats: true,
      selfInstall: true,
      selfUpdate: false,
      supportsProfiles: false,
      needsHistoryCwdForStats: false,
    },
  },
  {
    id: "agy",
    name: "Antigravity",
    icon: "agy",
    defaultPermissionMode: "ask",
    permissionModes: [
      { value: "ask" },
      { value: "turbo", tone: "danger" },
    ],
    defaultSource: "agy_cli",
    profiles: [
      {
        id: "agy_cli",
        channel: "cli",
        canCreate: true,
        defaultCreate: true,
        appDataDir: "antigravity-cli",
      },
      {
        id: "agy_desktop",
        channel: "desktop",
        canCreate: true,
        defaultCreate: false,
        appDataDir: "antigravity",
      },
    ],
    cli: {
      login: "agy login",
      update: "agy update",
      install:
        'powershell -ExecutionPolicy ByPass -c "irm https://antigravity.google/cli/install.ps1 | iex"',
    },
    capabilities: {
      streaming: true,
      cancel: true,
      historyList: true,
      historyLoad: true,
      historyPagination: false,
      models: true,
      reasoningEffort: true,
      approvals: true,
      images: true,
      skills: true,
      structuredSkillInput: false,
      slashCommands: true,
      nativeSearch: false,
      quotaUsage: true,
      tokenStats: true,
      selfInstall: true,
      selfUpdate: true,
      supportsProfiles: true,
      needsHistoryCwdForStats: true,
    },
  },
];

let registeredAgents: AgentDescriptor[] = BUILTIN_AGENTS;

export function getRegisteredAgents(): AgentDescriptor[] {
  return registeredAgents;
}

export function setRegisteredAgents(list: AgentDescriptor[]): AgentDescriptor[] {
  if (Array.isArray(list) && list.length > 0) {
    registeredAgents = list;
  }
  return registeredAgents;
}

export function resetRegisteredAgents(): void {
  registeredAgents = BUILTIN_AGENTS;
}

export async function loadRegisteredAgents(): Promise<AgentDescriptor[]> {
  try {
    const list = await invoke<AgentDescriptor[]>("list_agents");
    if (Array.isArray(list) && list.length > 0) {
      return setRegisteredAgents(list);
    }
  } catch {
    // 浏览器预览模式或旧内核兜底使用内置描述符
  }
  return getRegisteredAgents();
}

export function getAgentDescriptor(
  id: string,
  agents: readonly AgentDescriptor[] = registeredAgents,
): AgentDescriptor | undefined {
  return agents.find((a) => a.id === id);
}

export function getAgentIds(
  agents: readonly AgentDescriptor[] = registeredAgents,
): string[] {
  return agents.map((a) => a.id);
}

export function getAgentDisplayName(
  id: string,
  agents: readonly AgentDescriptor[] = registeredAgents,
): string {
  return getAgentDescriptor(id, agents)?.name ?? id;
}

export function getPermissionModes(
  id: string,
  agents: readonly AgentDescriptor[] = registeredAgents,
): ModeOption[] {
  return (getAgentDescriptor(id, agents)?.permissionModes ?? []).map((m) => ({
    value: m.value,
    ...(m.tone ? { tone: m.tone } : {}),
  }));
}

export function getDefaultPermissionMode(
  id: string,
  agents: readonly AgentDescriptor[] = registeredAgents,
): string {
  const desc = getAgentDescriptor(id, agents);
  return desc?.defaultPermissionMode ?? desc?.permissionModes[0]?.value ?? "";
}

export function getDefaultSource(
  id: string,
  agents: readonly AgentDescriptor[] = registeredAgents,
): string {
  const desc = getAgentDescriptor(id, agents);
  return desc?.defaultSource ?? desc?.profiles[0]?.id ?? id;
}

export function getProfileDescriptor(
  sourceId: string | undefined,
  agents: readonly AgentDescriptor[] = registeredAgents,
): { agent: AgentDescriptor; profile: ProfileDescriptor } | undefined {
  if (!sourceId) return undefined;
  for (const agent of agents) {
    const profile = agent.profiles.find((p) => p.id === sourceId);
    if (profile) return { agent, profile };
  }
  return undefined;
}

export function isDesktopProfile(
  sourceId: string | undefined,
  agents: readonly AgentDescriptor[] = registeredAgents,
): boolean {
  return getProfileDescriptor(sourceId, agents)?.profile.channel === "desktop";
}

export function normalizeProfileSource(
  agentId: string,
  raw?: string,
  originator?: string,
  appDataDir?: string,
  agents: readonly AgentDescriptor[] = registeredAgents,
): string {
  const desc = getAgentDescriptor(agentId, agents);
  if (!desc) return raw || agentId;
  if (raw) {
    if (desc.profiles.some((p) => p.id === raw)) return raw;
    if (raw === "agy_app") {
      const desktop = desc.profiles.find((p) => p.channel === "desktop");
      if (desktop) return desktop.id;
    }
  }
  if (appDataDir) {
    const byDir = desc.profiles.find((p) => p.appDataDir === appDataDir);
    if (byDir) return byDir.id;
  }
  if (originator?.toLowerCase().includes("desktop")) {
    const desktop = desc.profiles.find((p) => p.channel === "desktop");
    if (desktop) return desktop.id;
  }
  return desc.defaultSource;
}

export type CreateTarget = {
  agent: string;
  source: string;
  channel: ProfileChannel;
  multipleTargets: boolean;
};

export function splitCreateTargets(
  targets: CreateTarget[],
  current: string,
  previous?: string,
) {
  const active = targets.find((t) => t.source === current);
  const last = targets.find((t) => t.source === previous);
  const visible = new Set([active, last].filter((t) => t !== undefined));
  for (const target of targets) {
    if (visible.size >= 2) break;
    visible.add(target);
  }
  return {
    primary: targets.filter((t) => visible.has(t)),
    overflow: targets.filter((t) => !visible.has(t)),
  };
}

export function getCreateTargets(
  agents: readonly AgentDescriptor[] = registeredAgents,
): CreateTarget[] {
  const targets: CreateTarget[] = [];
  for (const agent of agents) {
    const creatable = agent.profiles.filter((p) => p.canCreate);
    const multipleTargets = creatable.length > 1;
    for (const p of creatable) {
      targets.push({
        agent: agent.id,
        source: p.id,
        channel: p.channel,
        multipleTargets,
      });
    }
  }
  return targets;
}

export function supportsStructuredSkillInput(
  id: string,
  agents: readonly AgentDescriptor[] = registeredAgents,
): boolean {
  return Boolean(getAgentDescriptor(id, agents)?.capabilities.structuredSkillInput);
}

export function getValidSourceFilters(
  agents: readonly AgentDescriptor[] = registeredAgents,
): Set<string> {
  const set = new Set<string>(["all"]);
  for (const agent of agents) {
    set.add(agent.id);
    for (const p of agent.profiles) {
      set.add(p.id);
    }
  }
  return set;
}

export function getCliCommands(
  id: string,
  agents: readonly AgentDescriptor[] = registeredAgents,
): CliCommandsDescriptor | undefined {
  return getAgentDescriptor(id, agents)?.cli;
}

export function slugifyAgentId(name: string): string {
  return name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32);
}

export function parseArgsLine(raw: string): string[] {
  const args: string[] = [];
  let cur = "";
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i];
    if (quote) {
      if (ch === quote) quote = null;
      else cur += ch;
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (/\s/.test(ch)) {
      if (cur) {
        args.push(cur);
        cur = "";
      }
    } else {
      cur += ch;
    }
  }
  if (cur) args.push(cur);
  return args;
}

export function formatArgsLine(args: readonly string[]): string {
  return args
    .map((a) => (/\s/.test(a) ? `"${a.replaceAll('"', '\\"')}"` : a))
    .join(" ");
}

export async function listCustomAgents(): Promise<CustomAgentConfig[]> {
  return invoke<CustomAgentConfig[]>("list_custom_agents");
}

export async function pickCustomAgentExecutable(
  strings: Strings,
  currentPath?: string,
): Promise<string | null> {
  return invoke<string | null>("pick_custom_agent_executable", {
    title: strings.customAgents.pickTitle,
    filterName: strings.dialogs.executableFilter,
    currentPath,
  });
}

export async function saveCustomAgent(
  agent: CustomAgentConfig,
): Promise<AgentDescriptor[]> {
  const list = await invoke<AgentDescriptor[]>("save_custom_agent", { agent });
  return setRegisteredAgents(list);
}

export async function deleteCustomAgent(id: string): Promise<AgentDescriptor[]> {
  const list = await invoke<AgentDescriptor[]>("delete_custom_agent", { id });
  return setRegisteredAgents(list);
}

export async function listenAgentsUpdated(
  handler: (descriptors: AgentDescriptor[]) => void,
): Promise<UnlistenFn> {
  return listen<AgentDescriptor[]>("agents-updated", (event) => {
    if (Array.isArray(event.payload) && event.payload.length > 0) {
      handler(setRegisteredAgents(event.payload));
    }
  });
}
