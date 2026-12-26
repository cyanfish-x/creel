import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { makeCodedError } from "./errors";

export type ChatImage = {
  id: string;
  path: string;
  mime: string;
  size: number;
  name?: string;
  missing?: boolean;
};

export const MAX_IMAGES_PER_TURN = 10;
export const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
export const WEBP_TRIGGER_BYTES = 256 * 1024;
export const WEBP_MIN_SAVINGS_RATIO = 0.2;
const COMPRESS_TRIGGER_BYTES = 1.5 * 1024 * 1024;
const MAX_DIMENSION = 2048;

const SUPPORTED_MIMES = new Set([
  "image/png",
  "image/jpeg",
  "image/webp",
  "image/gif",
]);

export function imageSrc(img: ChatImage): string {
  if (img.missing || !img.path || !isTauri()) return "";
  return convertFileSrc(img.path);
}

/**
 * 同步提取剪贴板中的图片文件。
 * 防止从 Word / 网页 / 飞书复制富文本时把自带快照图误判为图片附件。
 */
export function extractPastedImages(dt: DataTransfer | null | undefined): File[] {
  if (!dt) return [];

  const fileList = Array.from(dt.files ?? []).filter((f) =>
    f.type.toLowerCase().startsWith("image/"),
  );
  if (fileList.length > 0) {
    // 浏览器复制“图片+文字”HTML时有时会同时放 text/plain 和 files，
    // 仅当存在非空纯文本且只有单个无文件名快照时让位于文本粘贴。
    const plain = (dt.getData("text/plain") ?? "").trim();
    const html = (dt.getData("text/html") ?? "").trim();
    if (plain && html && fileList.length === 1 && !hasMeaningfulImageName(fileList[0])) {
      return [];
    }
    return fileList;
  }

  const plain = (dt.getData("text/plain") ?? "").trim();
  const html = (dt.getData("text/html") ?? "").trim();
  if (plain || html) return [];

  const out: File[] = [];
  for (const item of Array.from(dt.items ?? [])) {
    if (item.kind === "file" && item.type.toLowerCase().startsWith("image/")) {
      const f = item.getAsFile();
      if (f) out.push(f);
    }
  }
  return out;
}

function hasMeaningfulImageName(file: File): boolean {
  const n = file.name.trim().toLowerCase();
  if (!n) return false;
  return !/^image\.(png|jpe?g|webp|gif)$/.test(n);
}

function canvasHasTransparency(ctx: CanvasRenderingContext2D, w: number, h: number): boolean {
  try {
    const data = ctx.getImageData(0, 0, w, h).data;
    for (let i = 3; i < data.length; i += 4) {
      if (data[i] < 250) return true;
    }
    return false;
  } catch {
    return true;
  }
}

function canvasToBlob(canvas: HTMLCanvasElement, mime: string, quality?: number): Promise<Blob | null> {
  return new Promise((resolve) => canvas.toBlob(resolve, mime, quality));
}

export function shouldAdoptWebp(originalSize: number, webpSize: number): boolean {
  if (originalSize <= 0 || webpSize <= 0) return false;
  return webpSize <= originalSize * (1 - WEBP_MIN_SAVINGS_RATIO);
}

export function chooseNormalizedBlob<T extends { size: number }>(
  original: T,
  opts: {
    mime: string;
    isSupportedMime: boolean;
    resized: boolean;
    webpBlob: T | null;
    fallbackBlob: T | null;
  },
): T {
  const { mime, isSupportedMime, resized, webpBlob, fallbackBlob } = opts;
  const webpWins =
    mime !== "image/gif" &&
    webpBlob != null &&
    (shouldAdoptWebp(original.size, webpBlob.size) || !isSupportedMime);

  if (webpWins && webpBlob) {
    if (fallbackBlob && !isSupportedMime && fallbackBlob.size < webpBlob.size) {
      return fallbackBlob;
    }
    if (fallbackBlob && resized && fallbackBlob.size < webpBlob.size) {
      return fallbackBlob;
    }
    return webpBlob;
  }

  if (fallbackBlob) {
    if (!isSupportedMime || resized || fallbackBlob.size < original.size) {
      return fallbackBlob;
    }
  }

  return original;
}

