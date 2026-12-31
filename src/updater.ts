import { isTauri } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type CheckOptions, type DownloadEvent, type Update } from "@tauri-apps/plugin-updater";
import { getProxyConfig, type ProxyConfigState } from "./cliEnv";
import type { Strings } from "./locales/en";

export type UpdateStatus =
  | "idle"
  | "checking"
  | "up_to_date"
  | "available"
  | "downloading"
  | "installing"
  | "error";

export type UpdateState = {
  status: UpdateStatus;
  currentVersion: string;
  version?: string;
  notes?: string;
  versionChanged?: boolean;
  progress?: number;
  error?: string;
};

export function initialUpdateState(currentVersion = ""): UpdateState {
  return { status: "idle", currentVersion };
}

const UPDATER_SOCKS5_ERROR =
  "App updater does not support SOCKS5 proxies; please configure an HTTP proxy URL (e.g. http://127.0.0.1:7890).";

export function isUpdaterSocks5Error(message: string): boolean {
  return message.includes(UPDATER_SOCKS5_ERROR);
}

export function isUpdaterConfigError(message: string): boolean {
  const lower = message.toLowerCase();
  return (
    lower.includes("pubkey") ||
    lower.includes("public key") ||
    lower.includes("updater is not configured") ||
    lower.includes("failed to parse public key")
  );
}

export function computeDownloadPercent(downloaded: number, total?: number): number | undefined {
  if (!total || total <= 0 || !Number.isFinite(downloaded)) return undefined;
  return Math.max(0, Math.min(100, Math.round((downloaded / total) * 100)));
}

export function formatUpdateDescription(
  state: UpdateState,
  isDesktop: boolean,
  aboutStrings: Strings["settings"]["about"],
): string {
  if (!isDesktop) return aboutStrings.updateDesktopOnly;
  switch (state.status) {
    case "available":
      return state.version
        ? state.versionChanged
          ? aboutStrings.updateNewerAvailable(state.version)
          : aboutStrings.updateAvailable(state.version)
        : aboutStrings.updateIdle;
    case "up_to_date":
      return aboutStrings.updateUpToDate;
    case "downloading":
      return aboutStrings.updateDownloading(state.progress);
    case "installing":
      return aboutStrings.updateInstalling;
    case "error":
      return state.error
        ? aboutStrings.updateError(
            isUpdaterConfigError(state.error)
              ? aboutStrings.updateNotConfigured
              : isUpdaterSocks5Error(state.error)
                ? aboutStrings.updateSocks5Unsupported
                : state.error,
          )
        : aboutStrings.updateIdle;
    case "checking":
      return aboutStrings.updateChecking;
    case "idle":
    default:
      return aboutStrings.updateIdle;
  }
}

export async function readCurrentVersion(): Promise<string> {
  if (!isTauri()) return "";
  try {
    return await getVersion();
  } catch {
    return "";
  }
}

export function normalizeUpdaterProxy(proxy?: string | null): string | undefined {
  const trimmed = proxy?.trim();
  if (!trimmed) return undefined;
  const lower = trimmed.toLowerCase();
  if (lower.startsWith("socks5://") || lower.startsWith("socks5h://")) {
    throw new Error(UPDATER_SOCKS5_ERROR);
  }
  return trimmed;
}

export async function readUpdaterProxy(
  loadProxy: () => Promise<ProxyConfigState> = getProxyConfig,
  isDesktop = isTauri(),
): Promise<string | undefined> {
  if (!isDesktop) return undefined;
  let rawProxy: string | undefined;
  try {
    const cfg = await loadProxy();
    rawProxy = cfg.effectiveProxy ?? undefined;
  } catch {
    rawProxy = undefined;
  }
  return normalizeUpdaterProxy(rawProxy);
}

export async function runUpdateCheck(
  proxy?: string,
  runCheck: (options?: CheckOptions) => Promise<Update | null> = check,
  isDesktop = isTauri(),
): Promise<Update | null> {
  if (!isDesktop) return null;
  const normalized = normalizeUpdaterProxy(proxy);
  return runCheck(normalized ? { timeout: 30_000, proxy: normalized } : { timeout: 30_000 });
}

export async function checkForUpdate(
  loadProxy: () => Promise<ProxyConfigState> = getProxyConfig,
  runCheck: (options?: CheckOptions) => Promise<Update | null> = check,
  isDesktop = isTauri(),
): Promise<Update | null> {
  if (!isDesktop) return null;
  const proxy = await readUpdaterProxy(loadProxy, isDesktop);
  return runUpdateCheck(proxy, runCheck, isDesktop);
}

export async function installUpdateAndRelaunch(
  update: Update,
  onProgress?: (percent: number | undefined, phase: "downloading" | "installing") => void,
): Promise<void> {
  let contentLength: number | undefined;
  let downloaded = 0;

  await update.downloadAndInstall((event: DownloadEvent) => {
    if (event.event === "Started") {
      contentLength = event.data.contentLength;
      downloaded = 0;
      onProgress?.(0, "downloading");
    } else if (event.event === "Progress") {
      downloaded += event.data.chunkLength;
      onProgress?.(computeDownloadPercent(downloaded, contentLength), "downloading");
    } else if (event.event === "Finished") {
      onProgress?.(100, "installing");
    }
  });

  await relaunch();
}
