import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { verifyBuiltEntry } from "../scripts/build";

function withDist(setup: (dir: string) => void, run: (dir: string) => void) {
  const dir = mkdtempSync(join(tmpdir(), "creel-build-test-"));
  try {
    setup(dir);
    run(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

describe("verifyBuiltEntry", () => {
  test("accepts index.html pointing at the app mount entry", () => {
    withDist(
      (dir) => {
        writeFileSync(
          join(dir, "index.html"),
          '<!doctype html><script type="module" crossorigin src="./index-app.js"></script>',
        );
        writeFileSync(
          join(dir, "index-app.js"),
          'const el = document.getElementById("root");',
        );
      },
      (dir) => {
        expect(verifyBuiltEntry(dir)).toBe("./index-app.js");
      },
    );
  });

  test("rejects index.html pointing at a chunk without root mount (Bun 1.3.14 #24344)", () => {
    withDist(
      (dir) => {
        writeFileSync(
          join(dir, "index.html"),
          '<!doctype html><script type="module" crossorigin src="./index-chunk.js"></script>',
        );
        writeFileSync(join(dir, "index-chunk.js"), "export function helper() { return 1; }");
      },
      (dir) => {
        expect(() => verifyBuiltEntry(dir)).toThrow(/不含应用挂载逻辑/);
      },
    );
  });

  test("rejects missing module script or missing entry file", () => {
    withDist(
      (dir) => {
        writeFileSync(join(dir, "index.html"), "<!doctype html><div id='root'></div>");
      },
      (dir) => {
        expect(() => verifyBuiltEntry(dir)).toThrow(/未找到 module script/);
      },
    );
    withDist(
      (dir) => {
        writeFileSync(
          join(dir, "index.html"),
          '<!doctype html><script type="module" src="./missing.js"></script>',
        );
      },
      (dir) => {
        expect(() => verifyBuiltEntry(dir)).toThrow(/不存在/);
      },
    );
  });
});
