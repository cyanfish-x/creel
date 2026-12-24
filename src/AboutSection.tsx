import { useDesktopUpdate } from "./desktopUpdate";
import { isTauri } from "@tauri-apps/api/core";
import { Icon } from "./Icon";
import logo from "./logo.svg";
import { useStrings } from "./i18n";
import { formatUpdateDescription } from "./updater";

const RELEASES_URL = "https://github.com/cyanfish-x/creel/releases";
const REPO_URL = "https://github.com/cyanfish-x/creel";
const ISSUES_URL = "https://github.com/cyanfish-x/creel/issues";

export function AboutSection() {
  const { settings: { about } } = useStrings();
  const isDesktop = isTauri();
  const { state: updateState, check, install } = useDesktopUpdate();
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
      <div className="settings-section">
        <div className="settings-card">
          <div className="settings-row">
            <div className="about-brand">
              <img
                className="about-logo"
                src={logo}
                alt="Creel"
                width={36}
                height={36}
              />
              <div className="settings-row-info">
                <div className="about-title-row">
                  <strong>Creel</strong>
                  {updateState.currentVersion && (
                    <span className="about-version-badge">
                      v{updateState.currentVersion}
                    </span>
                  )}
                </div>
                <span>{updateDesc}</span>
              </div>
            </div>
            <div className="settings-row-control">
              {updateState.status === "available" ? (
                <button
                  type="button"
                  className="cli-btn cli-btn-primary"
                  disabled={busyUpdate}
                  onClick={install}
                >
                  {about.updateInstall}
                </button>
              ) : (
                <button
                  type="button"
                  className="cli-btn"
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
          {updateState.notes && <div className="update-notes">{updateState.notes}</div>}
          {showProgress && (
            <div className="about-progress-wrap">
              <div
                className="about-progress-track"
                role="progressbar"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={isIndeterminate ? undefined : progressValue}
              >
                <div
                  className={
                    isIndeterminate
                      ? "about-progress-fill indeterminate"
                      : "about-progress-fill"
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

      <div className="settings-section">
        <h3>{about.linksTitle}</h3>
        <div className="settings-card">
          <a
            className="settings-row-link"
            href={RELEASES_URL}
            target="_blank"
            rel="noreferrer"
          >
            <div className="settings-row-info">
              <strong>{about.releaseNotesLabel}</strong>
              <span>{about.releaseNotesDesc}</span>
            </div>
            <Icon name="external" />
          </a>
          <a
            className="settings-row-link"
            href={REPO_URL}
            target="_blank"
            rel="noreferrer"
          >
            <div className="settings-row-info">
              <strong>{about.repoLabel}</strong>
              <span>{about.repoDesc}</span>
            </div>
            <Icon name="external" />
          </a>
          <a
            className="settings-row-link"
            href={ISSUES_URL}
            target="_blank"
            rel="noreferrer"
          >
            <div className="settings-row-info">
              <strong>{about.feedbackLabel}</strong>
              <span>{about.feedbackDesc}</span>
            </div>
            <Icon name="external" />
          </a>
        </div>
      </div>
    </>
  );
}
