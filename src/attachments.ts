import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";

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

async function normalizeImageBlob(file: File): Promise<Blob> {
  const mime = file.type.toLowerCase();
  // GIF 动图保留原字节；小图直接原样保留避免无谓重压缩。
  if (mime === "image/gif" || (SUPPORTED_MIMES.has(mime) && file.size <= COMPRESS_TRIGGER_BYTES)) {
    return file;
  }
  if (typeof createImageBitmap !== "function" || typeof document === "undefined") {
    return file;
  }
  try {
    const bitmap = await createImageBitmap(file, { imageOrientation: "from-image" });
    try {
      const scale = Math.min(1, MAX_DIMENSION / Math.max(bitmap.width, bitmap.height));
      if (scale === 1 && SUPPORTED_MIMES.has(mime) && file.size <= COMPRESS_TRIGGER_BYTES) {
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

      const needAlpha = mime === "image/png" || mime === "image/webp" ? canvasHasTransparency(ctx, w, h) : false;
      const targetMime =
        !SUPPORTED_MIMES.has(mime)
          ? needAlpha
            ? "image/png"
            : "image/jpeg"
          : needAlpha
            ? "image/png"
            : "image/jpeg";
      const blob = await canvasToBlob(canvas, targetMime, targetMime === "image/jpeg" ? 0.88 : undefined);
      if (!blob) return file;
      // 如果原格式受支持且压缩后并未变小，则保留原图。
      if (SUPPORTED_MIMES.has(mime) && blob.size >= file.size) {
        return file;
      }
      return blob;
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
    throw new Error("单张图片超过 10 MB 上限");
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

export function formatImageSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
