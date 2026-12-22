import { invoke, isTauri } from "@tauri-apps/api/core";

export type DirEntry = {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
};

export type ListDirResult = {
  root: string;
  path: string;
  entries: DirEntry[];
};

export type ReadFileResult = {
  path: string;
  absPath: string;
  size: number;
  content: string | null;
  binary: boolean;
  truncated: boolean;
};

export type SearchFilesResult = {
  files: string[];
};

export type FsOp =
  | { op: "list_dir"; path: string }
  | { op: "read_file"; path: string }
  | { op: "search_files"; query: string; limit?: number }
  | { op: "reveal"; path: string };

async function callFs<T>(project: number, request: FsOp): Promise<T> {
  if (!isTauri()) throw new Error("请在 Creel 桌面端浏览文件");
  return invoke<T>("fs", { project, request });
}

export function listDir(project: number, path = "") {
  return callFs<ListDirResult>(project, { op: "list_dir", path });
}

export function readFile(project: number, path: string) {
  return callFs<ReadFileResult>(project, { op: "read_file", path });
}

export function searchFiles(project: number, query: string, limit = 50) {
  return callFs<SearchFilesResult>(project, {
    op: "search_files",
    query,
    limit,
  });
}

export function revealFile(project: number, path: string) {
  return callFs<{ ok: boolean }>(project, { op: "reveal", path });
}

export function pathSegments(relPath: string): string[] {
  return relPath.replace(/\\/g, "/").split("/").filter(Boolean);
}

export function baseName(relPath: string): string {
  return pathSegments(relPath).at(-1) ?? relPath;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}
