import { invoke } from "@tauri-apps/api/core";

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

export const MAX_TOTAL_BYTES_OPTIONS: {
  value: string;
  label: string;
  bytes: number | null;
}[] = [
  { value: String(200 * 1024 * 1024), label: "200 MB", bytes: 200 * 1024 * 1024 },
  {
    value: String(500 * 1024 * 1024),
    label: "500 MB（默认）",
    bytes: 500 * 1024 * 1024,
  },
  {
    value: String(1024 * 1024 * 1024),
    label: "1 GB",
    bytes: 1024 * 1024 * 1024,
  },
  {
    value: String(2 * 1024 * 1024 * 1024),
    label: "2 GB",
    bytes: 2 * 1024 * 1024 * 1024,
  },
  { value: UNLIMITED_VALUE, label: "不限制", bytes: null },
];

export const MAX_AGE_DAYS_OPTIONS: {
  value: string;
  label: string;
  days: number | null;
}[] = [
  { value: "7", label: "7 天", days: 7 },
  { value: "30", label: "30 天（默认）", days: 30 },
  { value: "90", label: "90 天", days: 90 },
  { value: UNLIMITED_VALUE, label: "不限制", days: null },
];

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

export function formatStorageSummary(stats: StorageStats): string {
  const base = `${formatBytes(stats.totalBytes)} · ${stats.fileCount} 张图片`;
  if (stats.orphanCount > 0) {
    return `${base}（含 ${stats.orphanCount} 个可清理临时/过期文件，${formatBytes(stats.orphanBytes)}）`;
  }
  return base;
}

export function formatCleanupFeedback(
  result: CleanupResult,
  mode: CleanupMode,
): string {
  if (result.removedFiles === 0) {
    return mode === "all"
      ? "当前没有可清空的图片文件"
      : "没有发现可清理的过期或临时图片";
  }
  const verb = mode === "all" ? "已清空" : "已清理";
  return `${verb} ${result.removedFiles} 个文件，释放 ${formatBytes(result.freedBytes)}`;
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

export async function pickAttachmentsDir(): Promise<StorageStats | null> {
  return invoke<StorageStats | null>("pick_attachments_dir");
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
