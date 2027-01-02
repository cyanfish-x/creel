import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { GitHistory } from "../src/GitHistory";
import { I18nProvider } from "../src/i18n";
import { Select, resolveSelectPlacement } from "../src/Select";
import type { Status } from "../src/git";

const baseStatus: Status = {
  root: "D:/repo",
  branch: "main",
  oid: "0123456789abcdef0123456789abcdef01234567",
  upstream: "origin/main",
  ahead: 0,
  behind: 0,
  version: "v1",
  files: [],
};

const noop = () => {};

describe("Select dynamic placement & compact mode", () => {
  test("resolveSelectPlacement opens downward when space below fits and flips upward when cramped", () => {
    expect(resolveSelectPlacement(240, 300, 180, "bottom")).toEqual({
      placement: "bottom",
      maxHeight: undefined,
    });
    expect(resolveSelectPlacement(90, 260, 180, "bottom")).toEqual({
      placement: "top",
      maxHeight: undefined,
    });
    // 下方空间不足但仍大于上方时保持向下并限制最大高度
    expect(resolveSelectPlacement(140, 80, 220, "bottom")).toEqual({
      placement: "bottom",
      maxHeight: 134,
    });
    // 上方空间不足但仍大于下方时翻向上方并限制最大高度
    expect(resolveSelectPlacement(80, 150, 220, "bottom")).toEqual({
      placement: "top",
      maxHeight: 144,
    });
  });

  test("Select renders compact triggerLabel and active class without breaking default mode", () => {
    const smHtml = renderToStaticMarkup(
      <Select
        size="sm"
        value=""
        triggerLabel="作者"
        label="按作者筛选提交"
        active={false}
        minWidth={0}
        maxWidth={104}
        options={[{ value: "", label: "全部作者" }]}
        onChange={noop}
      />,
    );
    expect(smHtml).toContain("作者");
    expect(smHtml).toContain("max-width:104px");
    expect(smHtml).toContain('aria-label="按作者筛选提交"');

    const activeHtml = renderToStaticMarkup(
      <Select
        size="sm"
        value="Alice"
        triggerLabel="Alice"
        active
        minWidth={0}
        options={[
          { value: "", label: "全部作者" },
          { value: "Alice", label: "Alice", meta: "12" },
        ]}
        onChange={noop}
      />,
    );
    expect(activeHtml).toContain("Alice");
    expect(activeHtml).toContain("active");
  });
});

describe("GitHistory header search & author filter", () => {
  test("hides search and author controls when collapsed or repository has no commits", () => {
    const collapsed = renderToStaticMarkup(
      <I18nProvider preference="zh-CN">
        <GitHistory
          project={0}
          status={baseStatus}
          open={false}
          toggle={noop}
          notify={noop}
          height={240}
          dragging={false}
          onResizeStart={noop}
          onResize={noop}
          onResizeEnd={noop}
          onStep={noop}
        />
      </I18nProvider>,
    );
    expect(collapsed).toContain("提交历史");
    expect(collapsed).not.toContain("搜索提交…");
    expect(collapsed).not.toContain("按作者筛选提交");

    const unborn = renderToStaticMarkup(
      <I18nProvider preference="zh-CN">
        <GitHistory
          project={0}
          status={{ ...baseStatus, oid: "" }}
          open={true}
          toggle={noop}
          notify={noop}
          height={240}
          dragging={false}
          onResizeStart={noop}
          onResize={noop}
          onResizeEnd={noop}
          onStep={noop}
        />
      </I18nProvider>,
    );
    expect(unborn).toContain("暂无提交");
    expect(unborn).not.toContain("搜索提交…");
  });

  test("renders search input and author dropdown in header when expanded", () => {
    const openZh = renderToStaticMarkup(
      <I18nProvider preference="zh-CN">
        <GitHistory
          project={0}
          status={baseStatus}
          open={true}
          toggle={noop}
          notify={noop}
          height={240}
          dragging={false}
          onResizeStart={noop}
          onResize={noop}
          onResizeEnd={noop}
          onStep={noop}
        />
      </I18nProvider>,
    );
    expect(openZh).toContain("提交历史");
    expect(openZh).toContain('placeholder="搜索提交…"');
    expect(openZh).toContain('aria-label="搜索提交信息或哈希"');
    expect(openZh).toContain('aria-label="按作者筛选提交"');
    expect(openZh).toContain(">作者<");

    const openEn = renderToStaticMarkup(
      <I18nProvider preference="en">
        <GitHistory
          project={0}
          status={baseStatus}
          open={true}
          toggle={noop}
          notify={noop}
          height={240}
          dragging={false}
          onResizeStart={noop}
          onResize={noop}
          onResizeEnd={noop}
          onStep={noop}
        />
      </I18nProvider>,
    );
    expect(openEn).toContain("Commit History");
    expect(openEn).toContain('placeholder="Search commits…"');
    expect(openEn).toContain(">Author<");
  });
});
