import { expect, test } from "bun:test";
import { treeIcon } from "../src/TreeIcon";

test("file icons prefer known names and ignore extension case", () => {
  expect(treeIcon("package.json")).not.toBe(treeIcon("data.json"));
  expect(treeIcon("sample.TS")).toBe(treeIcon("sample.ts"));
  expect(treeIcon("sample.ts")).not.toBe(treeIcon("sample.tsx"));
  expect(treeIcon(".gitignore")).not.toBe(treeIcon("unknown"));
  expect(treeIcon("constructor")).toBe(treeIcon("file.unknown"));
});

test("directory icons ignore file extensions and distinguish common folders", () => {
  expect(treeIcon("src", true)).not.toBe(treeIcon("other", true));
  expect(treeIcon("file.ts", true)).toBe(treeIcon("other", true));
  expect(treeIcon("other", true, true)).not.toBe(treeIcon("other", true));
});
