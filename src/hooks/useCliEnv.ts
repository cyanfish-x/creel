import { useCallback, useEffect, useRef, useState } from "react";
import type { Agent } from "../chat";
import {
  applyCliEnvUpdates,
  cancelCliInstall,
  cancelCliLogin,
  cancelCliUpdate,
  checkCliEnv,
  checkCliUpdates,
  mergeCliChecks,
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
  const cliEnvRef = useRef(cliEnv);
  cliEnvRef.current = cliEnv;
  const onAgentReadyRef = useRef(onAgentReady);
  onAgentReadyRef.current = onAgentReady;

  const pendingCheck = useRef<Promise<void> | null>(null);
  const refreshCliUpdates = useCallback((force = false) => {
    if (!native || pendingCheck.current) return pendingCheck.current;
    pendingCheck.current = checkCliUpdates(force)
      .catch(() => ({}))
      .then((result) => setCliLatestVersions((prev) => mergeCliChecks(prev, result)))
      .finally(() => { pendingCheck.current = null; });
    return pendingCheck.current;
  }, [native]);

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

  const npmEnabled = cliEnv.codex?.status !== "checking" && cliEnv.codex?.canUpdate;
  useEffect(() => {
    if (!npmEnabled) return;
    // 切换路径时，旧渠道的检查可能尚未结束。
    let active = true;
    void Promise.resolve(pendingCheck.current).then(() => {
      if (active) void refreshCliUpdates();
    });
    return () => { active = false; };
  }, [npmEnabled, refreshCliUpdates]);

  const applyRecheck = useCallback((results: CliEnvStatus[]) => {
    setCliEnv((prev) => applyCliEnvUpdates(prev, results));
    for (const { agent, path, version } of results) {
      if (path && version) {
        setCliInstall((prev) => prev[agent]?.phase === "failed"
          ? reduceInstallEvent(prev, { agent, phase: "cancelled" }) : prev);
      }
      setCliUpdate((prev) => prev[agent]?.phase === "failed"
        ? reduceUpdateEvent(prev, { agent, phase: "cancelled" }) : prev);
    }
  }, []);

  const refreshCliEnv = useCallback(
    async (target?: Agent, forceUpdates = false) => {
      if (!native) return;
      const seq = ++cliCheckSeq.current;
      setCliChecking(true);
      void refreshCliUpdates(forceUpdates);
      try {
        const results = await checkCliEnv(target);
        applyRecheck(results);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      } finally {
        if (cliCheckSeq.current === seq) setCliChecking(false);
      }
    },
    [native, refreshCliUpdates, stringsRef, applyRecheck],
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
        await startCliUpdate(target, env.path, cliLatestVersions[target]?.latestVersion || undefined);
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
        setCliEnv((prev) => applyCliEnvUpdates(prev, [event.env!]));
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
  }, [native]);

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
