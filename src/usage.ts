import type { Agent } from "./chat";
import { en, type Strings } from "./locales/en";

export type UsageBucket = {
  id: string;
  window: string;
  label: string;
  remainingPercent: number;
  resetsAt?: number;
  description?: string;
};

export type UsageGroup = {
  name: string;
  buckets: UsageBucket[];
};

export type UsageSnapshot = {
  agent: Agent;
  fetchedAt: number;
  planType?: string;
  groups: UsageGroup[];
};

export type ContextBreakdown = {
  input?: number;
  cachedInput?: number;
  cacheWrite?: number;
  output?: number;
  reasoning?: number;
};

export type ContextUsage = {
  usedTokens: number;
  windowTokens?: number;
  breakdown?: ContextBreakdown;
  compacted?: boolean;
  updatedAt: number;
};

export function formatTokens(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0";
  if (n >= 1_000_000) {
    const m = n / 1_000_000;
    return `${m >= 10 || Number.isInteger(m) ? Math.round(m) : m.toFixed(1).replace(/\.0$/, "")}M`;
  }
  if (n >= 1_000) {
    const k = n / 1_000;
    return `${k >= 100 ? Math.round(k) : k.toFixed(1).replace(/\.0$/, "")}K`;
  }
  return String(Math.round(n));
}

export function contextPercent(usage?: ContextUsage): number | undefined {
  if (!usage?.windowTokens || usage.windowTokens <= 0) return undefined;
  return Math.max(0, Math.min(100, Math.round((usage.usedTokens / usage.windowTokens) * 100)));
}

export function formatResetIn(
  resetsAtSecs?: number,
  nowMs = Date.now(),
  strings: Strings = en,
): string | undefined {
  if (!resetsAtSecs || !Number.isFinite(resetsAtSecs)) return undefined;
  const diffSecs = Math.floor(resetsAtSecs - nowMs / 1000);
  if (diffSecs <= 0) return strings.usage.resetsSoon;
  const mins = Math.ceil(diffSecs / 60);
  if (mins < 60) return strings.usage.resetsInMins(mins);
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  if (hours < 24) {
    return strings.usage.resetsInHours(hours, remMins);
  }
  const days = Math.floor(hours / 24);
  const remHours = hours % 24;
  return strings.usage.resetsInDays(days, remHours);
}

export type MeterTone = "ok" | "warn" | "danger";

export function toneForUsed(percent: number): MeterTone {
  if (percent >= 85) return "danger";
  if (percent >= 65) return "warn";
  return "ok";
}

export function toneForRemaining(percent: number): MeterTone {
  if (percent <= 15) return "danger";
  if (percent <= 35) return "warn";
  return "ok";
}
