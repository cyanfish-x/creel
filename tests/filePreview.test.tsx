import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import {
  isImageFile,
  isMarkdownFile,
  isSvgFile,
  resolveRelativePath,
} from "../src/fs";
import { en } from "../src/locales/en";
import { MarkdownPreview } from "../src/MarkdownPreview";

test("文件类型判定准确区分 Markdown、SVG 和位图图片", () => {
  expect(isMarkdownFile("README.md")).toBe(true);
  expect(isMarkdownFile("docs/guide.MARKDOWN")).toBe(true);
  expect(isMarkdownFile("page.mdx")).toBe(true);
  expect(isMarkdownFile("src/main.tsx")).toBe(false);

  expect(isSvgFile("assets/logo.svg")).toBe(true);
  expect(isSvgFile("assets/logo.png")).toBe(false);
  expect(isImageFile("assets/logo.svg")).toBe(false);

  for (const img of [
    "a.png",
    "b.JPG",
    "c.jpeg",
    "d.gif",
    "e.webp",
    "f.bmp",
    "g.ico",
    "h.avif",
  ]) {
    expect(isImageFile(img)).toBe(true);
  }
  expect(isImageFile("README.md")).toBe(false);
});

test("resolveRelativePath 规范化相对路径并过滤外链、锚点与越界路径", () => {
  expect(resolveRelativePath("docs/guide.md", "./img/demo.png")).toBe(
    "docs/img/demo.png",
  );
  expect(resolveRelativePath("docs/sub/guide.md", "../arch.md#section")).toBe(
    "docs/arch.md",
  );
  expect(resolveRelativePath("docs/guide.md", "/README.md?raw=1")).toBe(
    "README.md",
  );
  expect(resolveRelativePath("docs/guide.md", "a%20b.png")).toBe("docs/a b.png");
  expect(resolveRelativePath("docs/guide.md", "..\\other.md")).toBe("other.md");

  expect(resolveRelativePath("docs/guide.md", "../../secret.png")).toBeNull();
  expect(resolveRelativePath("README.md", "../secret.png")).toBeNull();
  expect(resolveRelativePath("README.md", "#intro")).toBeNull();
  expect(resolveRelativePath("README.md", "https://example.com/a.png")).toBeNull();
  expect(resolveRelativePath("README.md", "mailto:a@b.com")).toBeNull();
  expect(resolveRelativePath("README.md", "data:image/png;base64,AAA")).toBeNull();
  expect(resolveRelativePath("README.md", "//cdn.example.com/a.png")).toBeNull();
});

test("MarkdownPreview 渲染 GFM 语法与安全 HTML（如居中标题/logo/锚点），过滤危险标签与事件", () => {
  const md = [
    '<p align="center">',
    '  <img src="src/logo.svg" width="88" height="88" alt="Creel" onerror="alert(1)">',
    "</p>",
    '<h1 align="center">Creel</h1>',
    '<p align="center"><a href="README.en.md">English</a> · <a href="#快速开始">快速开始</a></p>',
    "",
    "## 快速开始",
    "",
    "| 项目 | 状态 |",
    "| --- | ---: |",
    "| 预览 | 就绪 |",
    "",
    "查看 [文档](./guide.md) 或 [外链](https://example.com)",
    "",
    "![本地图](./logo.png)",
    "![外链图](https://example.com/a.png)",
    "",
    "<script>alert(1)</script>",
  ].join("\n");

  const html = renderToStaticMarkup(
    <MarkdownPreview
      content={md}
      projectId={0}
      filePath="README.md"
      onOpenFile={() => {}}
    />,
  );

  expect(html).toContain('<h1 align="center">Creel</h1>');
  expect(html).toContain('<p align="center">');
  expect(html).toContain("Creel");
  expect(html).toContain(en.markdown.clickToPreview("README.en.md"));
  expect(html).toContain("#快速开始");
  expect(html).toContain("<table>");
  expect(html).toContain("text-align:right");
  expect(html).toContain('class="fileRefLink"');
  expect(html).toContain(en.markdown.clickToPreview("guide.md"));
  expect(html).toContain("本地图");
  expect(html).toContain("外链图");
  expect(html).not.toMatch(/<script|onerror|<img|<a /);
});
