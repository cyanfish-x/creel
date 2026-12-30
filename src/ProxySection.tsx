import { settingsCx } from "./settingsStyles";
import { useEffect, useRef, useState } from "react";
import type { ProxyConfigState, ProxyMode } from "./cliEnv";
import { useStrings } from "./i18n";

export function ProxySection({
  open,
  proxyConfig,
  proxyError = "",
  onSaveProxy,
}: {
  open: boolean;
  proxyConfig?: ProxyConfigState | null;
  proxyError?: string;
  onSaveProxy: (mode: ProxyMode, url?: string) => Promise<boolean> | void;
}) {
  const strings = useStrings();
  const savedMode = proxyConfig?.mode ?? "inherit";
  const [selectedMode, setSelectedMode] = useState<ProxyMode>(savedMode);
  const [urlDraft, setUrlDraft] = useState(proxyConfig?.url ?? "");
  const [dirty, setDirty] = useState(false);
  const [savedFlash, setSavedFlash] = useState(false);
  const flashTimerRef = useRef<number | null>(null);
  const wasOpenRef = useRef(false);

  // 弹窗重新打开时复位草稿；后台刷新返回时绝不覆盖用户正在编辑的输入。
  useEffect(() => {
    if (open && !wasOpenRef.current) {
      setSelectedMode(savedMode);
      setUrlDraft(proxyConfig?.url ?? "");
      setDirty(false);
      setSavedFlash(false);
    }
    wasOpenRef.current = open;
  }, [open, savedMode, proxyConfig?.url]);

  useEffect(() => {
    if (!dirty) {
      setSelectedMode(savedMode);
      setUrlDraft(proxyConfig?.url ?? "");
    }
  }, [savedMode, proxyConfig?.url, dirty]);

  useEffect(() => {
    return () => {
      if (flashTimerRef.current !== null) {
        window.clearTimeout(flashTimerRef.current);
      }
    };
  }, []);

  function flashSaved() {
    setSavedFlash(true);
    if (flashTimerRef.current !== null) {
      window.clearTimeout(flashTimerRef.current);
    }
    flashTimerRef.current = window.setTimeout(() => {
      setSavedFlash(false);
      flashTimerRef.current = null;
    }, 1800);
  }

  function commitSave(mode: ProxyMode, url?: string) {
    void Promise.resolve(onSaveProxy(mode, url)).then((ok) => {
      if (ok) {
        setDirty(false);
        flashSaved();
      }
    });
  }

  return (
    <div className={settingsCx("settings-section")} data-cli-proxy="true">
      <div className={settingsCx("settings-section-head")}>
        <h3>{strings.cli.proxyTitle}</h3>
        {savedFlash && (
          <span className={settingsCx("cli-proxy-saved")}>{strings.cli.proxySaved}</span>
        )}
      </div>
      <div className={settingsCx("settings-card settings-card-stack")}>
        <p className={settingsCx("cli-proxy-desc")}>{strings.cli.proxyDesc}</p>
        <div className={settingsCx("cli-proxy-modes")} role="radiogroup">
          {(
            [
              ["inherit", strings.cli.proxyModeInherit],
              ["system", strings.cli.proxyModeSystem],
              ["manual", strings.cli.proxyModeManual],
            ] as Array<[ProxyMode, string]>
          ).map(([mode, label]) => {
            const active = selectedMode === mode;
            return (
              <button
                key={mode}
                type="button"
                role="radio"
                aria-checked={active}
                className={
                  settingsCx(active ? "cli-proxy-mode-btn active" : "cli-proxy-mode-btn")
                }
                onClick={() => {
                  setSelectedMode(mode);
                  if (mode === "manual") {
                    // 切到手动模式仅展开输入态，等用户点击「保存」或按 Enter 再持久化。
                    if (!urlDraft.trim()) {
                      setUrlDraft(
                        proxyConfig?.url ||
                          proxyConfig?.systemProxy ||
                          "http://127.0.0.1:7890",
                      );
                    }
                    setDirty(true);
                  } else {
                    setDirty(false);
                    commitSave(mode);
                  }
                }}
              >
                {label}
              </button>
            );
          })}
        </div>

        {selectedMode === "system" && (
          <div className={settingsCx("cli-proxy-note")}>
            {proxyConfig?.systemProxy
              ? strings.cli.proxySystemDetected(proxyConfig.systemProxy)
              : strings.cli.proxySystemMissing}
          </div>
        )}

        {selectedMode === "manual" && (
          <>
            <div className={settingsCx("cli-proxy-manual-row")}>
              <input
                type="text"
                className={settingsCx("cli-proxy-input")}
                value={urlDraft}
                placeholder={strings.cli.proxyUrlPlaceholder}
                aria-label={strings.cli.proxyTitle}
                onChange={(e) => {
                  setUrlDraft(e.target.value);
                  setDirty(true);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    commitSave("manual", urlDraft);
                  }
                }}
              />
              <button
                type="button"
                className={settingsCx("cli-btn cli-btn-primary")}
                onClick={() => commitSave("manual", urlDraft)}
              >
                {strings.cli.proxySave}
              </button>
            </div>
            <div className={settingsCx("cli-proxy-note")}>{strings.cli.proxyHint}</div>
          </>
        )}

        {proxyError && (
          <div className={settingsCx("cli-login-error")} role="alert">
            {proxyError}
          </div>
        )}
      </div>
    </div>
  );
}
