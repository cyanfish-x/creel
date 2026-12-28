import { invoke, isTauri } from "@tauri-apps/api/core";
import { formatTokens } from "./usage";

export type StatsPeriod = "today" | "7d" | "30d" | "all";
export type StatsSourceFilter = "all" | "codex" | "agy" | "agy_cli" | "agy_app" | "zcode_desktop";
export type StatsSourceId = "codex" | "agy_cli" | "agy_app" | "zcode_desktop";

export type TokenStatsProgress = {
  scanned: number;
  total: number;
};

export type TokenStatsSummary = {
  totalTokens: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  calls: number;
  cacheHitRate: number;
  estimatedCostUsd: number;
  pricedCalls: number;
  unpricedCalls: number;
};

export type TokenSeriesPoint = {
  key: string;
  label: string;
  totalTokens: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  outputTokens: number;
  calls: number;
  costUsd: number;
};

export type TokenHeatmapCell = {
  date: string;
  weekday: number; // 0 = Mon .. 6 = Sun
  totalTokens: number;
  calls: number;
  costUsd: number;
  level: 0 | 1 | 2 | 3 | 4;
};

export type TokenSourceRow = {
  id: string;
  totalTokens: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  calls: number;
  cacheHitRate: number;
  costUsd: number;
  priced?: boolean;
};

export type TokenModelRow = {
  model: string;
  totalTokens: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  calls: number;
  cacheHitRate: number;
  costUsd: number;
  priced: boolean;
};

export type TokenProjectRow = {
  key: string;
  name: string;
  path: string;
  totalTokens: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  outputTokens: number;
  calls: number;
  cacheHitRate: number;
  costUsd: number;
  priced?: boolean;
};

export type TokenStatsSnapshot = {
  period: StatsPeriod;
  sourceFilter: StatsSourceFilter;
  scanning: boolean;
  progress: TokenStatsProgress;
  updatedAt: number;
  fileCount: number;
  summary: TokenStatsSummary;
  series: TokenSeriesPoint[];
  heatmap: TokenHeatmapCell[];
  bySource: TokenSourceRow[];
  byModel: TokenModelRow[];
  byProject: TokenProjectRow[];
};

export type TokenStatsUpdatedEvent = {
  scanning: boolean;
  hasNew?: boolean;
  progress: TokenStatsProgress;
};

export async function getTokenStats(params: {
  period: StatsPeriod;
  sourceFilter: StatsSourceFilter;
  refresh?: boolean;
}): Promise<TokenStatsSnapshot | null> {
  if (!isTauri()) return null;
  const utcOffsetMins = -new Date().getTimezoneOffset();
  return invoke<TokenStatsSnapshot>("get_token_stats", {
    period: params.period,
    sourceFilter: params.sourceFilter,
    utcOffsetMins,
    refresh: params.refresh ?? false,
  });
}

export function formatUsd(usd: number): string {
  if (!Number.isFinite(usd) || usd <= 0) return "$0.00";
  if (usd < 0.01) return `$${usd.toFixed(4)}`;
  if (usd < 100) return `$${usd.toFixed(2)}`;
  if (usd < 1000) return `$${usd.toFixed(1)}`;
  return `$${Math.round(usd).toLocaleString("en-US")}`;
}

export function formatPercent(rate: number): string {
  if (!Number.isFinite(rate) || rate <= 0) return "0%";
  const pct = Math.min(100, Math.max(0, rate * 100));
  if (pct >= 10) return `${Math.round(pct)}%`;
  return `${pct.toFixed(1).replace(/\.0$/, "")}%`;
}

export function formatCount(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0";
  return Math.round(n).toLocaleString("en-US");
}

export function formatTokensFull(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0";
  if (n >= 1_000_000_000) {
    const b = n / 1_000_000_000;
    return `${b >= 10 ? b.toFixed(1) : b.toFixed(2)}B`;
  }
  return formatTokens(n);
}

export type HeatmapWeekColumn = {
  cells: (TokenHeatmapCell | null)[]; // length 7 (Mon..Sun)
  monthLabel?: string;
};

export function buildHeatmapWeeks(cells: TokenHeatmapCell[]): HeatmapWeekColumn[] {
  if (cells.length === 0) return [];
  const weeks: HeatmapWeekColumn[] = [];
  let current: (TokenHeatmapCell | null)[] = Array(7).fill(null);
  let prevWd = -1;

  for (const cell of cells) {
    const wd = Math.max(0, Math.min(6, cell.weekday));
    if (wd <= prevWd && current.some((c) => c !== null)) {
      weeks.push({ cells: current });
      current = Array(7).fill(null);
    }
    current[wd] = cell;
    prevWd = wd;
  }
  if (current.some((c) => c !== null)) {
    weeks.push({ cells: current });
  }

  let prevMonth = "";
  for (let i = 0; i < weeks.length; i++) {
    const firstValid = weeks[i].cells.find((c) => c !== null);
    if (!firstValid) continue;
    const month = firstValid.date.slice(0, 7); // YYYY-MM
    if (month !== prevMonth) {
      // 紧贴上一列月标时顺延到下一周再打标，避免吞掉新月份标签
      if (i === 0 || !weeks[i - 1].monthLabel) {
        const mNum = Number(month.slice(5, 7));
        weeks[i].monthLabel = `${mNum}`;
        prevMonth = month;
      }
    }
  }
  return weeks;
}
