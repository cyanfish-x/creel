import {
  getDefaultPermissionMode,
  getPermissionModes,
  getRegisteredAgents,
  type AgentDescriptor,
} from "./agents";
import type { Agent } from "./chat";
import { sanitizeLocalePreference, type LocalePreference } from "./i18n";
import type { ModeOption } from "./models";

export const SETTINGS_KEY = "creel.settings.v1";

export const CODEX_PERMISSION_MODES: ModeOption[] = getPermissionModes("codex");
export const AGY_PERMISSION_MODES: ModeOption[] = getPermissionModes("agy");

export type ModelPreference = {
  model?: string;
  effort?: string;
};

export type GitAutoFetchMode = "off" | "upstream" | "all";

export type Settings = {
  closeMode?: "busy" | "always" | "exit";
  gitAutoFetch?: GitAutoFetchMode;
  locale: LocalePreference;
  defaultPermissions: Record<Agent, string>;
  defaultModels?: Partial<Record<Agent, ModelPreference>>;
};

export function buildDefaultPermissions(
  agents: readonly AgentDescriptor[] = getRegisteredAgents(),
): Record<Agent, string> {
  const out: Record<Agent, string> = {};
  for (const a of agents) {
    out[a.id] = a.defaultPermissionMode;
  }
  return out;
}

export const DEFAULT_SETTINGS: Settings = {
  locale: "auto",
  defaultPermissions: buildDefaultPermissions(),
  defaultModels: {},
};

function sanitizeMode(
  agent: Agent,
  value: unknown,
  agents: readonly AgentDescriptor[] = getRegisteredAgents(),
): string {
  const modes = getPermissionModes(agent, agents);
  return typeof value === "string" && modes.some((m) => m.value === value)
    ? value
    : getDefaultPermissionMode(agent, agents);
}

function sanitizeModelPreference(value: unknown): ModelPreference | undefined {
  if (!value || typeof value !== "object") return undefined;
  const obj = value as { model?: unknown; effort?: unknown };
  const model = typeof obj.model === "string" && obj.model.trim() ? obj.model.trim() : undefined;
  const effort = typeof obj.effort === "string" && obj.effort.trim() ? obj.effort.trim() : undefined;
  if (!model && !effort) return undefined;
  return {
    ...(model ? { model } : {}),
    ...(effort ? { effort } : {}),
  };
}

export function loadSettings(
  storage: Storage | undefined = globalThis.localStorage,
  agents: readonly AgentDescriptor[] = getRegisteredAgents(),
): Settings {
  const fallback: Settings = {
    locale: "auto",
    defaultPermissions: buildDefaultPermissions(agents),
    defaultModels: {},
  };
  if (!storage) return fallback;
  try {
    const raw = storage.getItem(SETTINGS_KEY);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as Partial<Settings>;
    const defaultPermissions: Record<Agent, string> = {};
    const defaultModels: Partial<Record<Agent, ModelPreference>> = {};
    for (const a of agents) {
      defaultPermissions[a.id] = sanitizeMode(
        a.id,
        parsed.defaultPermissions?.[a.id],
        agents,
      );
      const pref = sanitizeModelPreference(parsed.defaultModels?.[a.id]);
      if (pref) defaultModels[a.id] = pref;
    }
    return {
      ...(parsed.closeMode === 'always' || parsed.closeMode === 'exit' ? { closeMode: parsed.closeMode } : {}),
      ...(parsed.gitAutoFetch === 'off' || parsed.gitAutoFetch === 'all' ? { gitAutoFetch: parsed.gitAutoFetch } : {}),
      locale: sanitizeLocalePreference(parsed.locale),
      defaultPermissions,
      defaultModels,
    };
  } catch {
    return fallback;
  }
}

export function saveSettings(
  settings: Settings,
  storage: Storage | undefined = globalThis.localStorage,
): void {
  try {
    storage?.setItem(SETTINGS_KEY, JSON.stringify(settings));
  } catch {
    // 存储空间不足或隐私模式时忽略写入错误
  }
}
