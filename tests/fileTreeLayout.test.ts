import { expect, test } from "bun:test";
import { fileTreeLayout } from "../src/fileTreeLayout";

test("tree layout reserves the measured empty state or the preview minimum", () => {
  expect(fileTreeLayout(400, 175, null)).toEqual({ overlay: false, width: 192 });
  expect(fileTreeLayout(400, 320, null)).toEqual({ overlay: true, width: 192 });
  expect(fileTreeLayout(459, 320, 480)).toEqual({ overlay: true, width: 367 });
  expect(fileTreeLayout(460, 320, 480)).toEqual({ overlay: false, width: 140 });
});

test("saved and dragged widths share limits without losing the preferred width", () => {
  expect(fileTreeLayout(600, 175, 480).width).toBe(360);
  expect(fileTreeLayout(600, 320, 480).width).toBe(280);
  expect(fileTreeLayout(900, 320, 480).width).toBe(480);
  expect(fileTreeLayout(900, 320, 50).width).toBe(140);
  expect(fileTreeLayout(200, 175, 480).width).toBe(160);
});
