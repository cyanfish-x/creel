import { useCallback, useEffect, useRef, useState } from "react";
import type { Agent } from "../chat";
import {
  applyCliEnvUpdates,
  cancelCliInstall,
  cancelCliLogin,
  cancelCliUpdate,
  checkCliEnv,
  checkCliUpdates,
  createVersionChecks,
  canStartUpdate,
  clearCliExecutable,
  getProxyConfig,
  initialCliEnvMap,
  listenCliInstallState,
  listenCliLoginState,
  listenCliUpdateState,
  pickCliExecutable,
  reduceInstallEvent,
  reduceLoginEvent,
  reduceUpdateEvent,
  setProxyConfig,
  shouldRefreshEnvOnError,
  startCliInstall,
  startCliLogin,
  startCliUpdate,
  type CliEnvMap,
  type CliEnvStatus,
  type CliInstallState,
  type CliLatestVersionMap,
  type CliLoginState,
  type CliUpdateState,
  type ProxyConfigState,
  type ProxyMode,
} from "../cliEnv";
import { formatError } from "../errors";
import type { Strings } from "../locales/en";

export function useCliEnv({
  native,
  stringsRef,
  onAgentReady,
}: {
  native: boolean;
  stringsRef: React.MutableRefObject<Strings>;
  onAgentReady: (agent: Agent) => void;
}) {
  const [cliEnv, setCliEnv] = useState<CliEnvMap>(initialCliEnvMap);
  const [cliLatestVersions, setCliLatestVersions] =
    useState<CliLatestVersionMap>({});
  const [cliChecking, setCliChecking] = useState(false);
  const [cliLogin, setCliLogin] = useState<
    Partial<Record<Agent, CliLoginState>>
  >({});
  const [cliUpdate, setCliUpdate] = useState<
    Partial<Record<Agent, CliUpdateState>>
  >({});
  const [cliInstall, setCliInstall] = useState<
    Partial<Record<Agent, CliInstallState>>
  >({});
  const [proxyConfig, setProxyConfigState] = useState<ProxyConfigState | null>(
    null,
  );
  const [proxyError, setProxyError] = useState("");
  const [cliError, setCliError] = useState("");
  const cliCheckSeq = useRef(0);
  const checkingCount = useRef(0);
  const cliEnvRef = useRef(cliEnv);
  const revisions = useRef(new Map<Agent, number>());
  const onAgentReadyRef = useRef(onAgentReady);
  onAgentReadyRef.current = onAgentReady;

  const [checkVersions] = useState(() => createVersionChecks(checkCliUpdates, setCliLatestVersions));
  const refreshCliUpdates = useCallback((force = false) => {
    if (native) return checkVersions(cliEnvRef.current, force);
  }, [native, checkVersions]);

  useEffect(() => {
    if (!native) return;
    const interval = 6 * 60 * 60 * 1000;
    let last = Date.now();
    const refresh = () => {
      last = Date.now();
      void refreshCliUpdates(true);
    };
    const resume = () => {
      if (Date.now() - last >= interval) refresh();
    };
    const timer = window.setInterval(resume, 60_000);
    window.addEventListener("focus", resume);
    window.addEventListener("online", refresh);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", resume);
      window.removeEventListener("online", refresh);
    };
  }, [native, refreshCliUpdates]);

  const applyEnvironment = useCallback((results: CliEnvStatus[], force = false) => {
    if (!results.length) return;
    for (const { agent } of results) revisions.current.set(agent, ++cliCheckSeq.current);
    cliEnvRef.current = applyCliEnvUpdates(cliEnvRef.current, results);
    setCliEnv(cliEnvRef.current);
    void refreshCliUpdates(force);
  }, [refreshCliUpdates]);

  const applyRecheck = useCallback((results: CliEnvStatus[], force = false) => {
    applyEnvironment(results, force);
    for (const { agent, path, version } of results) {
      if (path && version) {
        setCliInstall((prev) => prev[agent]?.phase === "failed"
          ? reduceInstallEvent(prev, { agent, phase: "cancelled" }) : prev);
      }
      setCliUpdate((prev) => prev[agent]?.phase === "failed"
        ? reduceUpdateEvent(prev, { agent, phase: "cancelled" }) : prev);
    }
  }, [applyEnvironment]);

  const refreshCliEnv = useCallback(
    async (target?: Agent, forceUpdates = false) => {
      if (!native) return;
      const seq = ++cliCheckSeq.current;
      setCliChecking(true);
      for (const id of target ? [target] : Object.keys(cliEnvRef.current)) {
        revisions.current.set(id, seq);
      }
      checkingCount.current++;
      try {
        const results = await checkCliEnv(target);
        applyRecheck(results.filter(r => (revisions.current.get(r.agent) ?? seq) === seq), forceUpdates);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      } finally {
        if (--checkingCount.current === 0) setCliChecking(false);
      }
    },
    [native, stringsRef, applyRecheck],
  );

  const handlePickCli = useCallback(
    async (target: Agent) => {
      setCliError("");
      try {
        const current = cliEnvRef.current[target];
        const currentPath =
          current && current.status !== "checking" ? current.path : undefined;
        const updated = await pickCliExecutable(
          target,
          stringsRef.current,
          currentPath,
        );
        if (!updated) return;
        applyRecheck([updated]);
        if (updated.status === "ready") onAgentReadyRef.current(target);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      }
    },
    [stringsRef, applyRecheck],
  );

  const handleClearCli = useCallback(
    async (target: Agent) => {
      setCliError("");
      try {
        const updated = await clearCliExecutable(target);
        applyRecheck([updated]);
        if (updated.status === "ready") onAgentReadyRef.current(target);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      }
    },
    [stringsRef, applyRecheck],
  );

  const handleStartCliLogin = useCallback(
    async (target: Agent) => {
      setCliError("");
      try {
        const res = await startCliLogin(target);
        if (res.started) {
          setCliLogin((prev) => ({
            ...prev,
            [target]: { phase: "running" },
          }));
        }
      } catch (err) {
        const msg = formatError(err, stringsRef.current.errors);
        setCliError(msg);
        if (shouldRefreshEnvOnError(err)) void refreshCliEnv(target);
      }
    },
    [refreshCliEnv, stringsRef],
  );

  const handleCancelCliLogin = useCallback(
    async (target: Agent) => {
      try {
        await cancelCliLogin(target);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      }
    },
    [stringsRef],
  );

  const handleStartCliUpdate = useCallback(
    async (target: Agent) => {
      setCliError("");
      try {
        const env = cliEnv[target];
        if (!env || env.status === "checking") return;
        // running 和终态都来自同一事件流，避免迟到的 IPC 回执覆盖进度。
        const latest = cliLatestVersions[target];
        if (!canStartUpdate(env, latest)) return;
        await startCliUpdate(target, env.path, latest?.latestVersion || undefined);
      } catch (err) {
        if (err === "cli_task_busy") return;
        const message = err === "agent_busy"
          ? stringsRef.current.cli.busyUpdate
          : formatError(err, stringsRef.current.errors);
        setCliUpdate((prev) => ({
          ...prev,
          [target]: { phase: "failed", messageCode: "update_failed", message },
        }));
      }
    },
    [cliEnv, cliLatestVersions, stringsRef],
  );

  const handleCancelCliUpdate = useCallback(
    async (target: Agent) => {
      try {
        await cancelCliUpdate(target);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      }
    },
    [stringsRef],
  );

  const handleStartCliInstall = useCallback(
    async (target: Agent) => {
      setCliError("");
      try {
        const res = await startCliInstall(target);
        if (res.started) {
          setCliInstall((prev) => ({
            ...prev,
            [target]: { phase: "running", startedAt: Date.now(), lines: [] },
          }));
        }
      } catch (err) {
        const message = formatError(err, stringsRef.current.errors);
        setCliInstall((prev) => ({
          ...prev,
          [target]: {
            phase: "failed",
            messageCode: "install_failed",
            message,
          },
        }));
      }
    },
    [stringsRef],
  );

  const handleCancelCliInstall = useCallback(
    async (target: Agent) => {
      try {
        await cancelCliInstall(target);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      }
    },
    [stringsRef],
  );

  const refreshProxyConfig = useCallback(async () => {
    if (!native) return;
    try {
      const cfg = await getProxyConfig();
      setProxyConfigState(cfg);
      setProxyError("");
    } catch (err) {
      setProxyError(formatError(err, stringsRef.current.errors));
    }
  }, [native, stringsRef]);

  const handleSaveProxyConfig = useCallback(
    async (mode: ProxyMode, url?: string): Promise<boolean> => {
      if (!native) return false;
      setProxyError("");
      try {
        const saved = await setProxyConfig(mode, url);
        setProxyConfigState(saved);
        return true;
      } catch (err) {
        setProxyError(formatError(err, stringsRef.current.errors));
        return false;
      }
    },
    [native, stringsRef],
  );

  useEffect(() => {
    if (!native) return;
    let alive = true;
    const applyCommon = (event: {
      agent: Agent;
      phase: string;
      env?: CliEnvStatus;
    }) => {
      if (event.env) {
        applyEnvironment([event.env]);
      }
      if (event.phase === "completed") {
        onAgentReadyRef.current(event.agent);
      }
    };

    const unlistenLogin = listenCliLoginState((event) => {
      if (!alive) return;
      setCliLogin((prev) => reduceLoginEvent(prev, event));
      applyCommon(event);
    });
    const unlistenUpdate = listenCliUpdateState((event) => {
      if (!alive) return;
      setCliUpdate((prev) => reduceUpdateEvent(prev, event));
      applyCommon(event);
    });
    const unlistenInstall = listenCliInstallState((event) => {
      if (!alive) return;
      setCliInstall((prev) => reduceInstallEvent(prev, event));
      applyCommon(event);
    });

    return () => {
      alive = false;
      void unlistenLogin.then((u) => u());
      void unlistenUpdate.then((u) => u());
      void unlistenInstall.then((u) => u());
    };
  }, [native, applyEnvironment]);

  return {
    cliEnv,
    cliLatestVersions,
    cliChecking,
    cliLogin,
    cliUpdate,
    cliInstall,
    cliError,
    setCliError,
    proxyConfig,
    proxyError,
    refreshCliEnv,
    refreshProxyConfig,
    handlePickCli,
    handleClearCli,
    handleStartCliLogin,
    handleCancelCliLogin,
    handleStartCliUpdate,
    handleCancelCliUpdate,
    handleStartCliInstall,
    handleCancelCliInstall,
    handleSaveProxyConfig,
  };
}
