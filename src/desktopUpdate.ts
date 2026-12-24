import { useSyncExternalStore } from "react";
import { isTauri } from "@tauri-apps/api/core";
import type { Update } from "@tauri-apps/plugin-updater";
import { checkForUpdate, initialUpdateState, installUpdateAndRelaunch, readCurrentVersion, type UpdateState } from "./updater";

export function createUpdater(probe = checkForUpdate, apply = installUpdateAndRelaunch) {
  let state = initialUpdateState();
  let pending: Update | null = null;
  let checking: Promise<void> | undefined;
  let installing = false;
  let generation = 0;
  const listeners = new Set<() => void>();
  const publish = (next: Omit<UpdateState, "currentVersion"> & { currentVersion?: string }) => {
    state = { currentVersion: state.currentVersion, ...next };
    listeners.forEach(fn => fn());
  };
  const release = (update: Update | null) => void update?.close().catch(() => {});
  const fail = (err: unknown) => publish({ status: "error", error: err instanceof Error ? err.message : String(err) });

  function check(silent = false) {
    if (installing) return;
    if (!silent) publish({ status: "checking" });
    if (checking) return checking;
    const id = generation;
    checking = probe().then(update => {
      if (id !== generation) return release(update);
      release(pending);
      pending = update;
      if (update) publish({ status: "available", version: update.version, notes: update.body });
      else if (state.status === "checking" || state.status === "available") publish({ status: "up_to_date" });
    }).catch(err => {
      if (id === generation && state.status === "checking") fail(err);
    }).finally(() => {
      if (id === generation) checking = undefined;
    });
    return checking;
  }

  async function install() {
    if (checking) {
      const selected = pending?.version;
      await checking;
      if (pending?.version !== selected) return;
    }
    if (!pending || installing || state.status !== "available") return;
    const update = pending;
    pending = null;
    installing = true;
    publish({ status: "downloading", progress: 0 });
    try {
      await apply(update, (progress, status) => publish({ status, progress }));
    } catch (err) {
      fail(err);
    } finally {
      release(update);
      installing = false;
    }
  }

  return {
    snapshot: () => state,
    subscribe(fn: () => void) {
      listeners.add(fn);
      return () => { listeners.delete(fn); };
    },
    setVersion(currentVersion: string) { publish({ ...state, currentVersion }); },
    check, install,
    dispose() {
      generation++;
      checking = undefined;
      release(pending);
      pending = null;
      publish(initialUpdateState());
    },
  };
}

const updater = createUpdater();
export function useAvailableVersion() {
  return useSyncExternalStore(updater.subscribe, availableVersion, availableVersion);
}

function availableVersion() {
  const state = updater.snapshot();
  return state.status === "available" ? state.version : undefined;
}

export function useDesktopUpdate() {
  const state = useSyncExternalStore(updater.subscribe, updater.snapshot, updater.snapshot);
  return { state, check: () => updater.check(), install: updater.install };
}

export function startUpdateChecks() {
  if (!isTauri()) return;
  void readCurrentVersion().then(updater.setVersion);
  const packaged = location.protocol === "tauri:" || location.hostname === "tauri.localhost";
  const stop = packaged ? scheduleChecks(() => void updater.check(true)) : undefined;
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
