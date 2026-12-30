export type FetchReason = "mount" | "focus" | "visible" | "interval" | "online";
export type FetchResult = { fetched?: boolean; skipped?: boolean } | void;
export type FetchOutcome = "fetched" | "skipped" | "throttled" | "error";
export type FetchSnapshot = {
  lastCheckedAt: number | null;
  lastError: string | null;
  failures: number;
};

export const PERIODIC_INTERVAL_MS = 180_000;
export const FOCUS_COOLDOWN_MS = 30_000;
export const FAILURE_BACKOFF_MS = [30_000, 120_000, 300_000] as const;

type Entry = {
  lastSuccess?: number;
  lastFailure?: number;
  lastCheckedAt: number | null;
  lastError: string | null;
  failures: number;
  generation: number;
  pending?: Promise<FetchOutcome>;
};

const entries = new Map<string, Entry>();
const repoAllSync = new Map<string, { now: number; wallNow: number }>();

function keyOf(root: string, scope: string): string {
  return `${root}\0${scope}`;
}

function getEntry(root: string, scope: string): Entry {
  const key = keyOf(root, scope);
  let entry = entries.get(key);
  if (!entry) {
    entry = {
      lastCheckedAt: null,
      lastError: null,
      failures: 0,
      generation: 0,
    };
    entries.set(key, entry);
  }
  return entry;
}

export function upstreamRemoteName(upstream: string): string {
  const trimmed = upstream.trim();
  const slash = trimmed.indexOf("/");
  return slash > 0 ? trimmed.slice(0, slash) : trimmed;
}

function shortErrorMessage(err: unknown): string {
  const raw = err instanceof Error ? err.message : typeof err === "string" ? err : String(err ?? "");
  const cleaned = raw.replace(/^\[CREEL_ERR:[A-Z0-9_]+\]\s*/, "").replace(/\s+/g, " ").trim();
  if (!cleaned) return "Fetch failed";
  return cleaned.length > 140 ? `${cleaned.slice(0, 139)}…` : cleaned;
}

function effectiveLastSuccess(root: string, entry: Entry): number | undefined {
  const all = repoAllSync.get(root)?.now;
  if (entry.lastSuccess === undefined) return all;
  if (all === undefined) return entry.lastSuccess;
  return Math.max(entry.lastSuccess, all);
}

function isCoolingDown(root: string, entry: Entry, reason: FetchReason, now: number): boolean {
  if (entry.failures > 0 && entry.lastFailure !== undefined) {
    if (reason === "online") return false;
    const backoff = FAILURE_BACKOFF_MS[Math.min(entry.failures - 1, FAILURE_BACKOFF_MS.length - 1)];
    return now - entry.lastFailure < backoff;
  }
  const lastSuccess = effectiveLastSuccess(root, entry);
  if (lastSuccess === undefined) return false;
  const cooldown = reason === "interval" ? PERIODIC_INTERVAL_MS : FOCUS_COOLDOWN_MS;
  return now - lastSuccess < cooldown;
}

export function getFetchSnapshot(root: string, scope: string): FetchSnapshot {
  const entry = entries.get(keyOf(root, scope));
  const allWall = repoAllSync.get(root)?.wallNow ?? null;
  if (!entry) {
    return { lastCheckedAt: allWall, lastError: null, failures: 0 };
  }
  const lastCheckedAt =
    entry.lastCheckedAt === null
      ? allWall
      : allWall === null
        ? entry.lastCheckedAt
        : Math.max(entry.lastCheckedAt, allWall);
  return {
    lastCheckedAt,
    lastError: entry.lastError,
    failures: entry.failures,
  };
}

export function resetFetchBackoff(root?: string): void {
  for (const [key, entry] of entries) {
    if (root && !key.startsWith(`${root}\0`)) continue;
    entry.lastFailure = undefined;
    entry.failures = 0;
  }
}

export function recordRemoteSync(
  root: string,
  scope: string | "*",
  now = performance.now(),
  wallNow = Date.now(),
): void {
  const targets =
    scope === "*"
      ? [...entries.entries()].filter(([k]) => k.startsWith(`${root}\0`)).map(([, e]) => e)
      : [getEntry(root, scope)];
  if (scope === "*") {
    repoAllSync.set(root, { now, wallNow });
    if (!targets.length) targets.push(getEntry(root, "*"));
  }
  for (const entry of targets) {
    entry.generation += 1;
    entry.lastSuccess = now;
    entry.lastFailure = undefined;
    entry.lastCheckedAt = wallNow;
    entry.lastError = null;
    entry.failures = 0;
  }
}

export async function fetchIfDue(
  root: string,
  scope: string,
  reason: FetchReason,
  run: () => Promise<FetchResult>,
  now?: number,
  wallNow?: number,
): Promise<FetchOutcome> {
  const checkNow = now ?? performance.now();
  const entry = getEntry(root, scope);
  if (entry.pending) {
    return reason === "interval" ? "skipped" : entry.pending;
  }
  if (isCoolingDown(root, entry, reason, checkNow)) {
    return "throttled";
  }
  const gen = ++entry.generation;
  const task = Promise.resolve()
    .then(run)
    .then<FetchOutcome>((res) => {
      if (res && typeof res === "object" && res.skipped) {
        return "skipped";
      }
      if (entry.generation === gen) {
        entry.lastSuccess = now ?? performance.now();
        entry.lastFailure = undefined;
        entry.lastCheckedAt = wallNow ?? Date.now();
        entry.lastError = null;
        entry.failures = 0;
      }
      return "fetched";
    })
    .catch<FetchOutcome>((err) => {
      if (entry.generation === gen) {
        entry.lastFailure = now ?? performance.now();
        entry.lastCheckedAt = wallNow ?? Date.now();
        entry.lastError = shortErrorMessage(err);
        entry.failures += 1;
      }
      return "error";
    })
    .finally(() => {
      if (entry.pending === task) entry.pending = undefined;
    });
  entry.pending = task;
  return task;
}

export async function manualFetch(
  root: string,
  scope: string | "*",
  run: () => Promise<void>,
  now?: number,
  wallNow?: number,
): Promise<void> {
  // 不等待挂起的后台 autoFetch；后端会主动取消同仓库的后台 fetch。
  if (scope === "*") {
    for (const [key, entry] of entries) {
      if (key.startsWith(`${root}\0`)) entry.generation += 1;
    }
  }
  const target = getEntry(root, scope);
  const gen = ++target.generation;
  try {
    await run();
    recordRemoteSync(root, scope, now ?? performance.now(), wallNow ?? Date.now());
  } catch (err) {
    if (target.generation === gen) {
      target.lastFailure = now ?? performance.now();
      target.lastCheckedAt = wallNow ?? Date.now();
      target.lastError = shortErrorMessage(err);
      target.failures += 1;
    }
    throw err;
  }
}

export function clearFetchCache(): void {
  entries.clear();
  repoAllSync.clear();
}
