import { useEffect, useRef, useState } from "react";
import type { Agent } from "./chat";
import { getRegisteredAgents } from "./agents";
import {
  agentDisplayName,
  canStartUpdate,
  type CliLatestVersionMap,
  formatInstallMessage,
  formatLoginMessage,
  formatUpdateMessage,
  installCommand,
  loginCommand,
  updateCommand,
  type CliEnvMap,
  type CliInstallState,
  type CliLoginState,
  type CliUpdateState,
} from "./cliEnv";
import { useStrings } from "./i18n";
import { Icon } from "./Icon";
import { hasAnyReadyCli, onboardingAgentSummary } from "./onboarding";
import type { StorageStats } from "./storage";
import styles from "./onboarding.module.css";

function copyText(text: string, onDone: () => void) {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    void navigator.clipboard.writeText(text).then(onDone).catch(() => {});
  }
}

export function OnboardingDialog({
  open,
  logoSrc,
  cliEnv,
  cliLatestVersions,
  cliChecking,
  cliLogin,
  cliUpdate = {},
  cliInstall = {},
  cliError,
  projectCount,
  storageStats,
  storageLoading,
  storageBusy,
  storageError,
  onRecheckCli,
  onPickCli,
  onClearCli,
  onStartCliLogin,
  onCancelCliLogin,
  onStartCliUpdate,
  onCancelCliUpdate,
  onStartCliInstall,
  onCancelCliInstall,
  onPickProject,
  onPickStorageDir,
  onComplete,
}: {
  open: boolean;
  logoSrc: string;
  cliEnv: CliEnvMap;
  cliLatestVersions?: CliLatestVersionMap;
  cliChecking: boolean;
  cliLogin: Partial<Record<Agent, CliLoginState>>;
  cliUpdate?: Partial<Record<Agent, CliUpdateState>>;
  cliInstall?: Partial<Record<Agent, CliInstallState>>;
  cliError?: string;
  projectCount: number;
  storageStats: StorageStats | null;
  storageLoading: boolean;
  storageBusy: boolean;
  storageError?: string;
  onRecheckCli: (agent?: Agent) => void;
  onPickCli: (agent: Agent) => void;
  onClearCli: (agent: Agent) => void;
  onStartCliLogin: (agent: Agent) => void;
  onCancelCliLogin: (agent: Agent) => void;
  onStartCliUpdate?: (agent: Agent) => void;
  onCancelCliUpdate?: (agent: Agent) => void;
  onStartCliInstall?: (agent: Agent) => void;
  onCancelCliInstall?: (agent: Agent) => void;
  onPickProject: () => void;
  onPickStorageDir: () => void;
  onComplete: () => void;
}) {
  const strings = useStrings();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const lastFocusProbeRef = useRef(0);
  const [copiedKey, setCopiedKey] = useState("");
  const agents = getRegisteredAgents().filter((d) => !d.custom && cliEnv[d.id]);
  const anyUpdating = agents.some(
    ({ id: a }) =>
      cliUpdate[a]?.phase === "running" || cliInstall[a]?.phase === "running",
  );
  const [updateNow, setUpdateNow] = useState(() => Date.now());
  useEffect(() => {
    if (!anyUpdating) return;
    setUpdateNow(Date.now());
    const timer = window.setInterval(() => setUpdateNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [anyUpdating]);
  const allReady = agents.every(({ id }) => cliEnv[id]?.status === "ready");

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open) {
      if (!dialog.open) dialog.showModal();
      setCopiedKey("");
      dialog.focus();
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open]);

  useEffect(() => {
    if (!open || allReady) return;
    const onFocus = () => {
      const now = Date.now();
      if (cliChecking || now - lastFocusProbeRef.current < 1500) return;
      lastFocusProbeRef.current = now;
      onRecheckCli();
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [open, allReady, cliChecking, onRecheckCli]);

  function flashCopied(key: string) {
    setCopiedKey(key);
    window.setTimeout(() => {
      setCopiedKey((prev) => (prev === key ? "" : prev));
    }, 1600);
  }

  const anyReady = hasAnyReadyCli(cliEnv);

  return (
    <dialog
      ref={dialogRef}
      tabIndex={-1}
      className={styles["onboarding-dialog"]}
      aria-labelledby="onboarding-title"
      onCancel={(e) => {
        e.preventDefault();
        onComplete();
      }}
    >
      <div className={styles["onboarding-shell"]}>
        <div className={styles["onboarding-head"]}>
          <div className={styles["onboarding-brand"]}>
            <img src={logoSrc} alt="" className={styles["onboarding-logo"]} />
            <div>
              <h2 id="onboarding-title">{strings.onboarding.title}</h2>
              <p>{strings.onboarding.subtitle}</p>
            </div>
          </div>
          <button
            type="button"
            className={`${styles["onboarding-close"]} onboarding-close`}
            title={strings.onboarding.skipGuide}
            aria-label={strings.onboarding.skipGuide}
            onClick={onComplete}
          >
            <Icon name="x" />
          </button>
        </div>

        <div className={styles["onboarding-body"]}>
          <section className={styles["onboarding-section"]}>
            <div className={`${styles["onboarding-label"]} ${styles["onboarding-label-row"]}`}>
              <span>{strings.onboarding.agentsLabel}</span>
              <button
                type="button"
                className={
                  cliChecking
                    ? `${styles["onboarding-icon-btn"]} ${styles.spinning}`
                    : styles["onboarding-icon-btn"]
                }
                title={
                  cliChecking
                    ? strings.onboarding.checkingEnv
                    : strings.onboarding.recheckTitle
                }
                aria-label={strings.onboarding.recheckTitle}
                disabled={cliChecking}
                onClick={() => onRecheckCli()}
              >
                <Icon name="refresh" />
              </button>
            </div>
            <div className={styles["onboarding-content"]}>
              {agents.map(({ id: a, icon, capabilities }) => {
                const env = cliEnv[a];
                const name = agentDisplayName(a);
                const summary = onboardingAgentSummary(env, strings);
                const loginState = cliLogin[a];
                const updateState = cliUpdate[a];
                const installState = cliInstall[a];
                const isLoggingIn = loginState?.phase === "running";
                const isUpdating = updateState?.phase === "running";
                const isInstalling = installState?.phase === "running";
                const canUpdate =
                  canStartUpdate(env, cliLatestVersions?.[a]);
                const updateCmd = updateCommand(a);
                const isLoginUnsupported =
                  env.status === "error" && env.detailCode === "login_unsupported";
                const isManual =
                  env.status !== "checking" && env.source === "manual";
                const cmd =
                  env.status === "not_found" || installState?.phase === "failed"
                    ? installCommand(a)
                    : canUpdate &&
                        updateCmd &&
                        (isLoginUnsupported || updateState?.phase === "failed")
                      ? updateCmd
                      : loginCommand(a);
                const showFallback =
                  Boolean(loginState?.authUrl) ||
                  loginState?.phase === "failed" ||
                  updateState?.phase === "running" ||
                  updateState?.phase === "failed" ||
                  installState?.phase === "running" ||
                  installState?.phase === "failed";

                return (
                  <div
                    key={a}
                    className={styles["onboarding-item-wrap"]}
                    data-onboarding-agent={a}
                  >
                    <div className={styles["onboarding-row"]}>
                      <div className={styles["onboarding-row-lead"]}>
                        <span className={styles["onboarding-row-icon"]}>
                          <Icon name={icon} />
                        </span>
                        <div className={styles["onboarding-row-text"]}>
                          <strong>{name}</strong>
                          <span title={summary}>{summary}</span>
                        </div>
                      </div>

                      <div className={styles["onboarding-row-action"]}>
                        {env.status === "checking" ? (
                          <span className={`${styles["onboarding-status"]} ${styles.checking}`}>
                            {strings.cli.checking}
                          </span>
                        ) : env.status === "ready" ? (
                          <span className={`${styles["onboarding-status"]} ${styles.ready}`}>
                            <Icon name="check" />
                            <span>{strings.cliStatus.ready}</span>
                          </span>
                        ) : env.status === "not_logged_in" ? (
                          isLoggingIn ? (
                            <>
                              <span className={`${styles["onboarding-status"]} ${styles.waiting}`}>
                                {strings.cli.waitingBrowser}
                              </span>
                              <button
                                type="button"
                                className={`onboarding-btn ${styles["onboarding-btn"]}`}
                                onClick={() => onCancelCliLogin(a)}
                              >
                                {strings.common.cancel}
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              className={`onboarding-btn onboarding-btn-primary ${styles["onboarding-btn"]}`}
                              onClick={() => onStartCliLogin(a)}
                            >
                              {strings.cli.signIn}
                            </button>
                          )
                        ) : env.status === "not_found" ||
                          env.status === "invalid_path" ? (
                          <>
                            {isInstalling ? (
                              <>
                                <span className={`${styles["onboarding-status"]} ${styles.waiting}`}>
                                  {installState?.startedAt &&
                                  Math.floor((updateNow - installState.startedAt) / 1000) > 0
                                    ? strings.cli.installingElapsed(
                                        Math.floor((updateNow - installState.startedAt) / 1000),
                                      )
                                    : strings.cli.installing}
                                </span>
                                <button
                                  type="button"
                                  className={`onboarding-btn ${styles["onboarding-btn"]}`}
                                  onClick={() => onCancelCliInstall?.(a)}
                                >
                                  {strings.common.cancel}
                                </button>
                              </>
                            ) : env.status === "not_found" && capabilities.selfInstall && onStartCliInstall ? (
                              <button
                                type="button"
                                className={`onboarding-btn onboarding-btn-primary ${styles["onboarding-btn"]}`}
                                onClick={() => onStartCliInstall(a)}
                              >
                                {installState?.phase === "failed"
                                  ? strings.cli.retryInstall
                                  : strings.cli.install}
                              </button>
                            ) : null}
                            {isManual && (
                              <button
                                type="button"
                                className={`onboarding-btn ${styles["onboarding-btn"]}`}
                                onClick={() => onClearCli(a)}
                              >
                                {strings.onboarding.restoreAutoShort}
                              </button>
                            )}
                            <button
                              type="button"
                              className={`onboarding-btn ${styles["onboarding-btn"]}`}
                              onClick={() => onPickCli(a)}
                            >
                              {strings.cli.locateFile}
                            </button>
                          </>
                        ) : (
                          <>
                            {isUpdating ? (
                              <>
                                <span className={`${styles["onboarding-status"]} ${styles.waiting}`}>
                                  {updateState?.startedAt &&
                                  Math.floor((updateNow - updateState.startedAt) / 1000) > 0
                                    ? strings.cli.updatingElapsed(
                                        Math.floor((updateNow - updateState.startedAt) / 1000),
                                      )
                                    : strings.cli.updating}
                                </span>
                                <button
                                  type="button"
                                  className={`onboarding-btn ${styles["onboarding-btn"]}`}
                                  onClick={() => onCancelCliUpdate?.(a)}
                                >
                                  {strings.common.cancel}
                                </button>
                              </>
                            ) : canUpdate && isLoginUnsupported && onStartCliUpdate ? (
                              <button
                                type="button"
                                className={`onboarding-btn onboarding-btn-primary ${styles["onboarding-btn"]}`}
                                onClick={() => onStartCliUpdate(a)}
                              >
                                {updateState?.phase === "failed"
                                  ? strings.cli.retryUpdate
                                  : strings.cli.update}
                              </button>
                            ) : null}
                            <button
                              type="button"
                              className={`onboarding-btn ${styles["onboarding-btn"]}`}
                              disabled={cliChecking}
                              onClick={() => onRecheckCli(a)}
                            >
                              {strings.onboarding.retry}
                            </button>
                            <button
                              type="button"
                              className={`onboarding-btn ${styles["onboarding-btn"]}`}
                              onClick={() => onPickCli(a)}
                            >
                              {strings.cli.locateFile}
                            </button>
                          </>
                        )}
                      </div>
                    </div>

                    {showFallback && (
                      <div className={styles["onboarding-subhint"]}>
                        {loginState?.phase === "failed" &&
                          formatLoginMessage(loginState, strings) && (
                            <span className={styles["onboarding-subhint-err"]}>
                              {formatLoginMessage(loginState, strings)}
                            </span>
                          )}
                        {installState?.phase === "failed" &&
                          formatInstallMessage(installState, strings) && (
                            <span className={styles["onboarding-subhint-err"]}>
                              {formatInstallMessage(installState, strings)}
                            </span>
                          )}
                        {isInstalling && (
                          <span
                            className={styles["onboarding-subhint-log"]}
                            title={installState?.lastLine}
                          >
                            {installState?.lastLine || strings.cli.waitingOutput}
                          </span>
                        )}
                        {updateState?.phase === "failed" &&
                          formatUpdateMessage(updateState, strings) && (
                            <span className={styles["onboarding-subhint-err"]}>
                              {formatUpdateMessage(updateState, strings)}
                            </span>
                          )}
                        {isUpdating && (
                          <span
                            className={styles["onboarding-subhint-log"]}
                            title={updateState?.lastLine}
                          >
                            {updateState?.lastLine || strings.cli.waitingOutput}
                          </span>
                        )}
                        {loginState?.authUrl && (
                          <button
                            type="button"
                            className={styles["onboarding-link-btn"]}
                            onClick={() =>
                              copyText(loginState.authUrl!, () =>
                                flashCopied(`url:${a}`),
                              )
                            }
                          >
                            {copiedKey === `url:${a}`
                              ? strings.onboarding.copiedAuthUrl
                              : strings.onboarding.copyAuthUrl}
                          </button>
                        )}
                        <button
                          type="button"
                          className={styles["onboarding-link-btn"]}
                          onClick={() =>
                            copyText(cmd, () => flashCopied(`cmd:${a}`))
                          }
                        >
                          {copiedKey === `cmd:${a}`
                            ? strings.onboarding.copiedLoginCmd
                            : strings.onboarding.copyLoginCmd(cmd)}
                        </button>
                      </div>
                    )}
                  </div>
                );
              })}

              {cliError && (
                <div className={styles["onboarding-inline-error"]} role="alert">
                  {cliError}
                </div>
              )}
            </div>
          </section>

          <section className={styles["onboarding-section"]}>
            <div className={styles["onboarding-label"]}>{strings.onboarding.projectsLabel}</div>
            <div className={styles["onboarding-content"]}>
              <div className={styles["onboarding-row"]}>
                <div className={styles["onboarding-row-lead"]}>
                  <span className={styles["onboarding-row-icon"]}>
                    <Icon name="folder" />
                  </span>
                  <div className={styles["onboarding-row-text"]}>
                    <strong>{strings.onboarding.localProjectTitle}</strong>
                    <span>
                      {projectCount > 0
                        ? strings.onboarding.projectsLoaded(projectCount)
                        : strings.onboarding.projectsEmpty}
                    </span>
                  </div>
                </div>
                <div className={styles["onboarding-row-action"]}>
                  <button
                    type="button"
                    className={`onboarding-btn ${styles["onboarding-btn"]}`}
                    onClick={onPickProject}
                  >
                    {projectCount > 0
                      ? strings.onboarding.addProject
                      : strings.onboarding.selectFolder}
                  </button>
                </div>
              </div>
            </div>
          </section>

          <section className={styles["onboarding-section"]}>
            <div className={styles["onboarding-label"]}>{strings.onboarding.storageLabel}</div>
            <div className={styles["onboarding-content"]}>
              <div className={styles["onboarding-row"]}>
                <div className={styles["onboarding-row-lead"]}>
                  <span className={styles["onboarding-row-icon"]}>
                    <Icon name="file" />
                  </span>
                  <div className={styles["onboarding-row-text"]}>
                    <strong>
                      {strings.onboarding.attachmentDirTitle}
                      {storageStats && (
                        <span className={styles["onboarding-tag"]}>
                          {storageStats.isDefault
                            ? strings.storageUi.tagDefault
                            : strings.storageUi.tagCustom}
                        </span>
                      )}
                    </strong>
                    <span
                      className={styles["onboarding-path"]}
                      title={storageStats?.dir ?? ""}
                    >
                      {storageStats
                        ? storageStats.dir
                        : storageLoading
                          ? strings.onboarding.readingDir
                          : strings.onboarding.defaultDirDesc}
                    </span>
                  </div>
                </div>
                <div className={styles["onboarding-row-action"]}>
                  <button
                    type="button"
                    className={`onboarding-btn ${styles["onboarding-btn"]}`}
                    disabled={storageBusy}
                    onClick={onPickStorageDir}
                  >
                    {storageBusy
                      ? strings.onboarding.migrating
                      : strings.storageUi.changeLocation}
                  </button>
                </div>
              </div>
              {storageError && (
                <div className={styles["onboarding-inline-error"]} role="alert">
                  {storageError}
                </div>
              )}
            </div>
          </section>
        </div>

        <div className={styles["onboarding-foot"]}>
          <span className={styles["onboarding-foot-tip"]}>
            {anyReady
              ? strings.onboarding.tipReady
              : strings.onboarding.tipSkip}
          </span>
          <button
            type="button"
            className={
              anyReady
                ? "onboarding-start onboarding-start-primary"
                : "onboarding-start"
            }
            onClick={onComplete}
          >
            {anyReady
              ? strings.onboarding.startUsing
              : strings.onboarding.skipEnter}
          </button>
        </div>
      </div>
    </dialog>
  );
}
