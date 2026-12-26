import { ExternalLink } from "./ExternalLink";
import { useEffect, useRef, useState } from "react";
import { getRegisteredAgents } from "./agents";
import type { Agent } from "./chat";
import { CustomAgentsSection } from "./CustomAgentsSection";
import {
  CLI_AGENTS,
  agentDisplayName,
  compareCliVersions,
  formatAuthSummary,
  formatCliDetail,
  formatInstallMessage,
  formatLoginMessage,
  formatUpdateMessage,
  installAltCommand,
  installCommand,
  loginCommand,
  sourceLabel,
  statusLabel,
  statusTone,
  updateCommand,
  type CliEnvMap,
  type CliInstallState,
  type CliLatestVersionMap,
  type CliLoginState,
  type CliUpdateState,
} from "./cliEnv";
import { useStrings } from "./i18n";
import { Icon } from "./Icon";

function copyText(text: string, onDone: () => void) {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    void navigator.clipboard.writeText(text).then(onDone).catch(() => {});
  }
}

function useElapsedNow(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [active]);
  return now;
}

function formatElapsedLabel(
  startedAt: number | undefined,
  now: number,
  idleLabel: string,
  elapsedLabel: (seconds: number) => string,
): string {
  if (!startedAt) return idleLabel;
  const secs = Math.max(0, Math.floor((now - startedAt) / 1000));
  return secs > 0 ? elapsedLabel(secs) : idleLabel;
}

function CliUpdateLog({
  command,
  state,
  waitingText,
}: {
  command?: string | null;
  state: CliUpdateState;
  waitingText: string;
}) {
  const preRef = useRef<HTMLPreElement>(null);
  const stickToBottomRef = useRef(true);
  const lines = state.lines ?? [];
  const isRunning = state.phase === "running";

  useEffect(() => {
    const el = preRef.current;
    if (el && stickToBottomRef.current) {
      el.scrollTop = el.scrollHeight;
    }
  }, [lines]);

  if (!isRunning && lines.length === 0) return null;

  return (
    <div className="cli-update-log" role="log" aria-live="polite">
      {command && (
        <div className="cli-update-log-cmd">
          <span>&gt; {command}</span>
        </div>
      )}
      <pre
        ref={preRef}
        className="cli-update-log-pre"
        onScroll={(e) => {
          const el = e.currentTarget;
          stickToBottomRef.current =
            el.scrollHeight - el.scrollTop - el.clientHeight < 24;
        }}
      >
        {lines.length > 0 ? (
          lines.join("\n")
        ) : (
          <span className="cli-update-log-empty">{waitingText}</span>
        )}
      </pre>
    </div>
  );
}

