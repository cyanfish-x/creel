import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  getAgentDescriptor,
  getAgentDisplayName,
  getAgentIds,
  getCliCommands,
  getRegisteredAgents,
} from "./agents";
import type { Agent } from "./chat";
import { extractErrorCode } from "./errors";
import {
  en,
  type AuthMethodKey,
  type CliDetailCode,
  type CliInstallMessageCode,
  type CliLoginMessageCode,
  type CliUpdateMessageCode,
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
  canUpdate?: boolean;
  installChannel?: "desktop" | "npm" | "standalone" | "external";
  updateMethod?: "desktop" | "npm" | "cli" | "external";
  fixedDesktop?: boolean;
  checkedAt: number;
};

export type CliEnvState =
  | CliEnvStatus
  | {
      agent: Agent;
      status: "checking";
    };

export type CliEnvMap = Record<Agent, CliEnvState>;

export type CliLatestVersion = {
  latestVersion: string;
  failed?: boolean;
  checkedAt: number;
};

export type CliLatestVersionMap = Partial<Record<Agent, CliLatestVersion>>;

function parseVersionParts(raw?: string): number[] | null {
  if (!raw) return null;
  const cleaned = raw.trim().replace(/^v/i, "").split(/[-+\s]/)[0];
  if (!cleaned || !/^\d+(?:\.\d+)*$/.test(cleaned)) return null;
  return cleaned.split(".").map((n) => Number.parseInt(n, 10));
}

export function compareCliVersions(
  current?: string,
  latest?: string,
): number | null {
  const a = parseVersionParts(current);
  const b = parseVersionParts(latest);
  if (!a || !b) return null;
  const len = Math.max(a.length, b.length);
  for (let i = 0; i < len; i++) {
    const x = a[i] ?? 0;
    const y = b[i] ?? 0;
    if (x < y) return -1;
    if (x > y) return 1;
  }
  return 0;
}

export function canStartUpdate(env: CliEnvState, latest?: CliLatestVersion): boolean {
  if (env.status === "checking" || !env.path || !env.canUpdate) return false;
  if (env.updateMethod === "cli") return true;
  if (env.updateMethod !== "npm" || !latest || latest.failed) return false;
  const numeric = /^\d+\.\d+\.\d+$/;
  return numeric.test(env.version ?? "") && numeric.test(latest.latestVersion)
    && compareCliVersions(env.version, latest.latestVersion) === -1;
}

// 同一渠道的并发请求合并。串行执行，避免旧请求晚到覆盖后端用于更新校验的缓存。
export function createVersionChecks(
  fetchVersions: typeof checkCliUpdates,
  publish: (versions: CliLatestVersionMap) => void,
) {
  let current = "";
  let pending: { key: string; force: boolean; done: Promise<void> } | undefined;
  return (env: CliEnvMap, force = false) => {
    const eligible = Object.values(env).filter((item): item is CliEnvStatus =>
      item.status !== "checking" && !!item.canUpdate && !!item.path);
    const key = JSON.stringify(eligible.map(e => [e.agent, e.path, e.updateMethod]));
    if (pending?.key === key && (!force || pending.force)) return pending.done;
    if (current !== key) publish({});
    current = key;
    const done = Promise.resolve(pending?.done).then(async () => {
      if (pending?.done !== done || !eligible.length) return;
      const ids = eligible.map(e => e.agent);
      const result = await fetchVersions(ids, force).catch(() => ({} as CliLatestVersionMap));
      if (pending?.done !== done) return;
      const next: CliLatestVersionMap = {};
      for (const id of ids) next[id] = result[id] ?? { latestVersion: "", checkedAt: 0, failed: true };
      publish(next);
    }).finally(() => {
      if (pending?.done === done) pending = undefined;
    });
    pending = { key, force, done };
    return done;
  };
}

export function hasCliUpdate(
  env: CliEnvState | undefined,
  latestVersions?: CliLatestVersionMap,
): boolean {
  if (!env || env.status === "checking" || !env.canUpdate || !env.version) return false;
  const latest = latestVersions?.[env.agent];
  return canStartUpdate(env, latest) && compareCliVersions(env.version, latest?.latestVersion) === -1;
}

export function hasAnyCliUpdate(
  envMap: CliEnvMap,
  latestVersions?: CliLatestVersionMap,
): boolean {
  if (!latestVersions) return false;
  return Object.values(envMap).some((env) => hasCliUpdate(env, latestVersions));
}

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

