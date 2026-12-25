import { invoke, type Channel } from "@tauri-apps/api/core";
import type { ITheme } from "@xterm/xterm";
import type { Mode, themeColors } from "./theme";

export type TerminalEvent =
  | { type: "output"; data: string }
  | { type: "exit"; code?: number | null };

export type TerminalSpawned = {
  id: string;
  shell: string;
  cwd: string;
};

export type TerminalKeyEvent = {
  type: string;
  key: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey: boolean;
  isComposing?: boolean;
  keyCode?: number;
};

export type TerminalKeyAction =
  | "ignore"
  | "app"
  | "copy"
  | "native-paste"
  | "clipboard-paste"
  | "terminal";

export function spawnTerminal(
  project: number,
  cols: number,
  rows: number,
  onEvent: Channel<TerminalEvent>,
): Promise<TerminalSpawned> {
  return invoke<TerminalSpawned>("terminal_spawn", {
    project,
    cols,
    rows,
    onEvent,
  });
}

export function writeTerminal(id: string, data: string): Promise<void> {
  return invoke("terminal_write", { id, data });
}

export function resizeTerminal(
  id: string,
  cols: number,
  rows: number,
): Promise<void> {
  return invoke("terminal_resize", { id, cols, rows });
}

export function closeTerminal(id: string): Promise<void> {
  return invoke("terminal_close", { id });
}

const LIGHT_ANSI = {
  black: "#24292F",
  red: "#B62324",
  green: "#116329",
  yellow: "#8A4F00",
  blue: "#0969DA",
  magenta: "#8250DF",
  cyan: "#0E6B7B",
  white: "#6E7781",
  brightBlack: "#57606A",
  brightRed: "#CF222E",
  brightGreen: "#1A7F37",
  brightYellow: "#9A6700",
  brightBlue: "#218BFF",
  brightMagenta: "#A475F9",
  brightCyan: "#1B7C83",
  brightWhite: "#8C959F",
} as const;

const DARK_ANSI = {
  black: "#3B4252",
  red: "#F7768E",
  green: "#73DACA",
  yellow: "#E0AF68",
  blue: "#7AA2F7",
  magenta: "#BB9AF7",
  cyan: "#7DCFFF",
  white: "#C0CAF5",
  brightBlack: "#5C677D",
  brightRed: "#FF899D",
  brightGreen: "#8FE8D8",
  brightYellow: "#F0C37E",
  brightBlue: "#94B5FF",
  brightMagenta: "#CCAFFF",
  brightCyan: "#99DCFF",
  brightWhite: "#E6EDF7",
} as const;

export function buildTerminalTheme(
  mode: Mode,
  colors: ReturnType<typeof themeColors>,
): ITheme {
  const palette = mode === "dark" ? DARK_ANSI : LIGHT_ANSI;
  const bg = colors["--bg"];
  const ink = colors["--ink"];
  const accent = colors["--accent"];
  return {
    background: bg,
    foreground: ink,
    cursor: accent,
    cursorAccent: bg,
    selectionBackground: `${accent}${mode === "dark" ? "40" : "33"}`,
    selectionInactiveBackground: `${ink}${mode === "dark" ? "26" : "1F"}`,
    ...palette,
  };
}

export function classifyTerminalKey(
  e: TerminalKeyEvent,
  hasSelection: boolean,
): TerminalKeyAction {
  if (e.type !== "keydown" || e.isComposing || e.keyCode === 229) {
    return "ignore";
  }
  const key = e.key.toLowerCase();
  const noAltMeta = !e.altKey && !e.metaKey;
  if (e.ctrlKey && e.shiftKey && noAltMeta && key === "m") {
    return "app";
  }
  if (e.ctrlKey && !e.shiftKey && noAltMeta && key === "c" && hasSelection) {
    return "copy";
  }
  if (e.ctrlKey && e.shiftKey && noAltMeta && key === "c" && hasSelection) {
    return "copy";
  }
  if (e.ctrlKey && !e.shiftKey && noAltMeta && key === "v") {
    return "native-paste";
  }
  if (e.ctrlKey && e.shiftKey && noAltMeta && key === "v") {
    return "clipboard-paste";
  }
  return "terminal";
}
