import { describe, expect, test } from "bun:test";
import { extractErrorCode, formatError } from "../src/errors";
import { en } from "../src/locales/en";
import { zhCN } from "../src/locales/zh-CN";
import { buildTerminalTheme, classifyTerminalKey, type TerminalKeyEvent } from "../src/terminal";
import { contrast, presets, themeColors } from "../src/theme";

const ANSI_KEYS = [
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const;

function makeKey(overrides: Partial<TerminalKeyEvent> = {}): TerminalKeyEvent {
  return {
    type: "keydown",
    key: "a",
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    metaKey: false,
    isComposing: false,
    keyCode: 65,
    ...overrides,
  };
}

describe("buildTerminalTheme", () => {
  test("builds complete light and dark themes from ThemeRoot colors", () => {
    const lightColors = themeColors("light", presets.light.creel);
    const lightTheme = buildTerminalTheme("light", lightColors);
    expect(lightTheme.background).toBe(lightColors["--bg"]);
    expect(lightTheme.foreground).toBe(lightColors["--ink"]);
    expect(lightTheme.cursor).toBe(lightColors["--accent"]);
    expect(lightTheme.cursorAccent).toBe(lightColors["--bg"]);
    expect(lightTheme.selectionBackground).toMatch(/^#[0-9A-F]{8}$/i);
    expect(lightTheme.selectionInactiveBackground).toMatch(/^#[0-9A-F]{8}$/i);

    for (const k of ANSI_KEYS) {
      expect(lightTheme[k]).toMatch(/^#[0-9A-F]{6}$/i);
    }
    // 浅色主题下绿/黄/青色保持充足可读对比度
    expect(contrast(lightTheme.green!, lightTheme.background!)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(lightTheme.yellow!, lightTheme.background!)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(lightTheme.cyan!, lightTheme.background!)).toBeGreaterThanOrEqual(4.5);

    const darkColors = themeColors("dark", presets.dark.creel);
    const darkTheme = buildTerminalTheme("dark", darkColors);
    expect(darkTheme.background).toBe(darkColors["--bg"]);
    expect(darkTheme.foreground).toBe(darkColors["--ink"]);
    expect(darkTheme.cursor).toBe(darkColors["--accent"]);
    for (const k of ANSI_KEYS) {
      expect(darkTheme[k]).toMatch(/^#[0-9A-F]{6}$/i);
    }
  });
});

describe("classifyTerminalKey", () => {
  test("ignores non-keydown events and IME composition", () => {
    expect(classifyTerminalKey(makeKey({ type: "keyup", key: "c", ctrlKey: true }), true)).toBe("ignore");
    expect(classifyTerminalKey(makeKey({ type: "keypress", key: "v", ctrlKey: true }), false)).toBe("ignore");
    expect(classifyTerminalKey(makeKey({ isComposing: true, key: "c", ctrlKey: true }), true)).toBe("ignore");
    expect(classifyTerminalKey(makeKey({ keyCode: 229, key: "Process" }), false)).toBe("ignore");
  });

  test("handles copy, native-paste, clipboard-paste, and app shortcuts", () => {
    expect(classifyTerminalKey(makeKey({ key: "c", ctrlKey: true }), true)).toBe("copy");
    expect(classifyTerminalKey(makeKey({ key: "c", ctrlKey: true }), false)).toBe("terminal");

    expect(classifyTerminalKey(makeKey({ key: "C", ctrlKey: true, shiftKey: true }), true)).toBe("copy");
    expect(classifyTerminalKey(makeKey({ key: "C", ctrlKey: true, shiftKey: true }), false)).toBe("terminal");

    expect(classifyTerminalKey(makeKey({ key: "v", ctrlKey: true }), false)).toBe("native-paste");
    expect(classifyTerminalKey(makeKey({ key: "V", ctrlKey: true, shiftKey: true }), false)).toBe("clipboard-paste");

    expect(classifyTerminalKey(makeKey({ key: "M", ctrlKey: true, shiftKey: true }), false)).toBe("app");
    expect(classifyTerminalKey(makeKey({ key: "m", ctrlKey: true }), false)).toBe("terminal");

    expect(classifyTerminalKey(makeKey({ key: "k", ctrlKey: true }), false)).toBe("terminal");
    expect(classifyTerminalKey(makeKey({ key: "p", ctrlKey: true }), false)).toBe("terminal");
    expect(classifyTerminalKey(makeKey({ key: "Escape" }), false)).toBe("terminal");
    expect(classifyTerminalKey(makeKey({ key: "v", ctrlKey: true, altKey: true }), false)).toBe("terminal");
  });
});

describe("terminal error codes", () => {
  test("extracts and localizes TERMINAL_LIMIT and TERMINAL_SPAWN_FAILED", () => {
    const limitRaw = "[CREEL_ERR:TERMINAL_LIMIT:20] Too many terminals";
    expect(extractErrorCode(limitRaw)).toEqual({
      code: "TERMINAL_LIMIT",
      rawCode: "TERMINAL_LIMIT",
      arg: "20",
      fallback: "Too many terminals",
    });
    expect(formatError(limitRaw, en.errors)).toContain("20");
    expect(formatError(limitRaw, zhCN.errors)).toContain("20");

    const spawnRaw = "[CREEL_ERR:TERMINAL_SPAWN_FAILED] Failed to spawn";
    expect(extractErrorCode(spawnRaw)).toEqual({
      code: "TERMINAL_SPAWN_FAILED",
      rawCode: "TERMINAL_SPAWN_FAILED",
      fallback: "Failed to spawn",
    });
    expect(formatError(spawnRaw, en.errors)).toBe(en.errors.TERMINAL_SPAWN_FAILED());
    expect(formatError(spawnRaw, zhCN.errors)).toBe(zhCN.errors.TERMINAL_SPAWN_FAILED());
  });
});
