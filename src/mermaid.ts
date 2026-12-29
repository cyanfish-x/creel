import type { Mermaid } from "@mermaid-js/mermaid-base";
import { presets, themeColors, type Mode } from "./theme";

export type MermaidThemeInput = {
  mode: Mode;
  colors: ReturnType<typeof themeColors>;
  fontFamily?: string;
};

export type MermaidRenderSuccess = {
  ok: true;
  svg: string;
  width: number;
  height: number;
  diagramType: string;
};

export type MermaidErrorKind = "unsupported" | "syntax" | "limit" | "unknown";

export type MermaidRenderFailure = {
  ok: false;
  kind: MermaidErrorKind;
  diagramType?: string;
  message: string;
};

export type MermaidRenderResult = MermaidRenderSuccess | MermaidRenderFailure;

const CACHE_ID_PREFIX = "creel-mmd-tpl";
const MAX_CACHE_ENTRIES = 120;
const MAX_TEXT_SIZE = 50_000;
const MAX_EDGES = 500;

const DEFAULT_FONT_FAMILY = '"Segoe UI", "Microsoft YaHei UI", sans-serif';

export const SUPPORTED_MERMAID_DIAGRAMS = [
  "flowchart",
  "sequence",
  "class",
  "state",
  "er",
  "gantt",
  "pie",
  "mindmap",
  "gitGraph",
  "timeline",
  "xychart",
] as const;

let mermaidPromise: Promise<Mermaid> | null = null;
const renderCache = new Map<string, MermaidRenderSuccess>();
const inflightRenders = new Map<string, Promise<MermaidRenderResult>>();

export function isMermaidLanguage(language?: string): boolean {
  return language?.trim().toLowerCase() === "mermaid";
}

export function defaultMermaidTheme(mode: Mode = "light"): MermaidThemeInput {
  return {
    mode,
    colors: themeColors(mode, presets[mode].creel),
    fontFamily: DEFAULT_FONT_FAMILY,
  };
}

export function mermaidThemeKey(theme: MermaidThemeInput): string {
  const c = theme.colors;
  const font = theme.fontFamily || DEFAULT_FONT_FAMILY;
  return [
    theme.mode,
    c["--bg"],
    c["--panel"],
    c["--soft"],
    c["--active"],
    c["--ink"],
    c["--muted"],
    c["--line"],
    c["--accent"],
    font,
  ].join("|");
}

export function mermaidCacheKey(code: string, theme: MermaidThemeInput): string {
  return `${mermaidThemeKey(theme)}\0${code.trim()}`;
}

export function getCachedMermaid(
  code: string,
  theme: MermaidThemeInput,
): MermaidRenderSuccess | null {
  const key = mermaidCacheKey(code, theme);
  const hit = renderCache.get(key);
  if (!hit) return null;
  renderCache.delete(key);
  renderCache.set(key, hit);
  return hit;
}

export function clearMermaidCache(): void {
  renderCache.clear();
  inflightRenders.clear();
}

export function scopeMermaidSvgIds(svg: string, instanceId: string): string {
  const safeId = instanceId.replace(/[^a-zA-Z0-9_-]/g, "");
  if (!safeId) return svg;
  return svg.replaceAll(CACHE_ID_PREFIX, `creel-mmd-${safeId}`);
}

function buildRenderConfig(theme: MermaidThemeInput) {
  const { mode, colors } = theme;
  const fontFamily = theme.fontFamily || DEFAULT_FONT_FAMILY;
  const dark = mode === "dark";
  return {
    securityLevel: "strict" as const,
    linkSchemes: [] as readonly string[],
    limits: {
      maxTextSize: MAX_TEXT_SIZE,
      maxEdges: MAX_EDGES,
    },
    theme: "base" as const,
    darkMode: dark,
    fontFamily,
    fontSize: 14,
    themeVariables: {
      darkMode: dark,
      fontFamily,
      fontSize: "14px",
      background: colors["--bg"],
      primaryColor: colors["--soft"],
      primaryTextColor: colors["--ink"],
      primaryBorderColor: colors["--line"],
      secondaryColor: colors["--active"],
      secondaryTextColor: colors["--ink"],
      secondaryBorderColor: colors["--accent"],
      tertiaryColor: colors["--panel"],
      tertiaryTextColor: colors["--ink"],
      tertiaryBorderColor: colors["--line"],
      lineColor: colors["--muted"],
      textColor: colors["--ink"],
      mainBkg: colors["--soft"],
      nodeBorder: colors["--line"],
      clusterBkg: colors["--panel"],
      clusterBorder: colors["--line"],
      edgeLabelBackground: colors["--bg"],
      titleColor: colors["--ink"],
      actorBkg: colors["--soft"],
      actorBorder: colors["--line"],
      actorTextColor: colors["--ink"],
      actorLineColor: colors["--line"],
      signalColor: colors["--ink"],
      signalTextColor: colors["--ink"],
      labelBoxBkgColor: colors["--panel"],
      labelBoxBorderColor: colors["--line"],
      labelTextColor: colors["--ink"],
      noteBkgColor: colors["--active"],
      noteBorderColor: colors["--accent"],
      noteTextColor: colors["--ink"],
    },
  };
}

