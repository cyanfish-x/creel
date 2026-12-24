import type { Agent } from "./chat";
import { sanitizeLocalePreference, type LocalePreference } from "./i18n";
import type { ModeOption } from "./models";

export const SETTINGS_KEY = "creel.settings.v1";

export const CODEX_PERMISSION_MODES: ModeOption[] = [
  { value: "read-only" },
  { value: "on-request" },
  { value: "auto" },
  { value: "full", tone: "danger" },
];

export const AGY_PERMISSION_MODES: ModeOption[] = [
  { value: "ask" },
  { value: "turbo", tone: "danger" },
];

export type ModelPreference = {
  model?: string;
  effort?: string;
};

export type Settings = {
  locale: LocalePreference;
  defaultPermissions: Record<Agent, string>;
  defaultModels?: Partial<Record<Agent, ModelPreference>>;
};

export const DEFAULT_SETTINGS: Settings = {
  locale: "auto",
  defaultPermissions: {
    codex: "read-only",
    agy: "ask",
  },
  defaultModels: {},
};

function sanitizeMode(agent: Agent, value: unknown): string {
  const modes =
    agent === "codex" ? CODEX_PERMISSION_MODES : AGY_PERMISSION_MODES;
  return typeof value === "string" && modes.some((m) => m.value === value)
    ? value
    : DEFAULT_SETTINGS.defaultPermissions[agent];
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

export function loadSettings(storage: Storage | undefined = globalThis.localStorage): Settings {
  if (!storage) return DEFAULT_SETTINGS;
  try {
    const raw = storage.getItem(SETTINGS_KEY);
    if (!raw) return DEFAULT_SETTINGS;
    const parsed = JSON.parse(raw) as Partial<Settings>;
    const codexModel = sanitizeModelPreference(parsed.defaultModels?.codex);
    const agyModel = sanitizeModelPreference(parsed.defaultModels?.agy);
    const defaultModels: Partial<Record<Agent, ModelPreference>> = {};
    if (codexModel) defaultModels.codex = codexModel;
    if (agyModel) defaultModels.agy = agyModel;
    return {
      locale: sanitizeLocalePreference(parsed.locale),
      defaultPermissions: {
        codex: sanitizeMode("codex", parsed.defaultPermissions?.codex),
        agy: sanitizeMode("agy", parsed.defaultPermissions?.agy),
      },
      defaultModels,
    };
  } catch {
    return DEFAULT_SETTINGS;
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
