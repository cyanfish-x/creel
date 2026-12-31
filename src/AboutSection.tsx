import { settingsCx } from "./settingsStyles";
import { useEffect, useState } from "react";
import { ExternalLink } from "./ExternalLink";
import { isPackagedDesktop, useDesktopUpdate } from "./desktopUpdate";
import { isTauri } from "@tauri-apps/api/core";
import { Icon } from "./Icon";
import logo from "./logo.svg";
import { useStrings } from "./i18n";
import { formatUpdateDescription } from "./updater";

const RELEASES_URL = "https://github.com/cyanfish-x/creel/releases";
const REPO_URL = "https://github.com/cyanfish-x/creel";
const ISSUES_URL = "https://github.com/cyanfish-x/creel/issues";

export function AboutSection({ tasksRunning = false }: { tasksRunning?: boolean }) {
  const { cli, settings: { about } } = useStrings();
  const [failedUrl, setFailedUrl] = useState<string>();
  const isDesktop = isTauri();
  const { state: updateState, check, refresh, install } = useDesktopUpdate();
  useEffect(() => {
    if (isPackagedDesktop()) void refresh();
  }, [refresh]);
  const updateDesc = formatUpdateDescription(updateState, isDesktop, about);
  const busyUpdate =
    updateState.status === "checking" ||
    updateState.status === "downloading" ||
    updateState.status === "installing";
  const showProgress =
    updateState.status === "downloading" || updateState.status === "installing";
  const isIndeterminate =
    updateState.status === "downloading" && updateState.progress === undefined;
  const progressValue =
    updateState.status === "installing" ? 100 : (updateState.progress ?? 0);

  return (
    <>
      <div className={settingsCx("settings-section")}>
        <div className={settingsCx("settings-card")}>
          <div className={settingsCx("settings-row")}>
            <div className={settingsCx("about-brand")}>
              <img
                className={settingsCx("about-logo")}
                src={logo}
                alt="Creel"
                width={36}
                height={36}
              />
              <div className={settingsCx("settings-row-info")}>
                <div className={settingsCx("about-title-row")}>
                  <strong>Creel</strong>
                  {updateState.currentVersion && (
                    <span className={settingsCx("about-version-badge")}>
                      v{updateState.currentVersion}
                    </span>
                  )}
                </div>
                <span>{updateDesc}</span>
              </div>
            </div>
            <div className={settingsCx("settings-row-control")}>
              {updateState.status === "available" ? (
                <>
                  <button
                    type="button"
                    className={settingsCx("storage-refresh")}
                    title={about.updateCheck}
                    aria-label={about.updateCheck}
                    disabled={busyUpdate}
                    onClick={check}
                  >
                    <Icon name="refresh" />
                  </button>
                  <button
                    type="button"
                    className={settingsCx("cli-btn cli-btn-primary")}
                    disabled={busyUpdate || tasksRunning}
                    title={tasksRunning ? cli.busyUpdate : undefined}
                    onClick={install}
                  >
                    {about.updateInstall}
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className={settingsCx("cli-btn")}
                  disabled={!isDesktop || busyUpdate}
                  onClick={check}
                >
                  {updateState.status === "checking"
                    ? about.updateChecking
                    : about.updateCheck}
                </button>
              )}
            </div>
          </div>
          {updateState.notes && <div className={settingsCx("update-notes")}>{updateState.notes}</div>}
          {showProgress && (
            <div className={settingsCx("about-progress-wrap")}>
              <div
                className={settingsCx("about-progress-track")}
                role="progressbar"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={isIndeterminate ? undefined : progressValue}
              >
                <div
                  className={
                    settingsCx(isIndeterminate
                      ? "about-progress-fill indeterminate"
                      : "about-progress-fill")
                  }
                  style={
                    isIndeterminate ? undefined : { width: `${progressValue}%` }
                  }
                />
              </div>
            </div>
          )}
        </div>
      </div>

      <div className={settingsCx("settings-section")}>
        <h3>{about.linksTitle}</h3>
        <div className={settingsCx("settings-card")}>
          {[
            [RELEASES_URL, about.releaseNotesLabel, about.releaseNotesDesc],
            [REPO_URL, about.repoLabel, about.repoDesc],
            [ISSUES_URL, about.feedbackLabel, about.feedbackDesc],
          ].map(([href, label, description]) => (
            <ExternalLink
              key={href}
              className={settingsCx("settings-row-link")}
              href={href}
              onErrorChange={setFailedUrl}
            >
              <div className={settingsCx("settings-row-info")}>
                <strong>{label}</strong>
                <span>{description}</span>
              </div>
              <Icon name="external" />
            </ExternalLink>
          ))}
        </div>
        {failedUrl && <p role="alert">{about.openLinkError} {failedUrl}</p>}
      </div>
    </>
  );
}
