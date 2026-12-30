export type Mode = "light" | "dark";
export type Palette = { background: string; foreground: string; accent: string };
export type Themes = Record<Mode, Palette>;
export const themeKey = "creel.themes.v1";

export const presets = {
  light: {
    creel: { background: "#FFFFFF", foreground: "#242A30", accent: "#087969" },
    paper: { background: "#F7F4ED", foreground: "#38352F", accent: "#93613A" },
    mist: { background: "#F0F4F8", foreground: "#283747", accent: "#346AB0" },
  },
  dark: {
    creel: { background: "#1B1E24", foreground: "#E0E5EB", accent: "#67D7BF" },
    midnight: { background: "#171B2E", foreground: "#DCE3F5", accent: "#92A8FF" },
    forest: { background: "#16231F", foreground: "#DCEAE3", accent: "#66C79F" },
    graphite: { background: "#222326", foreground: "#E4E4E7", accent: "#B1B1BA" },
  },
};
export const channels = ["background", "foreground", "accent"] as const;
export const isHex = (value: unknown): value is string =>
  typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value);

export function readThemes(raw: string | null): Themes {
  const themes = { light: presets.light.creel, dark: presets.dark.creel };
  if (!raw) return themes;
  try {
    const saved = JSON.parse(raw);
    for (const mode of ["light", "dark"] as const) {
      const p = saved?.[mode];
      if (channels.every((key) => isHex(p?.[key]))) {
        themes[mode] = { background: p.background, foreground: p.foreground, accent: p.accent };
      }
    }
  } catch {
    // 损坏的本地配置不应阻止启动。
  }
  return themes;
}

export const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
function mix(a: string, b: string, amount: number) {
  const target = rgb(b);
  return "#" + rgb(a).map((v, i) =>
    Math.round(v + (target[i] - v) * amount).toString(16).padStart(2, "0")
  ).join("").toUpperCase();
}
function luminance(hex: string) {
  const [r, g, b] = rgb(hex).map((v) => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
export function contrast(a: string, b: string) {
  const x = luminance(a), y = luminance(b);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

// 只校正展示色，保留用户输入，方便换底色后恢复原色。
function adjust(source: string, target: string, valid: (color: string) => boolean) {
  if (valid(source)) return source;
  let low = 0, high = 1;
  for (let i = 0; i < 10; i++) {
    const mid = (low + high) / 2;
    if (valid(mix(source, target, mid))) high = mid;
    else low = mid;
  }
  return mix(source, target, high);
}

export function themeColors(mode: Mode, palette: Palette) {
  const dark = mode === "dark";
  const white = "#FFFFFF", black = "#000000";
  const text = dark ? white : black;
  const bg = adjust(palette.background, dark ? black : white,
    (c) => dark ? luminance(c) <= 0.075 : luminance(c) >= 0.45);
  const panel = mix(bg, black, dark ? 0.18 : 0.034);
  const soft = mix(bg, text, dark ? 0.075 : 0.055);
  const tint = adjust(palette.accent, text, (c) => contrast(c, bg) >= 4.5);
  const active = mix(bg, tint, dark ? 0.15 : 0.11);
  const surfaces = [bg, panel, soft, active];
  const readable = (c: string) => surfaces.every((base) => contrast(c, base) >= 4.5);
  const ink = adjust(palette.foreground, text, readable);
  const accent = adjust(palette.accent, text, readable);
  const onButton = contrast(tint, white) >= 4.5 ? white : black;
  const hover = mix(tint, black, 0.12);
  return {
    "--bg": bg, "--panel": panel, "--soft": soft, "--active": active,
    "--ink": ink, "--accent": accent,
    "--positive": adjust(dark ? "#65D99C" : "#168356", text, readable),
    "--negative": adjust(dark ? "#FF959B" : "#BF413D", text, readable),
    "--warning": adjust(dark ? "#EFBD72" : "#A16516", text, readable),
    "--muted": adjust(mix(bg, ink, 0.56), text, readable),
    "--line": mix(bg, ink, dark ? 0.16 : 0.13),
    "--composer-bg": dark ? mix(bg, white, 0.044) : mix(bg, white, 0.45),
    "--btn-primary-bg": tint,
    "--btn-primary-fg": onButton,
    "--btn-primary-hover": contrast(hover, onButton) >= 4.5 ? hover : mix(tint, white, 0.16),
  };
}
