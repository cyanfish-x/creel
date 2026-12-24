import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Agent } from "./chat";
import { extractErrorCode } from "./errors";
import {
  en,
  type AuthMethodKey,
  type CliDetailCode,
  type CliLoginMessageCode,
  type Strings,
} from "./locales/en";

export type CliStatusKind =
  | "checking"
  | "ready"
  | "not_found"
  | "not_logged_in"
  | "invalid_path"
  | "error";

export type CliSource = "auto" | "manual";

export type CliEnvStatus = {
  agent: Agent;
  status: Exclude<CliStatusKind, "checking">;
  source: CliSource;
  path?: string;
  version?: string;
  authMethod?: AuthMethodKey | string;
  authSummary?: string;
  detailCode?: CliDetailCode | string;
  detail?: string;
  checkedAt: number;
};

export type CliEnvState =
  | CliEnvStatus
  | {
      agent: Agent;
      status: "checking";
    };

export type CliEnvMap = Record<Agent, CliEnvState>;

export type CliLoginPhase = "running" | "completed" | "cancelled" | "failed";

export type CliLoginEvent = {
  agent: Agent;
  phase: CliLoginPhase;
  authUrl?: string;
  messageCode?: CliLoginMessageCode | string;
  message?: string;
  env?: CliEnvStatus;
};

export type CliLoginState = {
  phase: CliLoginPhase;
  authUrl?: string;
  messageCode?: CliLoginMessageCode | string;
  message?: string;
};

export const CLI_AGENTS: Agent[] = ["codex", "agy"];

export function initialCliEnvMap(): CliEnvMap {
  return {
    codex: { agent: "codex", status: "checking" },
    agy: { agent: "agy", status: "checking" },
  };
}

export function agentDisplayName(agent: Agent): string {
  return agent === "codex" ? "Codex" : "Antigravity";
}

export function loginCommand(agent: Agent): string {
  return agent === "codex" ? "codex login" : "agy login";
}

export function statusLabel(
  status: CliStatusKind,
  strings: Strings = en,
): string {
  return strings.cliStatus[status];
}

export function statusTone(
  status: CliStatusKind,
): "checking" | "ok" | "warn" | "danger" {
  switch (status) {
    case "checking":
      return "checking";
    case "ready":
      return "ok";
    case "not_logged_in":
      return "warn";
    case "not_found":
    case "invalid_path":
    case "error":
      return "danger";
  }
}

export function sourceLabel(source: CliSource, strings: Strings = en): string {
  return source === "manual" ? strings.cliSource.manual : strings.cliSource.auto;
}

export function formatAuthSummary(
  env: CliEnvState | undefined,
  strings: Strings = en,
): string | undefined {
  if (!env || env.status === "checking") return undefined;
  if (env.status === "not_logged_in") return strings.cliAuth.notLoggedIn;
  if (env.status === "ready") {
    const method = env.authMethod as AuthMethodKey | undefined;
    if (method && Object.prototype.hasOwnProperty.call(strings.authMethods, method)) {
      return strings.authMethods[method];
    }
    return env.authSummary || strings.authMethods.unknown;
  }
  return env.authSummary;
}

export function formatCliDetail(
  env: CliEnvStatus,
  strings: Strings = en,
): string | undefined {
  const code = env.detailCode as CliDetailCode | undefined;
  if (code && Object.prototype.hasOwnProperty.call(strings.cliDetailCodes, code)) {
    const label = strings.cliDetailCodes[code];
    return env.detail && code !== "cli_not_found" && code !== "manual_path_missing" && code !== "script_unsupported"
      ? `${label}: ${env.detail}`
      : label;
  }
  return env.detail;
}

export function formatLoginMessage(
  state: CliLoginState,
  strings: Strings = en,
): string | undefined {
  const code = state.messageCode as CliLoginMessageCode | undefined;
  if (code && Object.prototype.hasOwnProperty.call(strings.cliLoginMessages, code)) {
    return strings.cliLoginMessages[code];
  }
  return state.message;
}

export function isCliUnavailable(env: CliEnvState | undefined): boolean {
  if (!env || env.status === "checking" || env.status === "ready") return false;
  return true;
}

export function areBothCliUnavailable(map: CliEnvMap): boolean {
  return isCliUnavailable(map.codex) && isCliUnavailable(map.agy);
}

