import { invoke } from "@tauri-apps/api/core";
import { en, type Strings } from "./locales/en";

export type StorageStats = {
  dir: string;
  isDefault: boolean;
  totalBytes: number;
  fileCount: number;
  orphanBytes: number;
  orphanCount: number;
  maxTotalBytes: number | null;
  maxAgeDays: number | null;
};

export type CleanupMode = "expired" | "all";

export type CleanupResult = {
  removedFiles: number;
  freedBytes: number;
  stats: StorageStats;
};

export const UNLIMITED_VALUE = "unlimited";

export function getMaxTotalBytesOptions(strings: Strings = en): {
  value: string;
  label: string;
  bytes: number | null;
}[] {
  return [
    { value: String(200 * 1024 * 1024), label: "200 MB", bytes: 200 * 1024 * 1024 },
    {
      value: String(500 * 1024 * 1024),
      label: strings.storageUi.mb500Default,
      bytes: 500 * 1024 * 1024,
    },
    { value: String(1024 * 1024 * 1024), label: "1 GB", bytes: 1024 * 1024 * 1024 },
    {
      value: String(2 * 1024 * 1024 * 1024),
      label: "2 GB",
      bytes: 2 * 1024 * 1024 * 1024,
    },
    { value: UNLIMITED_VALUE, label: strings.storageUi.unlimited, bytes: null },
  ];
}

export function getMaxAgeDaysOptions(strings: Strings = en): {
  value: string;
  label: string;
  days: number | null;
}[] {
  return [
    { value: "7", label: strings.storageUi.daysOption(7), days: 7 },
    { value: "30", label: strings.storageUi.days30Default, days: 30 },
    { value: "90", label: strings.storageUi.daysOption(90), days: 90 },
    { value: UNLIMITED_VALUE, label: strings.storageUi.unlimited, days: null },
  ];
}

export function limitToSelectValue(limit: number | null | undefined): string {
  return limit == null ? UNLIMITED_VALUE : String(limit);
}

export function parseOptionalLimit(value: string): number | null {
  if (!value || value === UNLIMITED_VALUE) return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed > 0 ? Math.floor(parsed) : null;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb >= 100 ? Math.round(kb) : kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb >= 100 ? Math.round(mb) : mb.toFixed(1)} MB`;
  const gb = mb / 1024;
  return `${gb >= 10 ? Math.round(gb) : gb.toFixed(1)} GB`;
}

export function formatStorageSummary(
  stats: StorageStats,
  strings: Strings = en,
): string {
  return strings.storageUi.summary(
    formatBytes(stats.totalBytes),
    stats.fileCount,
    stats.orphanCount,
    formatBytes(stats.orphanBytes),
  );
}

export function formatCleanupFeedback(
  result: CleanupResult,
  mode: CleanupMode,
  strings: Strings = en,
): string {
  if (result.removedFiles === 0) {
    return mode === "all"
      ? strings.storageUi.cleanupEmptyAll
      : strings.storageUi.cleanupEmptyExpired;
  }
  return strings.storageUi.cleanupDone(
    mode,
    result.removedFiles,
    formatBytes(result.freedBytes),
  );
}

export async function getStorageStats(): Promise<StorageStats> {
  return invoke<StorageStats>("get_storage_stats");
}

export async function updateStoragePolicy(
  maxTotalBytes: number | null,
  maxAgeDays: number | null,
): Promise<StorageStats> {
  return invoke<StorageStats>("update_storage_policy", {
    maxTotalBytes,
    maxAgeDays,
  });
}

export async function pickAttachmentsDir(
  strings: Strings = en,
): Promise<StorageStats | null> {
  return invoke<StorageStats | null>("pick_attachments_dir", {
    title: strings.dialogs.pickAttachmentsDir,
  });
}

export async function resetAttachmentsDir(): Promise<StorageStats> {
  return invoke<StorageStats>("reset_attachments_dir");
}

export async function cleanupAttachments(
  mode: CleanupMode,
): Promise<CleanupResult> {
  return invoke<CleanupResult>("cleanup_attachments", { mode });
}

export async function openAttachmentsDir(): Promise<void> {
  return invoke<void>("open_attachments_dir");
}
