import { describe, expect, test } from "bun:test";
import {
  findActiveMention,
  formatMentionToken,
  highlightText,
  isLikelyFilePath,
  normalizeProjectRelPath,
  parseAbsoluteFileRef,
  parseFileRef,
  resolveInlineFileRef,
  splitMentions,
} from "../src/fileRef";

describe("fileRef parsing and normalization", () => {
  test("normalizes relative paths, backslashes, and in-project file:// URIs", () => {
    const root = "D:\\dev_work\\creel";
    expect(normalizeProjectRelPath("src\\main.tsx", root)).toBe("src/main.tsx");
    expect(normalizeProjectRelPath("./src/main.tsx", root)).toBe("src/main.tsx");
    expect(
      normalizeProjectRelPath("file:///d:/dev_work/creel/src/main.tsx", root),
    ).toBe("src/main.tsx");
    expect(
      normalizeProjectRelPath("/d:/dev_work/creel/src/style.css", root),
    ).toBe("src/style.css");
    expect(
      normalizeProjectRelPath("file:///D:/dev_work/creel/src/my%20file.ts", root),
    ).toBe("src/my file.ts");
    expect(normalizeProjectRelPath("../outside.ts", root)).toBeNull();
    expect(
      normalizeProjectRelPath("D:\\other_repo\\index.ts", root),
    ).toBeNull();
    expect(normalizeProjectRelPath("https://example.com/a.ts", root)).toBeNull();
  });

  test("parses optional line suffixes (:line, :line:col, #Lline)", () => {
    expect(parseFileRef("@src/main.tsx:42")).toEqual({
      path: "src/main.tsx",
      line: 42,
    });
    expect(parseFileRef("src/main.tsx:42:10")).toEqual({
      path: "src/main.tsx",
      line: 42,
    });
    expect(parseFileRef("src/main.tsx#L128")).toEqual({
      path: "src/main.tsx",
      line: 128,
    });
    expect(parseFileRef('@"dir/my file.ts"')).toEqual({
      path: "dir/my file.ts",
    });
    expect(
      parseFileRef("file:///d:/dev_work/creel/src/dock.ts#L55", "D:\\dev_work\\creel"),
    ).toEqual({
      path: "src/dock.ts",
      line: 55,
    });
  });

  test("isLikelyFilePath accepts real paths and rejects non-paths", () => {
    expect(isLikelyFilePath("src/main.tsx")).toBe(true);
    expect(isLikelyFilePath("src/main.tsx:42")).toBe(true);
    expect(isLikelyFilePath("package.json")).toBe(true);
    expect(isLikelyFilePath("Cargo.toml")).toBe(true);
    expect(isLikelyFilePath("README.md")).toBe(true);
    expect(isLikelyFilePath("src/foo.ts")).toBe(true);

    expect(isLikelyFilePath("foo.bar")).toBe(false);
    expect(isLikelyFilePath("https://example.com/a.ts")).toBe(false);
    expect(isLikelyFilePath("npm run build")).toBe(false);
    expect(isLikelyFilePath("G:\\下载")).toBe(false);
    expect(isLikelyFilePath("user@example.com")).toBe(false);
    expect(isLikelyFilePath("--flag")).toBe(false);
    expect(isLikelyFilePath(".ts")).toBe(false);
  });

  test("resolveInlineFileRef handles strict vs link mode", () => {
    const root = "D:\\dev_work\\creel";
    expect(resolveInlineFileRef("src/main.tsx:12", root, { strict: true })).toEqual({
      path: "src/main.tsx",
      line: 12,
    });
    expect(resolveInlineFileRef("foo.bar", root, { strict: true })).toBeNull();
    expect(
      resolveInlineFileRef("file:///D:/dev_work/creel/src/chat.ts#L9", root, {
        strict: false,
      }),
    ).toEqual({
      path: "src/chat.ts",
      line: 9,
    });
    expect(
      resolveInlineFileRef(
        "drafts/89-%E9%9D%92%E8%8A%B1%E9%B1%BC%E7%9A%84AI%E5%AD%A6%E4%B9%A0%E7%AC%94%E8%AE%B0-%E5%AD%A6%E4%B9%A0%E8%B7%AF%E7%BA%BFV3.0.md#L12",
        root,
        { strict: false, decode: true },
      ),
    ).toEqual({
      path: "drafts/89-青花鱼的AI学习笔记-学习路线V3.0.md",
      line: 12,
    });
    expect(
      resolveInlineFileRef("drafts/foo%23L12.md", root, {
        strict: false,
        decode: true,
      }),
    ).toEqual({
      path: "drafts/foo#L12.md",
    });
    expect(
      resolveInlineFileRef("drafts/100%done.md", root, {
        strict: false,
        decode: true,
      }),
    ).toEqual({
      path: "drafts/100%done.md",
    });
    expect(
      resolveInlineFileRef("drafts/%2e%2e/secret.md", root, {
        strict: false,
        decode: true,
      }),
    ).toBeNull();
    expect(
      resolveInlineFileRef("file:///D:/dev_work/creel/src/my%2520file.ts", root, {
        strict: false,
        decode: true,
      }),
    ).toEqual({
      path: "src/my%20file.ts",
    });
    expect(
      resolveInlineFileRef("drafts/my%20file.md", root, {
        strict: false,
      }),
    ).toEqual({
      path: "drafts/my%20file.md",
    });
  });

  test("splitMentions splits valid @file tokens while ignoring emails", () => {
    const parts = splitMentions(
      "请看 @src/main.tsx:12 和 @package.json，联系 a@b.com 或 @\"dir/a b.ts\"",
    );
    expect(parts).toEqual([
      "请看 ",
      { raw: "@src/main.tsx:12", ref: { path: "src/main.tsx", line: 12 } },
      " 和 ",
      { raw: "@package.json", ref: { path: "package.json" } },
      "，联系 a@b.com 或 ",
      { raw: '@"dir/a b.ts"', ref: { path: "dir/a b.ts" } },
    ]);

    expect(splitMentions("Check @src/main.tsx. Also @src/dock.ts:")).toEqual([
      "Check ",
      { raw: "@src/main.tsx", ref: { path: "src/main.tsx" } },
      ". Also ",
      { raw: "@src/dock.ts", ref: { path: "src/dock.ts" } },
      ":",
    ]);
  });

  test("findActiveMention detects cursor inside @query", () => {
    expect(findActiveMention("@ts", 3)).toEqual({
      from: 0,
      to: 3,
      query: "ts",
    });
    expect(findActiveMention("看看 @src/m", 9)).toEqual({
      from: 3,
      to: 9,
      query: "src/m",
    });
    expect(findActiveMention("看看 @", 4)).toEqual({
      from: 3,
      to: 4,
      query: "",
    });
    expect(findActiveMention("user@test", 9)).toBeNull();
    expect(findActiveMention("@src/main.tsx 之后", 16)).toBeNull();
  });

  test("formatMentionToken quotes paths with spaces", () => {
    expect(formatMentionToken("src\\main.tsx")).toBe("@src/main.tsx");
    expect(formatMentionToken("docs/my note.md")).toBe('@"docs/my note.md"');
  });

  test("highlightText matches case-insensitively", () => {
    expect(highlightText("tsconfig.json", "TS")).toEqual([
      { match: "ts" },
      "config.json",
    ]);
    expect(highlightText("fs.ts", "ts")).toEqual(["fs.", { match: "ts" }]);
    expect(highlightText("fs.ts", "")).toEqual(["fs.ts"]);
  });
});

