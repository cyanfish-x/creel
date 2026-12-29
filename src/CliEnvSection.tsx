import { ExternalLink } from "./ExternalLink";
import { useEffect, useRef, useState } from "react";
import { getRegisteredAgents } from "./agents";
import type { Agent } from "./chat";
import { CustomAgentsSection } from "./CustomAgentsSection";
import {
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
  const [openRuntime, setOpenRuntime] = useState<Record<string, boolean>>({});
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (!open) {
      setCopiedKey("");
      setOpenRuntime({});
    }
  }, [open]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const anyTaskRunning = getRegisteredAgents().map((d) => d.id).some(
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
            <button
              type="button"
              className="cli-section-link"
              onClick={onOpenOnboarding}
            >
              <span>{strings.cli.onboardingBtn}</span>
            </button>
          )}
          <button
            type="button"
            className={
              cliChecking ? "cli-btn spinning cli-btn-sm" : "cli-btn cli-btn-sm"
            }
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

      <div className="settings-card agent-list">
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

          const authSummary = !isChecking ? formatAuthSummary(env, strings) : "";
          const detailText = !isChecking ? formatCliDetail(env, strings) : "";
          const busy = isInstalling || isUpdating || isLoggingIn;
          const needsPath = env.status === "invalid_path" || env.status === "not_found";
          const showUpdate = canUpdate && (isLoginUnsupported || !isUpToDate || updateState?.phase === "failed")
            && (isLoginUnsupported || onStartCliUpdate);
          const blockingUpdate = showUpdate && isLoginUnsupported;
          const inlineUpdate =
            !busy &&
            !needsPath &&
            env.status !== "not_logged_in" &&
            !isLoginUnsupported &&
            showUpdate;
          const updateLabel = updateState?.phase === "failed"
            ? strings.cli.retryUpdate
            : hasUpdate && latestVersion
              ? strings.cli.updateToVersion(latestVersion)
              : strings.cli.update;
          const menuId = "agent-actions-" + a;
          const runtimeId = "agent-runtime-" + a;
          const runtimeOpen = openRuntime[a] ?? (env.status === "invalid_path");

          return (
            <div key={a} className="agent-row" data-cli-agent={a}>
              <div className="agent-row-main">
                <div className="agent-avatar">
                  <Icon name={d.icon} />
                </div>

                <div className="agent-row-body">
                  <div className="agent-row-top">
                    <div className="agent-identity">
                      <strong>{name}</strong>
                      {!isChecking && env.version && (
                        <span
                          className="agent-version"
                          title={
                            check?.checkedAt
                              ? strings.cli.lastCheck +
                                " " +
                                new Date(check.checkedAt).toLocaleString()
                              : undefined
                          }
                        >
                          {"v" + env.version}
                        </span>
                      )}
                      {!busy && isUpToDate && (
                        <span className="cli-up-to-date">
                          <Icon name="check" />
                          <span>{strings.cli.upToDate}</span>
                        </span>
                      )}
                      {!busy && check?.failed && !isChecking && env.version && (
                        <span className="cli-profiles-text">
                          {strings.cli.checkFailed}
                        </span>
                      )}
                      {!busy &&
                        hasUpdate &&
                        latestVersion &&
                        (!showUpdate || env.status === "not_logged_in") && (
                          <span className="cli-update-pill">
                            {strings.cli.updateAvailableBadge(latestVersion)}
                          </span>
                        )}
                      {inlineUpdate && (
                        <button
                          type="button"
                          className={
                            hasUpdate
                              ? "cli-btn cli-btn-mini cli-btn-accent"
                              : "cli-btn cli-btn-mini"
                          }
                          disabled={!onStartCliUpdate}
                          onClick={() => onStartCliUpdate?.(a)}
                        >
                          {hasUpdate && <Icon name="up" />}
                          <span>{updateLabel}</span>
                        </button>
                      )}
                    </div>

                    <div className="agent-row-actions">
                      {isInstalling ? (
                        <>
                          <button
                            type="button"
                            className="cli-btn cli-btn-sm cli-btn-primary"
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
                            className="cli-btn cli-btn-sm"
                            onClick={() => onCancelCliInstall?.(a)}
                          >
                            {strings.common.cancel}
                          </button>
                        </>
                      ) : isUpdating ? (
                        <>
                          <button
                            type="button"
                            className="cli-btn cli-btn-sm cli-btn-primary"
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
                            className="cli-btn cli-btn-sm"
                            onClick={() => onCancelCliUpdate?.(a)}
                          >
                            {strings.common.cancel}
                          </button>
                        </>
                      ) : isLoggingIn ? (
                        <>
                          <button
                            type="button"
                            className="cli-btn cli-btn-sm cli-btn-primary"
                            disabled
                          >
                            {strings.cli.waitingBrowser}
                          </button>
                          <button
                            type="button"
                            className="cli-btn cli-btn-sm"
                            onClick={() => onCancelCliLogin?.(a)}
                          >
                            {strings.common.cancel}
                          </button>
                        </>
                      ) : env.status === "not_logged_in" ? (
                        <button
                          type="button"
                          className="cli-btn cli-btn-sm cli-btn-primary"
                          disabled={!onStartCliLogin}
                          onClick={() => onStartCliLogin?.(a)}
                        >
                          {loginState?.phase === "failed"
                            ? strings.cli.retrySignIn
                            : strings.cli.signIn}
                        </button>
                      ) : needsPath ? (
                        env.status === "not_found" && d.capabilities.selfInstall && onStartCliInstall ? (
                          <button
                            type="button"
                            className="cli-btn cli-btn-sm cli-btn-primary"
                            onClick={() => onStartCliInstall(a)}
                          >
                            {installState?.phase === "failed"
                              ? strings.cli.retryInstall
                              : strings.cli.install}
                          </button>
                        ) : (
                          <button
                            type="button"
                            className="cli-btn cli-btn-sm cli-btn-primary"
                            disabled={!onPickCli}
                            onClick={() => onPickCli?.(a)}
                          >
                            {strings.cli.locateExe}
                          </button>
                        )
                      ) : blockingUpdate ? (
                        <button
                          type="button"
                          className="cli-btn cli-btn-sm cli-btn-primary"
                          disabled={!onStartCliUpdate}
                          onClick={() => onStartCliUpdate?.(a)}
                        >
                          <span>{updateLabel}</span>
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="agent-more"
                        style={{ anchorName: "--" + menuId }}
                        popoverTarget={menuId}
                        aria-label={strings.cli.moreActions + " · " + name}
                      >
                        <Icon name="more" />
                      </button>
                      <div
                        id={menuId}
                        style={{ positionAnchor: "--" + menuId }}
                        popover="auto"
                        className="agent-menu"
                        onClick={(e) => {
                          if ((e.target as Element).closest("button,a")) {
                            e.currentTarget.hidePopover();
                          }
                        }}
                      >
                        <button
                          type="button"
                          disabled={busy || isChecking || !onRecheckCli}
                          onClick={() => onRecheckCli?.(a)}
                        >
                          <Icon name="refresh" />
                          <span>{strings.cli.recheck}</span>
                        </button>
                        {!busy && env.status === "not_logged_in" && showUpdate && (
                          <button
                            type="button"
                            disabled={!onStartCliUpdate}
                            onClick={() => onStartCliUpdate?.(a)}
                          >
                            <Icon name="up" />
                            <span>{updateLabel}</span>
                          </button>
                        )}
                        {notes && (
                          <ExternalLink
                            href={notes}
                            onErrorChange={setFailedUrl}
                          >
                            <Icon name="external" />
                            <span>{strings.cli.releaseNotes}</span>
                          </ExternalLink>
                        )}
                      </div>
                    </div>
                  </div>

                  <div className="agent-row-sub">
                    <div className="agent-summary">
                      <span className={"agent-status " + tone}>{label}</span>
                      {authSummary && (
                        <>
                          <span className="agent-summary-sep" aria-hidden="true">
                            ·
                          </span>
                          <span>{authSummary}</span>
                        </>
                      )}
                      {profileLabels.length > 1 && (
                        <>
                          <span className="agent-summary-sep" aria-hidden="true">
                            ·
                          </span>
                          <span title={strings.cli.profilesLabel}>
                            {strings.cli.profilesLabel} · {profileLabels.join(" / ")}
                          </span>
                        </>
                      )}
                    </div>

                    <button
                      type="button"
                      className={
                        runtimeOpen
                          ? "agent-runtime-toggle open"
                          : "agent-runtime-toggle"
                      }
                      aria-expanded={runtimeOpen}
                      aria-controls={runtimeId}
                      onClick={() =>
                        setOpenRuntime((prev) => ({
                          ...prev,
                          [a]: !runtimeOpen,
                        }))
                      }
                    >
                      <span>{strings.cli.runtime}</span>
                      <Icon name="right" />
                    </button>
                  </div>

                  {detailText && (
                    <div className="agent-detail-note">{detailText}</div>
                  )}

                  {notes && failedUrl === notes && (
                    <div className="agent-detail-note">
                      <code>{notes}</code>
                    </div>
                  )}

                  <div
                    id={runtimeId}
                    className="agent-runtime-panel"
                    hidden={!runtimeOpen}
                  >
                    <dl className="agent-runtime-grid">
                      {a === "codex" && !isChecking && env.canUpdate && (
                        <div className="agent-runtime-row">
                          <dt>{strings.cli.channel}</dt>
                          <dd>npm</dd>
                        </div>
                      )}
                      <div className="agent-runtime-row">
                        <dt>{strings.cli.locationLabel}</dt>
                        <dd>
                          {!isChecking && env.source && (
                            <span
                              className={
                                isManual
                                  ? "cli-source-tag manual"
                                  : "cli-source-tag"
                              }
                            >
                              {sourceLabel(env.source, strings)}
                            </span>
                          )}
                          {(!needsPath ||
                            (env.status === "not_found" &&
                              onStartCliInstall)) && (
                            <button
                              type="button"
                              className="cli-btn cli-btn-sm"
                              disabled={busy || !onPickCli}
                              onClick={() => onPickCli?.(a)}
                            >
                              {env.status === "not_logged_in"
                                ? strings.cli.locateFile
                                : strings.cli.changePath}
                            </button>
                          )}
                          {isManual && (
                            <button
                              type="button"
                              className="cli-btn cli-btn-sm"
                              disabled={busy || !onClearCli}
                              onClick={() => onClearCli?.(a)}
                            >
                              {strings.cli.restoreAuto}
                            </button>
                          )}
                        </dd>
                      </div>
                    </dl>
                    <div className="agent-path-bar">
                      <bdi
                        className="cli-path-text"
                        title={isChecking ? undefined : env.path}
                      >
                        {isChecking
                          ? strings.cli.checking
                          : env.path && env.path.length > 54
                            ? env.path.slice(0, 10) + "…" + env.path.slice(-40)
                            : env.path || strings.cli.notDetected}
                      </bdi>
                      {!isChecking && env.path && (
                        <button
                          type="button"
                          className="agent-more"
                          aria-label={strings.common.copy}
                          onClick={() =>
                            copyText(env.path!, () => flashCopied("path:" + a))
                          }
                        >
                          <Icon
                            name={copiedKey === "path:" + a ? "check" : "copy"}
                          />
                        </button>
                      )}
                    </div>
                  </div>

                  <div className="agent-row-extras">
                    {loginState?.phase === "running" && loginState.authUrl && (
                      <div className="cli-auth-fallback">
                        <span className="cli-auth-fallback-label">
                          {strings.cli.browserFallback}
                        </span>
                        <span
                          className="cli-auth-url"
                          title={loginState.authUrl}
                        >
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
                          <Icon
                            name={copiedKey === `url:${a}` ? "check" : "copy"}
                          />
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
                              copyText(upgradeHintCmd, () =>
                                flashCopied(`upg:${a}`),
                              )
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
                        <summary>
                          <Icon name="right" />
                          <span>{strings.cli.manualFallback}</span>
                        </summary>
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
                                  name={
                                    copiedKey === `alt:${a}` ? "check" : "copy"
                                  }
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
                </div>
              </div>
            </div>
          );
        })}
      </div>

      <CustomAgentsSection open={open} />
    </div>
  );
}
