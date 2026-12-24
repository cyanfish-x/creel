import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import type { Update } from "@tauri-apps/plugin-updater";
import { Icon } from "./Icon";
import logo from "./logo.svg";
import { useStrings } from "./i18n";
import {
  checkForUpdate,
  formatUpdateDescription,
  initialUpdateState,
  installUpdateAndRelaunch,
  isUpdaterConfigError,
  readCurrentVersion,
  type UpdateState,
} from "./updater";

const RELEASES_URL = "https://github.com/cyanfish-x/creel/releases";
const REPO_URL = "https://github.com/cyanfish-x/creel";
const ISSUES_URL = "https://github.com/cyanfish-x/creel/issues";

export function AboutSection({ active }: { active: boolean }) {
  const strings = useStrings();
  const about = strings.settings.about;
  const isDesktop = isTauri();

  const [updateState, setUpdateState] = useState<UpdateState>(() =>
    initialUpdateState(),
  );
  const pendingUpdateRef = useRef<Update | null>(null);

  const releasePendingUpdate = () => {
    const current = pendingUpdateRef.current;
    pendingUpdateRef.current = null;
    if (current) {
      void current.close().catch(() => {});
    }
  };

  useEffect(() => {
    return () => {
      releasePendingUpdate();
    };
  }, []);

  useEffect(() => {
    if (!active || !isDesktop) return;
    let alive = true;
    void readCurrentVersion().then((v) => {
      if (alive && v) {
        setUpdateState((prev) => ({ ...prev, currentVersion: v }));
      }
    });
    return () => {
      alive = false;
    };
  }, [active, isDesktop]);

  const handleCheckUpdate = async () => {
    if (!isDesktop) return;
    releasePendingUpdate();
    setUpdateState((prev) => ({
      ...prev,
      status: "checking",
      progress: undefined,
      error: undefined,
    }));
    try {
      const update = await checkForUpdate();
      if (!update) {
        setUpdateState((prev) => ({ ...prev, status: "up_to_date" }));
        return;
      }
      pendingUpdateRef.current = update;
      setUpdateState((prev) => ({
        ...prev,
        status: "available",
        version: update.version,
      }));
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setUpdateState((prev) => ({
        ...prev,
        status: "error",
        error: isUpdaterConfigError(msg) ? about.updateNotConfigured : msg,
      }));
    }
  };

  const handleInstallUpdate = async () => {
    const update = pendingUpdateRef.current;
    if (!update) return;
    setUpdateState((prev) => ({
      ...prev,
      status: "downloading",
      progress: 0,
      error: undefined,
    }));
    try {
      await installUpdateAndRelaunch(update, (progress, phase) => {
        setUpdateState((prev) => ({ ...prev, status: phase, progress }));
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setUpdateState((prev) => ({
        ...prev,
        status: "error",
        error: msg,
      }));
    }
  };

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
                  onClick={handleInstallUpdate}
                >
                  {about.updateInstall}
                </button>
              ) : (
                <button
                  type="button"
                  className="cli-btn"
                  disabled={!isDesktop || busyUpdate}
                  onClick={handleCheckUpdate}
                >
                  {updateState.status === "checking"
                    ? about.updateChecking
                    : about.updateCheck}
                </button>
              )}
            </div>
          </div>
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