async function getMermaid(): Promise<Mermaid> {
  if (!mermaidPromise) {
    mermaidPromise = (async () => {
      const { createMermaid } = await import("@mermaid-js/mermaid-base");
      const instance = createMermaid();
      await instance.registerPlugins([
        {
          id: "flowchart",
          loader: () =>
            import("@mermaid-js/diagram-flowchart").then((m) => m.flowchart),
        },
        {
          id: "sequence",
          loader: () =>
            import("@mermaid-js/diagram-sequence").then((m) => m.sequence),
        },
        {
          id: "class",
          loader: () =>
            import("@mermaid-js/diagram-class").then((m) => m.classDiagram),
        },
        {
          id: "state",
          loader: () =>
            import("@mermaid-js/diagram-state").then((m) => m.state),
        },
        {
          id: "er",
          loader: () => import("@mermaid-js/diagram-er").then((m) => m.er),
        },
        {
          id: "gantt",
          loader: () =>
            import("@mermaid-js/diagram-gantt").then((m) => m.gantt),
        },
        {
          id: "pie",
          loader: () => import("@mermaid-js/diagram-pie").then((m) => m.pie),
        },
        {
          id: "mindmap",
          loader: () =>
            import("@mermaid-js/diagram-mindmap").then((m) => m.mindmap),
        },
        {
          id: "gitGraph",
          loader: () =>
            import("@mermaid-js/diagram-gitgraph").then((m) => m.gitGraph),
        },
        {
          id: "timeline",
          loader: () =>
            import("@mermaid-js/diagram-timeline").then((m) => m.timeline),
        },
        {
          id: "xychart",
          loader: () =>
            import("@mermaid-js/diagram-xychart").then((m) => m.xychart),
        },
      ]);
      return instance;
    })().catch((err) => {
      mermaidPromise = null;
      throw err;
    });
  }
  return mermaidPromise;
}

function classifyError(err: unknown): MermaidRenderFailure {
  const rec = err && typeof err === "object" ? (err as Record<string, unknown>) : null;
  const code = typeof rec?.code === "string" ? rec.code : "";
  const rawMessage =
    err instanceof Error
      ? err.message
      : typeof rec?.message === "string"
        ? rec.message
        : String(err ?? "");
  const firstLine = rawMessage.split(/\r?\n/)[0]?.trim() ?? "";

  if (code === "UNSUPPORTED_DIAGRAM") {
    const match = /Diagram type "([^"]+)"/i.exec(rawMessage);
    return {
      ok: false,
      kind: "unsupported",
      diagramType: match?.[1],
      message: firstLine,
    };
  }
  if (code === "LIMIT") {
    return { ok: false, kind: "limit", message: firstLine };
  }
  if (code === "SYNTAX" || code === "UNKNOWN_DIAGRAM" || code === "SEMANTIC") {
    return { ok: false, kind: "syntax", message: firstLine };
  }
  return { ok: false, kind: "unknown", message: firstLine };
}

export async function renderMermaid(
  code: string,
  theme: MermaidThemeInput,
): Promise<MermaidRenderResult> {
  const trimmed = code.trim();
  if (!trimmed) {
    return { ok: false, kind: "syntax", message: "Empty diagram" };
  }

  const key = mermaidCacheKey(trimmed, theme);
  const cached = renderCache.get(key);
  if (cached) {
    renderCache.delete(key);
    renderCache.set(key, cached);
    return cached;
  }

  const pending = inflightRenders.get(key);
  if (pending) return pending;

  const task = (async (): Promise<MermaidRenderResult> => {
    try {
      const mermaid = await getMermaid();
      const res = await mermaid.render(CACHE_ID_PREFIX, trimmed, {
        config: buildRenderConfig(theme),
      });
      const entry: MermaidRenderSuccess = {
        ok: true,
        svg: res.svg,
        width: res.width,
        height: res.height,
        diagramType: res.diagramType,
      };
      renderCache.set(key, entry);
      if (renderCache.size > MAX_CACHE_ENTRIES) {
        const oldest = renderCache.keys().next().value;
        if (oldest !== undefined) renderCache.delete(oldest);
      }
      return entry;
    } catch (err) {
      return classifyError(err);
    } finally {
      inflightRenders.delete(key);
    }
  })();

  inflightRenders.set(key, task);
  return task;
}
