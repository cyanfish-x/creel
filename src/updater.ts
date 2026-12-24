import { isTauri } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type DownloadEvent, type Update } from "@tauri-apps/plugin-updater";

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
  progress?: number;
  error?: string;
};

export function initialUpdateState(currentVersion = ""): UpdateState {
  return { status: "idle", currentVersion };
}

export function isUpdaterConfigError(message: string): boolean {
  const lower = message.toLowerCase();
  return (
    lower.includes("pubkey") ||
    lower.includes("public key") ||
    lower.includes("invalid signature") ||
    lower.includes("updater is not configured") ||
    lower.includes("failed to parse public key")
  );
}

export function computeDownloadPercent(downloaded: number, total?: number): number | undefined {
  if (!total || total <= 0 || !Number.isFinite(downloaded)) return undefined;
  return Math.max(0, Math.min(100, Math.round((downloaded / total) * 100)));
}

export async function readCurrentVersion(): Promise<string> {
  if (!isTauri()) return "";
  try {
    return await getVersion();
  } catch {
    return "";
  }
}

export async function checkForUpdate(): Promise<Update | null> {
  if (!isTauri()) return null;
  return check();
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
