import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import {
  FileActions,
  FileContextMenu,
  resolveFileMenuTarget,
  type FileTarget,
} from "../src/FileContextMenu";
import { I18nProvider } from "../src/i18n";

const noop = () => {};

function renderMenu(opts: {
  locale?: "zh-CN" | "en";
  target?: Partial<FileTarget>;
  root?: string;
  actions?: { root: string; add: (path: string) => void; open: (path: string) => void } | null;
}) {
  const actions =
    opts.actions === undefined
      ? { root: "D:\\repo", add: noop, open: noop }
      : opts.actions;
  const target: FileTarget = {
    left: 40,
    top: 80,
    path: "docs/note.md",
    ...opts.target,
  };
  const menu = (
    <FileContextMenu
      target={target}
      root={opts.root}
      onClose={noop}
      onReveal={noop}
      notify={noop}
    />
  );
  return renderToStaticMarkup(
    <I18nProvider preference={opts.locale ?? "zh-CN"} onChangePreference={noop}>
      {actions ? (
        <FileActions.Provider value={actions}>{menu}</FileActions.Provider>
      ) : (
        menu
      )}
    </I18nProvider>,
  );
}

describe("resolveFileMenuTarget", () => {
  test("normalizes Windows paths inside repo and subfolder projects", () => {
    expect(
      resolveFileMenuTarget({ path: "docs\\note.md" }, "D:\\repo", "D:\\repo"),
    ).toEqual({
      absolute: "D:\\repo\\docs\\note.md",
      relative: "docs/note.md",
      showOpen: true,
      showAdd: true,
    });

    expect(
      resolveFileMenuTarget(
        { path: "packages/app/src/main.ts" },
        "D:\\repo",
        "D:\\repo\\packages\\app",
      ),
    ).toEqual({
      absolute: "D:\\repo\\packages\\app\\src\\main.ts",
      relative: "src/main.ts",
      showOpen: true,
      showAdd: true,
    });

    expect(
      resolveFileMenuTarget(
        { path: "outside.md" },
        "D:\\repo",
        "D:\\repo\\packages\\app",
      ).relative,
    ).toBeNull();
  });

  test("gates open and add independently while hiding both for directories", () => {
    expect(
      resolveFileMenuTarget({ path: "src/", isDir: true, canOpen: true, canAdd: true }),
    ).toMatchObject({ showOpen: false, showAdd: false });

    expect(
      resolveFileMenuTarget({ path: "a.md", canOpen: true, canAdd: false }),
    ).toMatchObject({ showOpen: true, showAdd: false });

    expect(
      resolveFileMenuTarget({ path: "a.md", canOpen: false, canAdd: true }),
    ).toMatchObject({ showOpen: false, showAdd: true });
  });
});

describe("FileContextMenu", () => {
  test("renders open-in-new-tab first in Chinese and English for regular files", () => {
    const zh = renderMenu({ locale: "zh-CN" });
    const zhButtons = zh.match(/<button\b[^>]*>[\s\S]*?<\/button>/g) ?? [];
    expect(zhButtons.length).toBe(5);
    expect(zhButtons[0]).toContain("在新标签页打开");
    expect(zhButtons[0]).not.toContain('disabled=""');
    expect(zhButtons[1]).toContain("在资源管理器中显示");
    expect(zhButtons[4]).toContain("添加到聊天");
    expect(zhButtons[4]).not.toContain('disabled=""');

    const en = renderMenu({ locale: "en" });
    const enButtons = en.match(/<button\b[^>]*>[\s\S]*?<\/button>/g) ?? [];
    expect(enButtons.length).toBe(5);
    expect(enButtons[0]).toContain("Open in New Tab");
    expect(enButtons[0]).not.toContain('disabled=""');
  });

  test("hides open-in-new-tab and add-to-chat for directories and submodules", () => {
    const dirHtml = renderMenu({ target: { path: "src/", isDir: true } });
    expect(dirHtml).not.toContain("在新标签页打开");
    expect(dirHtml).not.toContain("添加到聊天");
    expect(dirHtml).toContain("在资源管理器中显示");

    const subHtml = renderMenu({
      target: { path: "vendor/lib", canOpen: false, canAdd: false },
    });
    expect(subHtml).not.toContain("在新标签页打开");
    expect(subHtml).not.toContain("添加到聊天");
  });

  test("supports independent canOpen and canAdd flags", () => {
    const openOnlyHtml = renderMenu({ target: { canOpen: true, canAdd: false } });
    expect(openOnlyHtml).toContain("在新标签页打开");
    expect(openOnlyHtml).not.toContain("添加到聊天");

    const addOnlyHtml = renderMenu({ target: { canOpen: false, canAdd: true } });
    expect(addOnlyHtml).not.toContain("在新标签页打开");
    expect(addOnlyHtml).toContain("添加到聊天");
  });

  test("disables open-in-new-tab and add-to-chat for deleted files, missing actions, or files outside project root", () => {
    const deletedHtml = renderMenu({ target: { deleted: true } });
    const deletedButtons = deletedHtml.match(/<button\b[^>]*>[\s\S]*?<\/button>/g) ?? [];
    expect(deletedButtons[0]).toContain('disabled=""');
    expect(deletedButtons[4]).toContain('disabled=""');

    const noActionsHtml = renderMenu({ actions: null });
    const noActionsButtons = noActionsHtml.match(/<button\b[^>]*>[\s\S]*?<\/button>/g) ?? [];
    expect(noActionsButtons[0]).toContain('disabled=""');
    expect(noActionsButtons[4]).toContain('disabled=""');

    const outsideHtml = renderMenu({
      root: "D:\\other-repo",
      actions: { root: "D:\\repo", add: noop, open: noop },
    });
    const outsideButtons = outsideHtml.match(/<button\b[^>]*>[\s\S]*?<\/button>/g) ?? [];
    expect(outsideButtons[0]).toContain('disabled=""');
    expect(outsideButtons[4]).toContain('disabled=""');
  });
});
