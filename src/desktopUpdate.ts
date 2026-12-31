import { useSyncExternalStore } from "react";
import { isTauri } from "@tauri-apps/api/core";
import type { Update } from "@tauri-apps/plugin-updater";
import {
  initialUpdateState,
  installUpdateAndRelaunch,
  readCurrentVersion,
  readUpdaterProxy,
  runUpdateCheck,
  type UpdateState,
} from "./updater";

export const STALE_CHECK_MS = 5 * 60 * 1000;

export function createUpdater(
  probe: (proxy?: string) => Promise<Update | null> = runUpdateCheck,
  apply = installUpdateAndRelaunch,
  resolveProxy: () => Promise<string | undefined> = readUpdaterProxy,
  now: () => number = () => Date.now(),
) {
  let state = initialUpdateState();
  let checking: Promise<void> | undefined;
  let installing = false;
  let lastCheckedAt = 0;
  let generation = 0;
  const listeners = new Set<() => void>();
  const publish = (next: Omit<UpdateState, "currentVersion"> & { currentVersion?: string }) => {
    state = { currentVersion: state.currentVersion, ...next };
    listeners.forEach(fn => fn());
  };
  const release = (update: Update | null) => void update?.close().catch(() => {});
  const fail = (err: unknown) => publish({ status: "error", error: err instanceof Error ? err.message : String(err) });
  const runProbe = (proxy?: string) => probe(proxy);

  function check(silent = false) {
    if (installing) return;
    if (!silent) publish({ status: "checking" });
    if (checking) return checking;
    const id = generation;
    checking = (async () => {
      const proxy = await resolveProxy();
      const update = await runProbe(proxy);
      if (id !== generation) return release(update);
      lastCheckedAt = now();
      try {
        if (update) publish({ status: "available", version: update.version, notes: update.body });
        else if (state.status === "checking" || state.status === "available") publish({ status: "up_to_date" });
      } finally {
        release(update);
      }
    })().catch(err => {
      if (id === generation && state.status === "checking") fail(err);
    }).finally(() => {
      if (id === generation) checking = undefined;
    });
    return checking;
  }

  function checkIfStale(maxAgeMs = STALE_CHECK_MS) {
    if (installing || checking) return;
    if (lastCheckedAt > 0 && now() - lastCheckedAt < maxAgeMs) return;
    return check(true);
  }

  async function install() {
    if (installing || state.status !== "available" || !state.version) return;
    const selected = state.version;
    if (checking) {
      await checking;
      if (installing || state.status !== "available" || state.version !== selected) return;
    }
    const id = generation;
    installing = true;
    publish({ status: "checking" });
    let active: Update | null = null;
    try {
      const proxy = await resolveProxy();
      if (id !== generation) return;
      const refreshed = await runProbe(proxy);
      active = refreshed;
      if (id !== generation) return;
      lastCheckedAt = now();
      if (!refreshed) {
        publish({ status: "up_to_date" });
        return;
      }
      if (refreshed.version !== selected) {
        publish({
          status: "available",
          version: refreshed.version,
          notes: refreshed.body,
          versionChanged: true,
        });
        return;
      }
      publish({ status: "downloading", progress: 0 });
      await apply(refreshed, (progress, status) => publish({ status, progress }));
    } catch (err) {
      if (id === generation) fail(err);
    } finally {
      release(active);
      if (id === generation) installing = false;
    }
  }

  return {
    snapshot: () => state,
    subscribe(fn: () => void) {
      listeners.add(fn);
      return () => { listeners.delete(fn); };
    },
    setVersion(currentVersion: string) { publish({ ...state, currentVersion }); },
    check, checkIfStale, install,
    dispose() {
      generation++;
      checking = undefined;
      installing = false;
      lastCheckedAt = 0;
      publish(initialUpdateState());
    },
  };
}

const updater = createUpdater();
export function isPackagedDesktop() {
  return isTauri() && (location.protocol === "tauri:" || location.hostname === "tauri.localhost");
}

export function useAvailableVersion() {
  return useSyncExternalStore(updater.subscribe, availableVersion, availableVersion);
}

function availableVersion() {
  const state = updater.snapshot();
  return state.status === "available" ? state.version : undefined;
}

const checkUpdates = () => updater.check();
const refreshUpdates = () => updater.checkIfStale();

export function useDesktopUpdate() {
  const state = useSyncExternalStore(updater.subscribe, updater.snapshot, updater.snapshot);
  return {
    state,
    check: checkUpdates,
    refresh: refreshUpdates,
    install: updater.install,
  };
}

export function startUpdateChecks() {
  if (!isTauri()) return;
  void readCurrentVersion().then(updater.setVersion);
  const stop = isPackagedDesktop() ? scheduleChecks(() => void updater.checkIfStale()) : undefined;
  return () => {
    stop?.();
    updater.dispose();
  };
}

export function scheduleChecks(run: () => void, timers = window) {
  let repeat: number | undefined;
  const first = timers.setTimeout(() => {
    run();
    repeat = timers.setInterval(run, 6 * 60 * 60 * 1000);
  }, 10_000);
  return () => {
    timers.clearTimeout(first);
    timers.clearInterval(repeat);
  };
}
