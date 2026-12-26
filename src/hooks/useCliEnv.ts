import { useCallback, useEffect, useRef, useState } from "react";
import type { Agent } from "../chat";
import {
  applyCliEnvUpdates,
  cancelCliInstall,
  cancelCliLogin,
  cancelCliUpdate,
  checkCliEnv,
  checkCliUpdates,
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
  const onAgentReadyRef = useRef(onAgentReady);
  onAgentReadyRef.current = onAgentReady;

  const refreshCliUpdates = useCallback(
    async (force = false) => {
      if (!native) return;
      try {
        const latest = await checkCliUpdates(force);
        if (latest && Object.keys(latest).length > 0) {
          setCliLatestVersions((prev) => ({ ...prev, ...latest }));
        }
      } catch {
        // 远程版本探测失败静默降级，不影响本地 CLI 可用性。
      }
    },
    [native],
  );

  const refreshCliEnv = useCallback(
    async (target?: Agent, forceUpdates = false) => {
      if (!native) return;
      const seq = ++cliCheckSeq.current;
      setCliChecking(true);
      void refreshCliUpdates(forceUpdates);
      try {
        const results = await checkCliEnv(target);
        setCliEnv((prev) => applyCliEnvUpdates(prev, results));
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      } finally {
        if (cliCheckSeq.current === seq) setCliChecking(false);
      }
    },
    [native, refreshCliUpdates, stringsRef],
  );

  const handlePickCli = useCallback(
    async (target: Agent) => {
      setCliError("");
      try {
        const updated = await pickCliExecutable(target, stringsRef.current);
        if (!updated) return;
        setCliEnv((prev) => applyCliEnvUpdates(prev, [updated]));
        if (updated.status === "ready") onAgentReadyRef.current(target);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      }
    },
    [stringsRef],
  );

  const handleClearCli = useCallback(
    async (target: Agent) => {
      setCliError("");
      try {
        const updated = await clearCliExecutable(target);
        setCliEnv((prev) => applyCliEnvUpdates(prev, [updated]));
        if (updated.status === "ready") onAgentReadyRef.current(target);
      } catch (err) {
        setCliError(formatError(err, stringsRef.current.errors));
      }
    },
    [stringsRef],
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
        const res = await startCliUpdate(target);
        if (res.started) {
          setCliUpdate((prev) => ({
            ...prev,
            [target]: { phase: "running", startedAt: Date.now(), lines: [] },
          }));
        }
      } catch (err) {
        const message = formatError(err, stringsRef.current.errors);
        setCliUpdate((prev) => ({
          ...prev,
          [target]: { phase: "failed", messageCode: "update_failed", message },
        }));
      }
    },
    [stringsRef],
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