async function normalizeImageBlob(file: File): Promise<Blob> {
  const mime = file.type.toLowerCase();
  const isSupportedMime = SUPPORTED_MIMES.has(mime);
  // GIF 动图保留原字节；<= 256 KB 的受支持小图直接原样保留避免无谓重编码。
  if (mime === "image/gif" || (isSupportedMime && file.size <= WEBP_TRIGGER_BYTES)) {
    return file;
  }
  if (typeof createImageBitmap !== "function" || typeof document === "undefined") {
    return file;
  }
  try {
    const bitmap = await createImageBitmap(file, { imageOrientation: "from-image" });
    try {
      const scale = Math.min(1, MAX_DIMENSION / Math.max(bitmap.width, bitmap.height));
      const resized = scale < 1;
      if (!resized && isSupportedMime && file.size <= WEBP_TRIGGER_BYTES) {
        return file;
      }
      const w = Math.max(1, Math.round(bitmap.width * scale));
      const h = Math.max(1, Math.round(bitmap.height * scale));
      const canvas = document.createElement("canvas");
      canvas.width = w;
      canvas.height = h;
      const ctx = canvas.getContext("2d");
      if (!ctx) return file;
      ctx.drawImage(bitmap, 0, 0, w, h);

      // > 256 KB 的非 GIF 图片优先尝试编码为 WebP（支持透明通道，质量 0.88），节省 >= 20% 时采用。
      const webpBlob = await canvasToBlob(canvas, "image/webp", 0.88);
      const webpAdopted =
        webpBlob != null && shouldAdoptWebp(file.size, webpBlob.size);

      // 若仍在 <= 1.5 MB 且未缩放，未达到 WebP 节省阈值时直接保留原图，避免二次损失。
      if (isSupportedMime && !resized && file.size <= COMPRESS_TRIGGER_BYTES) {
        return webpAdopted && webpBlob ? webpBlob : file;
      }

      const needAlpha =
        mime === "image/png" || mime === "image/webp"
          ? canvasHasTransparency(ctx, w, h)
          : false;
      const targetMime = needAlpha ? "image/png" : "image/jpeg";
      const fallbackBlob = webpAdopted
        ? null
        : await canvasToBlob(
            canvas,
            targetMime,
            targetMime === "image/jpeg" ? 0.88 : undefined,
          );
      return chooseNormalizedBlob(file, {
        mime,
        isSupportedMime,
        resized,
        webpBlob,
        fallbackBlob,
      });
    } finally {
      bitmap.close();
    }
  } catch {
    return file;
  }
}

export async function saveAttachment(file: File): Promise<ChatImage> {
  const blob = await normalizeImageBlob(file);
  if (blob.size > MAX_IMAGE_BYTES) {
    throw makeCodedError(
      "ATTACHMENT_TOO_LARGE",
      "Single image exceeds the 10 MB limit.",
    );
  }
  const bytes = new Uint8Array(await blob.arrayBuffer());
  const headers: Record<string, string> = {};
  if (file.name) {
    headers["x-file-name"] = encodeURIComponent(file.name);
  }
  return invoke<ChatImage>("save_attachment", bytes, { headers });
}

export async function deleteAttachment(id: string): Promise<void> {
  if (!isTauri() || !id) return;
  try {
    await invoke("delete_attachment", { id });
  } catch {
    // 草稿清理失败不阻断交互
  }
}

export async function copyAttachmentImage(id: string): Promise<void> {
  if (!isTauri()) {
    throw makeCodedError(
      "DESKTOP_ONLY",
      "This action is only available in the desktop app.",
    );
  }
  await invoke("copy_attachment_image", { id });
}

export async function resolveAttachmentPath(id: string): Promise<string> {
  if (!isTauri()) {
    throw makeCodedError(
      "DESKTOP_ONLY",
      "This action is only available in the desktop app.",
    );
  }
  return invoke<string>("resolve_attachment_path", { id });
}

export async function saveAttachmentCopy(
  id: string,
  suggestedName?: string,
): Promise<boolean> {
  if (!isTauri()) {
    throw makeCodedError(
      "DESKTOP_ONLY",
      "This action is only available in the desktop app.",
    );
  }
  return invoke<boolean>("save_attachment_copy", {
    id,
    suggestedName: suggestedName?.trim() || null,
  });
}

export function formatImageSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
