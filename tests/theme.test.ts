import { readFonts } from "../src/fonts";
import { describe, expect, test } from "bun:test";
import { contrast, isHex, presets, readThemes, themeColors } from "../src/theme";

describe("appearance", () => {
  test("invalid settings only reset the affected mode", () => {
    expect(readThemes("{")).toEqual(readThemes(null));
    expect(readThemes(JSON.stringify({ light: { ...presets.light.paper, accent: "red" }, dark: presets.dark.forest })))
      .toEqual({ light: presets.light.creel, dark: presets.dark.forest });
    expect(isHex("#adF500")).toBe(true);
    for (const bad of ["#123", "#AABBCCDD", "#ABCDEX", 123456, null]) expect(isHex(bad)).toBe(false);
  });

  for (const mode of ["light", "dark"] as const) {
    test(mode + " presets and low-contrast input keep text and actions readable", () => {
      const samples = ["#FFFFFF", "#000000", "#FFFF00", "#767676", "#FF0000"];
      for (const palette of [
        ...Object.values(presets[mode]),
        ...samples.map((color) => ({ background: color, foreground: color, accent: color })),
      ]) {
        const c = themeColors(mode, palette);
        for (const bg of [c["--bg"], c["--panel"], c["--soft"], c["--active"], c["--composer-bg"]]) {
          for (const fg of [c["--ink"], c["--accent"], c["--muted"], c["--positive"], c["--negative"], c["--warning"]]) {
            expect(contrast(bg, fg)).toBeGreaterThanOrEqual(4.5);
          }
        }
        for (const bg of [c["--btn-primary-bg"], c["--btn-primary-hover"]]) {
          expect(contrast(bg, c["--btn-primary-fg"])).toBeGreaterThanOrEqual(4.5);
        }
      }
    });
    test(mode + " Git status colors keep their own hue when the accent changes", () => {
      const c = themeColors(mode, { ...presets[mode].creel, accent: "#FF00FF" });
      expect(c["--positive"]).not.toBe(c["--accent"]);
      expect(c["--positive"]).not.toBe(c["--negative"]);
    });
  }
});

test("font preferences validate family and size independently", () => {
  expect(readFonts("{")).toEqual({ family: "system", size: 14 });
  expect(readFonts('{"family":"Georgia","size":13}')).toEqual({ family: "Georgia", size: 14 });
  for (const size of [12, 14, 16]) {
    expect(readFonts(JSON.stringify({ family: "unknown", size }))).toEqual({ family: "system", size });
  }
});
