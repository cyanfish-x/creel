import { expect, test } from "bun:test";
import { fileTreeLayout } from "../src/fileTreeLayout";

test("tree layout reserves the measured empty state or the preview minimum", () => {
  expect(fileTreeLayout(400, 175, null)).toEqual({ overlay: false, width: 140 });
  expect(fileTreeLayout(400, 320, null)).toEqual({ overlay: true, width: 192 });
  expect(fileTreeLayout(459, 320, 480)).toEqual({ overlay: true, width: 280 });
  expect(fileTreeLayout(460, 320, 480)).toEqual({ overlay: false, width: 140 });
});

test("saved and dragged widths share limits without losing the preferred width", () => {
  expect(fileTreeLayout(600, 175, 480).width).toBe(210);
  expect(fileTreeLayout(600, 320, 480).width).toBe(210);
  expect(fileTreeLayout(738, 320, 480).width).toBe(258);
  expect(fileTreeLayout(900, 320, 480).width).toBe(280);
  expect(fileTreeLayout(1200, 320, 480).width).toBe(280);
  expect(fileTreeLayout(900, 320, 50).width).toBe(140);
  expect(fileTreeLayout(400, 320, 50)).toEqual({ overlay: true, width: 140 });
  expect(fileTreeLayout(200, 175, 480).width).toBe(160);
});

test("widening the panel gives extra space primarily to the file viewer", () => {
  const at500 = fileTreeLayout(500, 320, 480);
  const at738 = fileTreeLayout(738, 320, 480);
  const at1000 = fileTreeLayout(1000, 320, 480);
  expect(at500).toEqual({ overlay: false, width: 175 });
  expect(at738).toEqual({ overlay: false, width: 258 });
  expect(at1000).toEqual({ overlay: false, width: 280 });
  expect(500 - at500.width).toBe(325);
  expect(738 - at738.width).toBe(480);
  expect(1000 - at1000.width).toBe(720);
  expect(fileTreeLayout(738, 320, null)).toEqual({ overlay: false, width: 216 });
  expect(fileTreeLayout(1000, 320, null)).toEqual({ overlay: false, width: 216 });
});
