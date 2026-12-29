import { expect, test } from "bun:test";
import { scopeSvgIds, treeIcon } from "../src/TreeIcon";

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

test("scopeSvgIds isolates duplicate gradient, mask, filter, and use ids", () => {
  for (const name of ["main.rs", "app.py", "doc.pdf"]) {
    const body = treeIcon(name).body;
    const first = scopeSvgIds(body, "inst-a");
    const second = scopeSvgIds(body, "inst-b");
    const idsA = [...first.matchAll(/\bid="([^"]+)"/g)].map((m) => m[1]);
    const idsB = [...second.matchAll(/\bid="([^"]+)"/g)].map((m) => m[1]);
    expect(idsA.length).toBeGreaterThan(0);
    expect(idsA.every((id) => id.startsWith("inst-a-"))).toBe(true);
    expect(idsA.some((id) => idsB.includes(id))).toBe(false);
    const idSet = new Set(idsA);
    for (const ref of first.matchAll(/url\(#([^)]+)\)|(?:xlink:)?href="#([^"]+)"/g)) {
      expect(idSet.has(ref[1] ?? ref[2])).toBe(true);
    }
  }
  const plain = treeIcon("sample.ts").body;
  expect(scopeSvgIds(plain, "inst-a")).toBe(plain);
});