export type CliUpdatePhase = "running" | "completed" | "cancelled" | "failed";

export type CliUpdateEvent = {
  agent: Agent;
  phase: CliUpdatePhase;
  messageCode?: CliUpdateMessageCode | string;
  message?: string;
  line?: string;
  replace?: boolean;
  env?: CliEnvStatus;
};

export type CliUpdateState = {
  phase: CliUpdatePhase;
  messageCode?: CliUpdateMessageCode | CliInstallMessageCode | string;
  message?: string;
  startedAt?: number;
  lines?: string[];
  lastLine?: string;
};

export type CliInstallState = CliUpdateState;
export type CliInstallEvent = Omit<CliUpdateEvent, "messageCode"> & {
  messageCode?: CliInstallMessageCode | string;
};

export const MAX_UPDATE_LOG_LINES = 500;

export function initialCliEnvMap(): CliEnvMap {
  const out: CliEnvMap = {};
  for (const id of getAgentIds()) {
    out[id] = { agent: id, status: "checking" };
  }
  return out;
}

export function agentDisplayName(agent: Agent): string {
  return getAgentDisplayName(agent);
}

export function loginCommand(agent: Agent): string {
  return getCliCommands(agent)?.login ?? `${agent} login`;
}

export function updateCommand(agent: Agent): string | null {
  return getCliCommands(agent)?.update ?? null;
}

export function installCommand(agent: Agent): string {
  return getCliCommands(agent)?.install ?? "";
}

export function installAltCommand(agent: Agent): string | null {
  return getCliCommands(agent)?.installAlt ?? null;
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
    return env.detail && code !== "agy_desktop_only" && code !== "cli_not_found" && code !== "manual_path_missing" && code !== "script_unsupported"
      ? `${label}: ${env.detail}`
      : label;
  }
  return env.detail;
}

function formatCodeMessage<K extends string>(
  code: string | undefined,
  detail: string | undefined,
  messages: Record<K, string>,
  withDetailCodes: ReadonlySet<K>,
): string | undefined {
  if (code && Object.prototype.hasOwnProperty.call(messages, code)) {
    const key = code as K;
    const label = messages[key];
    const trimmed = detail?.trim();
    if (trimmed && withDetailCodes.has(key) && trimmed !== label) {
      return `${label}: ${trimmed}`;
    }
    return label;
  }
  return detail;
}

const LOGIN_DETAIL_CODES = new Set<CliLoginMessageCode>([
  "login_exited",
  "login_failed",
  "login_unsupported",
]);

const INSTALL_DETAIL_CODES = new Set<CliInstallMessageCode>([
  "install_exited",
  "install_failed",
]);

const UPDATE_DETAIL_CODES = new Set<CliUpdateMessageCode>([
  "update_path_changed",
  "update_version_mismatch",
  "update_exited",
  "update_failed",
]);

export function formatLoginMessage(
  state: CliLoginState,
  strings: Strings = en,
): string | undefined {
  return formatCodeMessage(
    state.messageCode,
    state.message,
    strings.cliLoginMessages,
    LOGIN_DETAIL_CODES,
  );
}

export function formatInstallMessage(
  state: CliInstallState,
  strings: Strings = en,
): string | undefined {
  return formatCodeMessage(
    state.messageCode,
    state.message,
    strings.cliInstallMessages,
    INSTALL_DETAIL_CODES,
  );
}

export function formatUpdateMessage(
  state: CliUpdateState,
  strings: Strings = en,
): string | undefined {
  return formatCodeMessage(
    state.messageCode,
    state.message,
    strings.cliUpdateMessages,
    UPDATE_DETAIL_CODES,
  );
}

export function isCliUnavailable(env: CliEnvState | undefined): boolean {
  if (!env || env.status === "checking" || env.status === "ready") return false;
  return true;
}

