import { describe, expect, test } from "bun:test";
import {
  MAX_IMAGE_BYTES,
  saveAttachment,
  chooseNormalizedBlob,
  extractPastedImages,
  shouldAdoptWebp,
} from "../src/attachments";
import { chatHistory, chatTitle, type Chat } from "../src/chat";
import { en } from "../src/locales/en";

function mockDataTransfer(opts: {
  files?: File[];
  items?: { kind: string; type: string; file: File }[];
  plain?: string;
  html?: string;
}): DataTransfer {
  return {
    files: (opts.files ?? []) as unknown as FileList,
    items: (opts.items ?? []).map((it) => ({
      kind: it.kind,
      type: it.type,
      getAsFile: () => it.file,
    })) as unknown as DataTransferItemList,
    getData(type: string) {
      if (type === "text/plain") return opts.plain ?? "";
      if (type === "text/html") return opts.html ?? "";
      return "";
    },
  } as unknown as DataTransfer;
}

describe("attachments", () => {
  test("oversized GIF fails with a localized error code before desktop IPC", async () => {
    const file = new File([new Uint8Array(MAX_IMAGE_BYTES + 1)], "large.gif", {
      type: "image/gif",
    });
    await expect(saveAttachment(file)).rejects.toThrow("CREEL_ERR:ATTACHMENT_TOO_LARGE");
  });

  test("extracts pure clipboard screenshot from files or items", () => {
    const shot = new File([new Uint8Array([1, 2, 3])], "image.png", {
      type: "image/png",
    });
    expect(extractPastedImages(mockDataTransfer({ files: [shot] }))).toEqual([
      shot,
    ]);
    expect(
      extractPastedImages(
        mockDataTransfer({
          items: [{ kind: "file", type: "image/png", file: shot }],
        }),
      ),
    ).toEqual([shot]);
  });

  test("ignores snapshot image when pasting rich text from docs/browser", () => {
    const snapshot = new File([new Uint8Array([1, 2, 3])], "image.png", {
      type: "image/png",
    });
    expect(
      extractPastedImages(
        mockDataTransfer({
          files: [snapshot],
          plain: "你好世界",
          html: "<p>你好世界</p>",
        }),
      ),
    ).toEqual([]);
    expect(
      extractPastedImages(
        mockDataTransfer({
          items: [{ kind: "file", type: "image/png", file: snapshot }],
          plain: "一段文字",
        }),
      ),
    ).toEqual([]);
  });

  test("keeps explicit named image file even when clipboard also has text", () => {
    const named = new File([new Uint8Array([1, 2, 3])], "bug-report.png", {
      type: "image/png",
    });
    expect(
      extractPastedImages(
        mockDataTransfer({
          files: [named],
          plain: "bug-report.png",
          html: "<span>bug-report.png</span>",
        }),
      ),
    ).toEqual([named]);
  });

  test("image-only first turn uses fallback title without matching 新建", () => {
    const chat: Chat = {
      id: "c1",
      project: { id: 0, path: "D:/repo" },
      agent: "codex",
      draft: "",
      status: "",
      turns: [
        {
          question: "",
          images: [
            {
              id: "abc123",
              path: "C:/data/attachments/abc123.png",
              mime: "image/png",
              size: 123,
            },
          ],
          reply: "看到了",
          notice: "",
        },
      ],
    };
    expect(chatTitle(chat)).toBe(en.chat.imageChat);
    expect(chatHistory([chat], en.chat.newChat)).toEqual([]);
    expect(chatHistory([chat], "Image")).toEqual([chat]);
  });

  test("adopts WebP only when savings reach 20% threshold and falls back otherwise", () => {
    expect(shouldAdoptWebp(1000, 800)).toBe(true);
    expect(shouldAdoptWebp(1000, 799)).toBe(true);
    expect(shouldAdoptWebp(1000, 801)).toBe(false);
    expect(shouldAdoptWebp(1000, 0)).toBe(false);

    const orig = { size: 500_000, tag: "orig" };
    const webpSmall = { size: 350_000, tag: "webp" };
    const webpMarginal = { size: 430_000, tag: "webp-marginal" };
    const fallback = { size: 410_000, tag: "fallback" };

    expect(
      chooseNormalizedBlob(orig, {
        mime: "image/png",
        isSupportedMime: true,
        resized: false,
        webpBlob: webpSmall,
        fallbackBlob: null,
      }),
    ).toBe(webpSmall);

    expect(
      chooseNormalizedBlob(orig, {
        mime: "image/png",
        isSupportedMime: true,
        resized: false,
        webpBlob: webpMarginal,
        fallbackBlob: null,
      }),
    ).toBe(orig);

    expect(
      chooseNormalizedBlob(orig, {
        mime: "image/png",
        isSupportedMime: true,
        resized: true,
        webpBlob: webpMarginal,
        fallbackBlob: fallback,
      }),
    ).toBe(fallback);

    // GIF 永不转 WebP
    expect(
      chooseNormalizedBlob(orig, {
        mime: "image/gif",
        isSupportedMime: true,
        resized: false,
        webpBlob: webpSmall,
        fallbackBlob: null,
      }),
    ).toBe(orig);
  });
});
