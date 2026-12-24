import { invoke, isTauri } from "@tauri-apps/api/core";
import { makeCodedError } from "./errors";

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

export type ReadImageResult = {
  path: string;
  absPath: string;
  size: number;
  mime: string;
  dataUrl: string | null;
  truncated: boolean;
};

export type SearchFilesResult = {
  files: string[];
};

export type FsOp =
  | { op: "list_dir"; path: string }
  | { op: "read_file"; path: string; external?: boolean }
  | { op: "read_image"; path: string; external?: boolean }
  | { op: "search_files"; query: string; limit?: number }
  | { op: "reveal"; path: string; external?: boolean };

async function callFs<T>(project: number, request: FsOp): Promise<T> {
  if (!isTauri()) {
    throw makeCodedError(
      "DESKTOP_ONLY",
      "This action is only available in the desktop app.",
    );
  }
  return invoke<T>("fs", { project, request });
}

export function listDir(project: number, path = "") {
  return callFs<ListDirResult>(project, { op: "list_dir", path });
}

export function readFile(project: number, path: string, external?: boolean) {
  return callFs<ReadFileResult>(project, {
    op: "read_file",
    path,
    ...(external ? { external: true } : {}),
  });
}

export function readImage(project: number, path: string, external?: boolean) {
  return callFs<ReadImageResult>(project, {
    op: "read_image",
    path,
    ...(external ? { external: true } : {}),
  });
}

export function searchFiles(project: number, query: string, limit = 50) {
  return callFs<SearchFilesResult>(project, {
    op: "search_files",
    query,
    limit,
  });
}

export function revealFile(project: number, path: string, external?: boolean) {
  return callFs<{ ok: boolean }>(project, {
    op: "reveal",
    path,
    ...(external ? { external: true } : {}),
  });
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

function fileExt(path: string): string {
  const name = baseName(path).toLowerCase();
  const idx = name.lastIndexOf(".");
  return idx >= 0 ? name.slice(idx + 1) : "";
}

const MARKDOWN_EXTS = new Set(["md", "markdown", "mdx"]);
const IMAGE_EXTS = new Set([
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "bmp",
  "ico",
  "avif",
]);

export function isMarkdownFile(path: string): boolean {
  return MARKDOWN_EXTS.has(fileExt(path));
}

export function isSvgFile(path: string): boolean {
  return fileExt(path) === "svg";
}

export function isImageFile(path: string): boolean {
  return IMAGE_EXTS.has(fileExt(path));
}

/**
 * 将 Markdown 中的相对路径解析为项目根目录下的斜杠路径。
 * 外链、纯锚点、data URL 或越出项目根目录的路径返回 null。
 */
export function resolveRelativePath(
  baseFilePath: string,
  href: string,
): string | null {
  const trimmed = href.trim();
  if (!trimmed || trimmed.startsWith("#")) return null;
  if (/^[a-z][a-z0-9+.-]*:/i.test(trimmed)) return null;
  if (trimmed.startsWith("//")) return null;

  const withoutHash = trimmed.split("#", 1)[0];
  const withoutQuery = withoutHash.split("?", 1)[0];
  if (!withoutQuery) return null;

  let decoded = withoutQuery;
  try {
    decoded = decodeURIComponent(withoutQuery);
  } catch {
    // 保留原始字符串继续处理
  }

  const normalized = decoded.replace(/\\/g, "/");
  const isRootRelative = normalized.startsWith("/");
  const baseParts = isRootRelative ? [] : pathSegments(baseFilePath).slice(0, -1);
  const parts = [...baseParts];

  for (const seg of normalized.split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === "..") {
      if (parts.length === 0) return null;
      parts.pop();
    } else {
      parts.push(seg);
    }
  }
  return parts.length > 0 ? parts.join("/") : null;
}