export function cliInlineNotice(
  env: CliEnvState | undefined,
  strings: Strings = en,
): { text: string; action: "login" | "locate" } | null {
  if (!isCliUnavailable(env) || !env) return null;
  const name = agentDisplayName(env.agent);
  switch (env.status) {
    case "not_logged_in":
      return {
        text: strings.cli.noticeNotLoggedIn(name),
        action: "login",
      };
    case "not_found":
      return {
        text: strings.cli.noticeNotFound(name),
        action: "locate",
      };
    case "invalid_path":
      return {
        text: strings.cli.noticeInvalidPath(name),
        action: "locate",
      };
    case "error":
      return {
        text: strings.cli.noticeError(name, formatCliDetail(env, strings)),
        action: "locate",
      };
    default:
      return null;
  }
}

export function applyCliEnvUpdates(
  prev: CliEnvMap,
  updates: CliEnvStatus[],
): CliEnvMap {
  if (!updates.length) return prev;
  const next = { ...prev };
  for (const item of updates) {
    if (item.agent === "codex" || item.agent === "agy") {
      next[item.agent] = item;
    }
  }
  return next;
}

export function reduceLoginEvent(
  prev: Partial<Record<Agent, CliLoginState>>,
  event: CliLoginEvent,
): Partial<Record<Agent, CliLoginState>> {
  const existing = prev[event.agent];
  if (event.phase === "running") {
    return {
      ...prev,
      [event.agent]: {
        phase: "running",
        authUrl: event.authUrl ?? existing?.authUrl,
        ...(event.messageCode ? { messageCode: event.messageCode } : {}),
        message: event.message,
      },
    };
  }
  if (event.phase === "completed" || event.phase === "cancelled") {
    const next = { ...prev };
    delete next[event.agent];
    return next;
  }
  return {
    ...prev,
    [event.agent]: {
      phase: "failed",
      authUrl: event.authUrl ?? existing?.authUrl,
      messageCode: event.messageCode ?? "login_failed",
      message: event.message,
    },
  };
}

const REFRESH_ENV_ERROR_CODES = new Set([
  "CLI_NOT_FOUND",
  "CLI_MANUAL_PATH_INVALID",
  "CLI_SCRIPT_UNSUPPORTED",
  "CLI_TIMEOUT",
  "CLI_DISCONNECTED",
]);

export function shouldRefreshEnvOnError(error: unknown): boolean {
  const parsed = extractErrorCode(error);
  if (parsed.code && REFRESH_ENV_ERROR_CODES.has(parsed.code)) {
    return true;
  }
  const lower = parsed.fallback.toLowerCase();
  return [
    "not logged in",
    "not signed in",
    "unauthorized",
    "authentication",
    "auth required",
    "invalid api key",
    "login required",
    "expired token",
    "token expired",
    "session expired",
    "401",
  ].some((needle) => lower.includes(needle));
}

export async function checkCliEnv(agent?: Agent): Promise<CliEnvStatus[]> {
  return invoke<CliEnvStatus[]>("check_cli_env", agent ? { agent } : {});
}

export async function pickCliExecutable(
  agent: Agent,
  strings: Strings = en,
): Promise<CliEnvStatus | null> {
  const title =
    agent === "codex"
      ? strings.dialogs.pickCodexExe
      : strings.dialogs.pickAgyExe;
  return invoke<CliEnvStatus | null>("pick_cli_executable", {
    agent,
    title,
    filterName: strings.dialogs.executableFilter,
  });
}

export async function clearCliExecutable(agent: Agent): Promise<CliEnvStatus> {
  return invoke<CliEnvStatus>("clear_cli_executable", { agent });
}

export async function startCliLogin(
  agent: Agent,
): Promise<{ started: boolean }> {
  return invoke<{ started: boolean }>("start_cli_login", { agent });
}

export async function cancelCliLogin(agent: Agent): Promise<void> {
  return invoke<void>("cancel_cli_login", { agent });
}

export async function listenCliLoginState(
  handler: (event: CliLoginEvent) => void,
): Promise<UnlistenFn> {
  return listen<CliLoginEvent>("cli-login-state", (e) => {
    if (e.payload?.agent && e.payload?.phase) {
      handler(e.payload);
    }
  });
}