export function CliEnvSection({
  open,
  envMap,
  cliLatestVersions = {},
  cliChecking = false,
  cliLogin = {},
  cliUpdate = {},
  cliInstall = {},
  cliError = "",
  onRecheckCli,
  onPickCli,
  onClearCli,
  onStartCliLogin,
  onCancelCliLogin,
  onStartCliUpdate,
  onCancelCliUpdate,
  onStartCliInstall,
  onCancelCliInstall,
  onOpenOnboarding,
}: {
  open: boolean;
  envMap: CliEnvMap;
  cliLatestVersions?: CliLatestVersionMap;
  cliChecking?: boolean;
  cliLogin?: Partial<Record<Agent, CliLoginState>>;
  cliUpdate?: Partial<Record<Agent, CliUpdateState>>;
  cliInstall?: Partial<Record<Agent, CliInstallState>>;
  cliError?: string;
  onRecheckCli?: (agent?: Agent) => void;
  onPickCli?: (agent: Agent) => void;
  onClearCli?: (agent: Agent) => void;
  onStartCliLogin?: (agent: Agent) => void;
  onCancelCliLogin?: (agent: Agent) => void;
  onStartCliUpdate?: (agent: Agent) => void;
  onCancelCliUpdate?: (agent: Agent) => void;
  onStartCliInstall?: (agent: Agent) => void;
  onCancelCliInstall?: (agent: Agent) => void;
  onOpenOnboarding?: () => void;
}) {
  const strings = useStrings();
  const [failedUrl, setFailedUrl] = useState<string>();
  const [copiedKey, setCopiedKey] = useState("");
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (!open) setCopiedKey("");
  }, [open]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const anyTaskRunning = CLI_AGENTS.some(
    (a) =>
      cliUpdate[a]?.phase === "running" || cliInstall[a]?.phase === "running",
  );
  const elapsedNow = useElapsedNow(anyTaskRunning);

  function flashCopied(key: string) {
    setCopiedKey(key);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      setCopiedKey((prev) => (prev === key ? "" : prev));
      copyTimerRef.current = null;
    }, 1600);
  }

  return (
    <div className="settings-section">
      <div className="cli-section-bar">
        <h3>{strings.cli.sectionTitle}</h3>
        <div className="cli-section-actions">
          {onOpenOnboarding && (
            <button type="button" className="cli-btn" onClick={onOpenOnboarding}>
              <span>{strings.cli.onboardingBtn}</span>
            </button>
          )}
          <button
            type="button"
            className={cliChecking ? "cli-btn spinning" : "cli-btn"}
            disabled={cliChecking || !onRecheckCli}
            onClick={() => onRecheckCli?.()}
          >
            <Icon name="refresh" />
            <span>
              {cliChecking ? strings.cli.checking : strings.cli.recheckAll}
            </span>
          </button>
        </div>
      </div>

      {cliError && (
        <div className="cli-inline-alert" role="alert">
          {cliError}
        </div>
      )}

      <div className="cli-card-list">
        {getRegisteredAgents()
          .filter((d) => !d.custom)
          .map((d) => {
          const a = d.id;
          const env = envMap[a] ?? { agent: a, status: "checking" as const };
          const name = agentDisplayName(a);
          const tone = statusTone(env.status);
          const label = statusLabel(env.status, strings);
          const isChecking = env.status === "checking";
          const loginState = cliLogin[a];
          const updateState = cliUpdate[a];
          const installState = cliInstall[a];
          const isLoggingIn = loginState?.phase === "running";
          const isUpdating = updateState?.phase === "running";
          const isInstalling = installState?.phase === "running";
          const check = cliLatestVersions[a];
          const latestVersion = check?.latestVersion;
          const notes = a === "codex" ? "https://github.com/openai/codex/releases"
            : a === "agy" ? "https://antigravity.google/docs/changelog/?tab=cli" : undefined;
          const versionCmp =
            !isChecking && env.version && latestVersion
              ? compareCliVersions(env.version, latestVersion)
              : null;
          const hasUpdate = versionCmp === -1;
          const isUpToDate = versionCmp !== null && versionCmp >= 0;
          const profileLabels =
            d.profiles.length > 1
              ? [...new Set(d.profiles.map((p) =>
                  p.channel === "desktop"
                    ? strings.cli.profileDesktop
                    : strings.cli.profileCli,
                ))]
              : [];
          // 单一真值：以后端探测返回的 canUpdate 为准，updateCommand 仅用于展示命令字符串。
          const canUpdate = !isChecking && Boolean(env.canUpdate) && (a !== "codex" || hasUpdate);
          const updateCmd = a === "codex" && latestVersion && /^\d+\.\d+\.\d+$/.test(latestVersion)
            ? "npm install -g @openai/codex@" + latestVersion
            : updateCommand(a);
          const upgradeHintCmd =
            !canUpdate && hasUpdate ? installAltCommand(a) ?? installCommand(a) : null;
          const isLoginUnsupported =
            !isChecking &&
            env.status === "error" &&
            env.detailCode === "login_unsupported";
          const preferInstallFallback =
            env.status === "not_found" || installState?.phase === "failed";
          const preferUpdateFallback =
            canUpdate &&
            Boolean(updateCmd) &&
            (isLoginUnsupported || updateState?.phase === "failed");
          const installCmd = installCommand(a);
          const altInstallCmd = preferInstallFallback
            ? installAltCommand(a)
            : null;
          const cmd = preferInstallFallback
            ? installCmd
            : preferUpdateFallback
              ? updateCmd!
              : loginCommand(a);
          const isManual = !isChecking && env.source === "manual";
          const showFallbackDetails =
            env.status === "not_found" ||
            env.status === "not_logged_in" ||
            env.status === "error" ||
            loginState?.phase === "failed" ||
            updateState?.phase === "failed" ||
            installState?.phase === "failed";

          return (
            <div key={a} className="cli-card" data-cli-agent={a}>
              <div className="cli-card-head">
                <div className="cli-card-title">
                  <Icon name={a} />
                  <strong>{name}</strong>
                </div>
                <span className={`cli-badge cli-badge-${tone}`}>{label}</span>
              </div>

              <dl className="cli-meta">
                <div className="cli-meta-row">
                  <dt>{strings.cli.versionLabel}</dt>
                  <dd className="cli-version-cell" title={check?.checkedAt ? strings.cli.lastCheck + " " + new Date(check.checkedAt).toLocaleString() : undefined}>
                    <span>
                      {isChecking ? strings.cli.checking : env.version || "—"}
                    </span>
                    {hasUpdate && latestVersion && (
                      <span className="cli-update-pill">
                        {strings.cli.updateAvailableBadge(latestVersion)}
                      </span>
                    )}
                    {isUpToDate && (
                      <span className="cli-up-to-date">
                        <span aria-hidden="true">✓</span>
                        {strings.cli.upToDate}
                      </span>
                    )}
                    {check?.failed && !isChecking && env.version && (
                      <span className="cli-profiles-text">{strings.cli.checkFailed}</span>
                    )}
                    {a === "codex" && !isChecking && env.canUpdate && (
                      <span className="cli-profiles-text">npm</span>
                    )}
                    {notes && (
                      <ExternalLink className="cli-release-link" href={notes} onErrorChange={setFailedUrl}>
                        {strings.cli.releaseNotes} ↗
                      </ExternalLink>
                    )}
                    {notes && failedUrl === notes && <code>{notes}</code>}
                  </dd>
                </div>
                {profileLabels.length > 1 && (
                  <div className="cli-meta-row">
                    <dt>{strings.cli.profilesLabel}</dt>
                    <dd className="cli-profiles-text">
                      {profileLabels.join(" / ")}
                    </dd>
                  </div>
                )}
                <div className="cli-meta-row">
                  <dt>{strings.cli.locationLabel}</dt>
                  <dd className="cli-path-cell">
                    {!isChecking && env.source && (
                      <span
                        className={
                          isManual ? "cli-source-tag manual" : "cli-source-tag"
                        }
                      >
                        {sourceLabel(env.source, strings)}
                      </span>
                    )}
                    <span
                      className="cli-path-text"
                      title={!isChecking ? env.path : undefined}
                    >
                      {isChecking
                        ? strings.cli.checking
                        : env.path || strings.cli.notDetected}
                    </span>
                  </dd>
                </div>
                {!isChecking && formatAuthSummary(env, strings) && (
                  <div className="cli-meta-row">
                    <dt>{strings.cli.authLabel}</dt>
                    <dd>{formatAuthSummary(env, strings)}</dd>
                  </div>
                )}
                {!isChecking && formatCliDetail(env, strings) && (
                  <div className="cli-meta-row">
                    <dt>{strings.cli.detailLabel}</dt>
                    <dd className="cli-detail-text">
                      {formatCliDetail(env, strings)}
                    </dd>
                  </div>
                )}
              </dl>

              {loginState?.phase === "running" && loginState.authUrl && (
                <div className="cli-auth-fallback">
                  <span className="cli-auth-fallback-label">
                    {strings.cli.browserFallback}
                  </span>
                  <span className="cli-auth-url" title={loginState.authUrl}>
                    {loginState.authUrl}
                  </span>
                  <button
                    type="button"
                    className="cli-btn cli-btn-sm"
                    onClick={() =>
                      copyText(loginState.authUrl!, () =>
                        flashCopied(`url:${a}`),
                      )
                    }
                  >
                    <Icon name={copiedKey === `url:${a}` ? "check" : "copy"} />
                    <span>
                      {copiedKey === `url:${a}`
                        ? strings.common.copied
                        : strings.cli.copyLink}
                    </span>
                  </button>
                </div>
              )}

              {loginState?.phase === "failed" &&
                formatLoginMessage(loginState, strings) && (
                  <div className="cli-login-error" role="alert">
                    {formatLoginMessage(loginState, strings)}
                  </div>
                )}

              {installState?.phase === "failed" &&
                formatInstallMessage(installState, strings) && (
                  <div className="cli-login-error" role="alert">
                    {formatInstallMessage(installState, strings)}
                  </div>
                )}

              {installState &&
                (installState.phase === "running" ||
                  installState.phase === "failed") && (
                  <CliUpdateLog
                    command={installCmd}
                    state={installState}
                    waitingText={strings.cli.waitingOutput}
                  />
                )}

              {updateState?.phase === "failed" &&
                formatUpdateMessage(updateState, strings) && (
                  <div className="cli-login-error" role="alert">
                    {formatUpdateMessage(updateState, strings)}
                  </div>
                )}

              {updateState &&
                (updateState.phase === "running" ||
                  updateState.phase === "failed") && (
                  <CliUpdateLog
                    command={updateCmd}
                    state={updateState}
                    waitingText={strings.cli.waitingOutput}
                  />
                )}

              <div className="cli-actions">
                {isInstalling ? (
                  <>
                    <button
                      type="button"
                      className="cli-btn cli-btn-primary"
                      disabled
                    >
                      {formatElapsedLabel(
                        installState?.startedAt,
                        elapsedNow,
                        strings.cli.installing,
                        strings.cli.installingElapsed,
                      )}
                    </button>
                    <button
                      type="button"
                      className="cli-btn"
                      onClick={() => onCancelCliInstall?.(a)}
                    >
                      {strings.common.cancel}
                    </button>
                  </>
                ) : isUpdating ? (
                  <>
                    <button
                      type="button"
                      className="cli-btn cli-btn-primary"
                      disabled
                    >
                      {formatElapsedLabel(
                        updateState?.startedAt,
                        elapsedNow,
                        strings.cli.updating,
                        strings.cli.updatingElapsed,
                      )}
                    </button>
                    <button
                      type="button"
                      className="cli-btn"
                      onClick={() => onCancelCliUpdate?.(a)}
                    >
                      {strings.common.cancel}
                    </button>
                  </>
                ) : isLoggingIn ? (
                  <>
                    <button
                      type="button"
                      className="cli-btn cli-btn-primary"
                      disabled
                    >
                      {strings.cli.waitingBrowser}
                    </button>
                    <button
                      type="button"
                      className="cli-btn"
                      onClick={() => onCancelCliLogin?.(a)}
                    >
                      {strings.common.cancel}
                    </button>
                  </>
                ) : env.status === "not_logged_in" ? (
                  <>
                    <button
                      type="button"
                      className="cli-btn cli-btn-primary"
                      disabled={!onStartCliLogin}
                      onClick={() => onStartCliLogin?.(a)}
                    >
                      {loginState?.phase === "failed"
                        ? strings.cli.retrySignIn
                        : strings.cli.signIn}
                    </button>
                    <button
                      type="button"
                      className="cli-btn"
                      disabled={!onPickCli}
                      onClick={() => onPickCli?.(a)}
                    >
                      {strings.cli.locateFile}
                    </button>
                    {isManual && (
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={!onClearCli}
                        onClick={() => onClearCli?.(a)}
                      >
                        {strings.cli.restoreAuto}
                      </button>
                    )}
                    <button
                      type="button"
                      className="cli-btn"
                      disabled={isChecking || !onRecheckCli}
                      onClick={() => onRecheckCli?.(a)}
                    >
                      {strings.cli.recheck}
                    </button>
                    {canUpdate &&
                      (!isUpToDate || updateState?.phase === "failed") &&
                      onStartCliUpdate && (
                      <button
                        type="button"
                        className={
                          hasUpdate ? "cli-btn cli-btn-primary" : "cli-btn"
                        }
                        disabled={isChecking}
                        onClick={() => onStartCliUpdate(a)}
                      >
                        {updateState?.phase === "failed"
                          ? strings.cli.retryUpdate
                          : hasUpdate && latestVersion
                            ? strings.cli.updateToVersion(latestVersion)
                            : strings.cli.update}
                      </button>
                    )}
                  </>
                ) : env.status === "not_found" ||
                  env.status === "invalid_path" ? (
                  <>
                    {env.status === "not_found" && onStartCliInstall && (
                      <button
                        type="button"
                        className="cli-btn cli-btn-primary"
                        onClick={() => onStartCliInstall(a)}
                      >
                        {installState?.phase === "failed"
                          ? strings.cli.retryInstall
                          : strings.cli.install}
                      </button>
                    )}
                    <button
                      type="button"
                      className={
                        env.status === "not_found" && onStartCliInstall
                          ? "cli-btn"
                          : "cli-btn cli-btn-primary"
                      }
                      disabled={!onPickCli}
                      onClick={() => onPickCli?.(a)}
                    >
                      {strings.cli.locateExe}
                    </button>
                    {isManual && (
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={!onClearCli}
                        onClick={() => onClearCli?.(a)}
                      >
                        {strings.cli.restoreAuto}
                      </button>
                    )}
                    <button
                      type="button"
                      className="cli-btn"
                      disabled={isChecking || !onRecheckCli}
                      onClick={() => onRecheckCli?.(a)}
                    >
                      {strings.cli.recheck}
                    </button>
                  </>
                ) : (
                  <>
                    {canUpdate && isLoginUnsupported && (
                      <button
                        type="button"
                        className="cli-btn cli-btn-primary"
                        disabled={!onStartCliUpdate}
                        onClick={() => onStartCliUpdate?.(a)}
                      >
                        {updateState?.phase === "failed"
                          ? strings.cli.retryUpdate
                          : strings.cli.update}
                      </button>
                    )}
                    <button
                      type="button"
                      className="cli-btn"
                      disabled={isChecking || !onRecheckCli}
                      onClick={() => onRecheckCli?.(a)}
                    >
                      {strings.cli.recheck}
                    </button>
                    <button
                      type="button"
                      className="cli-btn"
                      disabled={!onPickCli}
                      onClick={() => onPickCli?.(a)}
                    >
                      {strings.cli.changePath}
                    </button>
                    {canUpdate &&
                      !isLoginUnsupported &&
                      (!isUpToDate || updateState?.phase === "failed") &&
                      onStartCliUpdate && (
                      <button
                        type="button"
                        className={
                          hasUpdate ? "cli-btn cli-btn-primary" : "cli-btn"
                        }
                        disabled={isChecking}
                        onClick={() => onStartCliUpdate(a)}
                      >
                        {updateState?.phase === "failed"
                          ? strings.cli.retryUpdate
                          : hasUpdate && latestVersion
                            ? strings.cli.updateToVersion(latestVersion)
                            : strings.cli.update}
                      </button>
                    )}
                    {isManual && (
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={!onClearCli}
                        onClick={() => onClearCli?.(a)}
                      >
                        {strings.cli.restoreAuto}
                      </button>
                    )}
                  </>
                )}
              </div>

              {upgradeHintCmd && (
                <div className="cli-upgrade-hint">
                  <span className="cli-fallback-alt-label">
                    {strings.cli.updateViaCommand}
                  </span>
                  <div className="cli-fallback-cmd">
                    <code>{upgradeHintCmd}</code>
                    <button
                      type="button"
                      className="cli-btn cli-btn-sm"
                      onClick={() =>
                        copyText(upgradeHintCmd, () => flashCopied(`upg:${a}`))
                      }
                    >
                      <Icon
                        name={copiedKey === `upg:${a}` ? "check" : "copy"}
                      />
                      <span>
                        {copiedKey === `upg:${a}`
                          ? strings.common.copied
                          : strings.cli.copyCommand}
                      </span>
                    </button>
                  </div>
                </div>
              )}

              {showFallbackDetails && (
                <details className="cli-fallback-details">
                  <summary>{strings.cli.manualFallback}</summary>
                  <div className="cli-fallback-cmd">
                    <code>{cmd}</code>
                    <button
                      type="button"
                      className="cli-btn cli-btn-sm"
                      onClick={() =>
                        copyText(cmd, () => flashCopied(`cmd:${a}`))
                      }
                    >
                      <Icon
                        name={copiedKey === `cmd:${a}` ? "check" : "copy"}
                      />
                      <span>
                        {copiedKey === `cmd:${a}`
                          ? strings.common.copied
                          : strings.cli.copyCommand}
                      </span>
                    </button>
                  </div>
                  {altInstallCmd && (
                    <div className="cli-fallback-alt">
                      <span className="cli-fallback-alt-label">
                        {strings.cli.npmAlternative}
                      </span>
                      <div className="cli-fallback-cmd">
                        <code>{altInstallCmd}</code>
                        <button
                          type="button"
                          className="cli-btn cli-btn-sm"
                          onClick={() =>
                            copyText(altInstallCmd, () =>
                              flashCopied(`alt:${a}`),
                            )
                          }
                        >
                          <Icon
                            name={copiedKey === `alt:${a}` ? "check" : "copy"}
                          />
                          <span>
                            {copiedKey === `alt:${a}`
                              ? strings.common.copied
                              : strings.cli.copyCommand}
                          </span>
                        </button>
                      </div>
                    </div>
                  )}
                </details>
              )}
            </div>
          );
        })}
      </div>

      <CustomAgentsSection open={open} />
    </div>
  );
}