test("parseAbsoluteFileRef parses out-of-project file:// and absolute paths safely", () => {
  expect(
    parseAbsoluteFileRef(
      "file:///C:/Users/Spring/.codex/generated_images/t1/exec-1.png",
      { decode: true },
    ),
  ).toEqual({
    path: "C:/Users/Spring/.codex/generated_images/t1/exec-1.png",
  });
  expect(
    parseAbsoluteFileRef("file:///C:/dir/%E4%B8%AD%E6%96%87%20%E5%9B%BE.png#L3", {
      decode: true,
    }),
  ).toEqual({
    path: "C:/dir/中文 图.png",
    line: 3,
  });
  expect(
    parseAbsoluteFileRef("file:///D:/dir/my%2520file.ts", { decode: true }),
  ).toEqual({
    path: "D:/dir/my%20file.ts",
  });
  expect(parseAbsoluteFileRef("C:\\temp\\a.png:12")).toEqual({
    path: "C:/temp/a.png",
    line: 12,
  });
  expect(parseAbsoluteFileRef("/d:/foo/bar.png")).toEqual({
    path: "d:/foo/bar.png",
  });
  expect(parseAbsoluteFileRef("src/main.tsx")).toBeNull();
  expect(parseAbsoluteFileRef("https://example.com/a.png")).toBeNull();
  expect(parseAbsoluteFileRef("javascript:alert(1)")).toBeNull();
});

test("explicit file references round-trip without truncation or inferred line numbers", () => {
  for (const path of ["src/a,b.ts", "src/a[1].ts", "foo(bar).ts", "a@b.ts", "hello.xyz",
    "src/notes#L42", "notes", "dir/my file.ts", "src/it's.ts"]) {
    const raw = formatMentionToken(path);
    expect(splitMentions(raw)).toEqual([{ raw, ref: { path } }]);
  }
  expect(splitMentions("@someone")).toEqual(["@someone"]);
  expect(splitMentions('@"../outside.xyz"')).toEqual(['@"../outside.xyz"']);
});