export function areBothCliUnavailable(map: CliEnvMap): boolean {
  const ids = getRegisteredAgents().map((a) => a.id);
  return ids.length > 0 && ids.every((id) => isCliUnavailable(map[id]));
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
    if (getAgentDescriptor(item.agent) || item.agent in next) {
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

export async function checkCliUpdates(
  agents: Agent[], force = false,
): Promise<CliLatestVersionMap> {
  return invoke<CliLatestVersionMap>("check_cli_updates", { agents, force });
}

export async function pickCliExecutable(
  agent: Agent,
  strings: Strings = en,
  currentPath?: string,
): Promise<CliEnvStatus | null> {
  const title =
    agent === "codex"
      ? strings.dialogs.pickCodexExe
      : agent === "agy"
        ? strings.dialogs.pickAgyExe
        : `Select ${agentDisplayName(agent)} executable`;
  return invoke<CliEnvStatus | null>("pick_cli_executable", {
    agent,
    title,
    desktopPrompt: strings.dialogs.desktopPrompt,
    filterName: strings.dialogs.executableFilter,
    currentPath,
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

function reduceCliTaskEvent<
  TEvent extends {
    agent: Agent;
    phase: CliUpdatePhase;
    messageCode?: string;
    message?: string;
    line?: string;
    replace?: boolean;
  },
>(
  prev: Partial<Record<Agent, CliUpdateState>>,
  event: TEvent,
  defaultFailCode: CliUpdateMessageCode | CliInstallMessageCode,
  now: number,
): Partial<Record<Agent, CliUpdateState>> {
  const existing = prev[event.agent];
  if (event.phase === "running") {
    const running = existing?.phase === "running" ? existing : undefined;
    let lines = [...(running?.lines ?? [])];
    let lastLine = running?.lastLine;
    // 保留行首缩进供等宽滚动日志框展示，仅剔除行尾换行或空白。
    const incoming = event.line?.trimEnd();
    if (incoming && incoming.trim()) {
      if (event.replace && lines.length > 0) {
        lines[lines.length - 1] = incoming;
      } else {
        lines.push(incoming);
        if (lines.length > MAX_UPDATE_LOG_LINES) {
          lines = lines.slice(lines.length - MAX_UPDATE_LOG_LINES);
        }
      }
      lastLine = incoming;
    }
    return {
      ...prev,
      [event.agent]: {
        phase: "running",
        startedAt:
          existing?.phase === "running" ? (existing.startedAt ?? now) : now,
        lines,
        lastLine,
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
      startedAt: existing?.startedAt,
      lines: existing?.lines,
      lastLine: existing?.lastLine,
      messageCode: event.messageCode ?? defaultFailCode,
      message: event.message,
    },
  };
}

export function reduceUpdateEvent(
  prev: Partial<Record<Agent, CliUpdateState>>,
  event: CliUpdateEvent,
  now: number = Date.now(),
): Partial<Record<Agent, CliUpdateState>> {
  return reduceCliTaskEvent(prev, event, "update_failed", now);
}

export function reduceInstallEvent(
  prev: Partial<Record<Agent, CliInstallState>>,
  event: CliInstallEvent,
  now: number = Date.now(),
): Partial<Record<Agent, CliInstallState>> {
  return reduceCliTaskEvent(prev, event, "install_failed", now);
}

export async function startCliInstall(
  agent: Agent,
): Promise<{ started: boolean }> {
  return invoke<{ started: boolean }>("start_cli_install", { agent });
}

export async function cancelCliInstall(agent: Agent): Promise<void> {
  return invoke<void>("cancel_cli_install", { agent });
}

export async function listenCliInstallState(
  handler: (event: CliInstallEvent) => void,
): Promise<UnlistenFn> {
  return listen<CliInstallEvent>("cli-install-state", (e) => {
    if (e.payload?.agent && e.payload?.phase) {
      handler(e.payload);
    }
  });
}

export async function startCliUpdate(
  agent: Agent, path?: string, version?: string,
): Promise<{ started: boolean }> {
  return invoke<{ started: boolean }>("start_cli_update", { agent, path, version });
}

export async function cancelCliUpdate(agent: Agent): Promise<void> {
  return invoke<void>("cancel_cli_update", { agent });
}

export async function listenCliUpdateState(
  handler: (event: CliUpdateEvent) => void,
): Promise<UnlistenFn> {
  return listen<CliUpdateEvent>("cli-update-state", (e) => {
    if (e.payload?.agent && e.payload?.phase) {
      handler(e.payload);
    }
  });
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

export type ProxyMode = "inherit" | "system" | "manual";

export type ProxyConfigState = {
  mode: ProxyMode;
  url?: string | null;
  effectiveProxy?: string | null;
  systemProxy?: string | null;
};

export async function getProxyConfig(): Promise<ProxyConfigState> {
  return invoke<ProxyConfigState>("get_proxy_config");
}

export async function setProxyConfig(
  mode: ProxyMode,
  url?: string,
): Promise<ProxyConfigState> {
  return invoke<ProxyConfigState>("set_proxy_config", {
    mode,
    url: url?.trim() ? url.trim() : null,
  });
}
