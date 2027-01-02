import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nProvider } from "../src/i18n";
import { ImageContextMenu } from "../src/ImageContextMenu";
import { classifyLightboxKey } from "../src/ImageLightbox";
import type { ChatImage } from "../src/attachments";

const SAMPLE_IMG: ChatImage = {
  id: "0123456789abcdef0123456789abcdef",
  path: "C:/Users/demo/AppData/Roaming/creel/attachments/0123456789abcdef0123456789abcdef.webp",
  mime: "image/webp",
  size: 1234,
  name: "报错截图.webp",
};

const noop = () => {};

function renderMenu(opts: {
  locale: "zh-CN" | "en";
  native?: boolean;
  image?: ChatImage;
  elevated?: boolean;
}) {
  return renderToStaticMarkup(
    <I18nProvider preference={opts.locale} onChangePreference={noop}>
      <ImageContextMenu
        state={{
          image: opts.image ?? SAMPLE_IMG,
          top: 40,
          left: 80,
          elevated: opts.elevated,
        }}
        native={opts.native ?? true}
        onCopy={noop}
        onOpenInTab={noop}
        onReveal={noop}
        onSaveAs={noop}
        onClose={noop}
      />
    </I18nProvider>,
  );
}

describe("ImageContextMenu", () => {
  test("renders all four Chinese actions enabled for available native image", () => {
    const html = renderMenu({ locale: "zh-CN", native: true });
    expect(html).toContain("复制图像");
    expect(html).toContain("在新标签页中打开图像");
    expect(html).toContain("在资源管理器中打开");
    expect(html).toContain("另存为…");
    expect(html).not.toContain('disabled=""');
    expect(html).not.toContain("elevated");
  });

  test("renders English labels and elevated class inside lightbox", () => {
    const html = renderMenu({ locale: "en", native: true, elevated: true });
    expect(html).toContain("Copy image");
    expect(html).toContain("Open image in new tab");
    expect(html).toContain("Reveal in File Explorer");
    expect(html).toContain("Save copy as…");
    expect(html).toContain("imageContextMenu elevated");
  });

  test("disables actions when image is missing or outside desktop runtime", () => {
    const missingHtml = renderMenu({
      locale: "zh-CN",
      native: true,
      image: { ...SAMPLE_IMG, missing: true },
    });
    expect((missingHtml.match(/disabled=""/g) ?? []).length).toBe(4);

    const webHtml = renderMenu({ locale: "zh-CN", native: false });
    expect((webHtml.match(/disabled=""/g) ?? []).length).toBe(4);
  });

  test("disables only path-dependent actions when image id exists but path is empty", () => {
    const html = renderMenu({
      locale: "zh-CN",
      native: true,
      image: { ...SAMPLE_IMG, path: "" },
    });
    const buttons = html.match(/<button\b[^>]*>[\s\S]*?<\/button>/g) ?? [];
    expect(buttons.length).toBe(4);
    expect(buttons[0]).toContain("复制图像");
    expect(buttons[0]).not.toContain('disabled=""');
    expect(buttons[1]).toContain("在新标签页中打开图像");
    expect(buttons[1]).toContain('disabled=""');
    expect(buttons[2]).toContain("在资源管理器中打开");
    expect(buttons[2]).toContain('disabled=""');
    expect(buttons[3]).toContain("另存为…");
    expect(buttons[3]).not.toContain('disabled=""');
  });

  test("allows openInTab and reveal for external generated image without attachment id", () => {
    const html = renderMenu({
      locale: "zh-CN",
      native: true,
      image: {
        id: "",
        path: "C:/Users/demo/.codex/generated_images/t1/exec-1.png",
        mime: "image/png",
        size: 1234,
        name: "exec-1.png",
      },
    });
    const buttons = html.match(/<button\b[^>]*>[\s\S]*?<\/button>/g) ?? [];
    expect(buttons.length).toBe(4);
    expect(buttons[0]).toContain("复制图像");
    expect(buttons[0]).toContain('disabled=""');
    expect(buttons[1]).toContain("在新标签页中打开图像");
    expect(buttons[1]).not.toContain('disabled=""');
    expect(buttons[2]).toContain("在资源管理器中打开");
    expect(buttons[2]).not.toContain('disabled=""');
    expect(buttons[3]).toContain("另存为…");
    expect(buttons[3]).toContain('disabled=""');
  });
});

describe("classifyLightboxKey", () => {
  test("suppresses Esc and Ctrl+0 while image context menu is open or event is prevented", () => {
    const esc = { key: "Escape", ctrlKey: false, metaKey: false, defaultPrevented: false };
    const reset = { key: "0", ctrlKey: true, metaKey: false, defaultPrevented: false };

    expect(classifyLightboxKey(esc, true)).toBeNull();
    expect(classifyLightboxKey(reset, true)).toBeNull();
    expect(classifyLightboxKey({ ...esc, defaultPrevented: true }, false)).toBeNull();
    expect(classifyLightboxKey(esc, false)).toBe("close");
    expect(classifyLightboxKey(reset, false)).toBe("reset");
  });
});
