import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Agent } from "./chat";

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
  authSummary?: string;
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
  message?: string;
  env?: CliEnvStatus;
};

export type CliLoginState = {
  phase: CliLoginPhase;
  authUrl?: string;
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

export function statusLabel(status: CliStatusKind): string {
  switch (status) {
    case "checking":
      return "检测中";
    case "ready":
      return "就绪";
    case "not_found":
      return "未安装";
    case "not_logged_in":
      return "需登录";
    case "invalid_path":
      return "路径无效";
    case "error":
      return "异常";
  }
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

export function sourceLabel(source: CliSource): string {
  return source === "manual" ? "手动" : "自动";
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
): { text: string; action: "login" | "locate" } | null {
  if (!isCliUnavailable(env) || !env) return null;
  const name = agentDisplayName(env.agent);
  switch (env.status) {
    case "not_logged_in":
      return {
        text: `${name} 尚未登录，登录后即可对话`,
        action: "login",
      };
    case "not_found":
      return {
        text: `未检测到 ${name} CLI，可安装或手动定位可执行文件`,
        action: "locate",
      };
    case "invalid_path":
      return {
        text: `手动指定的 ${name} 路径无效，请重新定位或恢复自动检测`,
        action: "locate",
      };
    case "error":
      return {
        text: `${name} CLI 环境异常${env.detail ? `：${env.detail}` : ""}`,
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
      message: event.message ?? "登录失败，请重试或复制命令手动登录",
    },
  };
}

export function shouldRefreshEnvOnError(error: string): boolean {
  const lower = error.toLowerCase();
  return [
    "找不到 codex",
    "找不到 agy",
    "手动指定",
    "路径不存在",
    "不支持直接执行",
    "登录状态",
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
): Promise<CliEnvStatus | null> {
  return invoke<CliEnvStatus | null>("pick_cli_executable", { agent });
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
