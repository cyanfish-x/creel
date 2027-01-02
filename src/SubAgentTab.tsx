import { memo, useCallback, useEffect, useRef, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import type { OpenDiffFn } from "./Reply";
import type { SubAgentPayload } from "./dock";
import type { ActivityStatusKey } from "./locales/en";
import {
  applySubAgentEnvelope,
  applySubAgentOpen,
  initialSubAgentViewState,
  type SubAgentEventEnvelope,
  type SubAgentOpenResult,
  type SubAgentViewState,
} from "./subagent";
import { TurnStream } from "./TurnStream";
import styles from "./subagentTab.module.css";

type OpenFileFn = (path: string, line?: number) => void;
type OpenUrlFn = (url: string) => void;

type Props = {
  payload: SubAgentPayload;
  title: string;
  active: boolean;
  projectPath?: string;
  hasPendingApproval?: boolean;
  onLocateInChat?: () => void;
  onOpenFile?: OpenFileFn;
  onOpenUrl?: OpenUrlFn;
  onOpenDiff?: OpenDiffFn;
};

function statusTone(status: string, live: boolean): "live" | "done" | "err" | "warn" {
  if (live || status === "running" || status === "in_progress" || status === "dispatched") {
    return "live";
  }
  if (status === "failed" || status === "errored" || status === "declined") return "err";
  if (status === "stopped" || status === "interrupted" || status === "unknown") return "warn";
  return "done";
}

export const SubAgentTab = memo(function SubAgentTab({
  payload,
  title,
  active,
  projectPath,
  hasPendingApproval = false,
  onLocateInChat,
  onOpenFile,
  onOpenUrl,
  onOpenDiff,
}: Props) {
  const s = useStrings();
  const [view, setView] = useState<SubAgentViewState>(initialSubAgentViewState);
  const [reloadNonce, setReloadNonce] = useState(0);
  const subIdRef = useRef<string | null>(null);

  const reload = useCallback(() => {
    setReloadNonce((n) => n + 1);
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    const buffered: SubAgentEventEnvelope[] = [];
    let opened = false;

    const releaseSubscription = (id: string | null) => {
      if (!id || !isTauri()) return;
      void invoke("subagent_close", { subscriptionId: id }).catch(() => {});
    };

    if (subIdRef.current) {
      releaseSubscription(subIdRef.current);
      subIdRef.current = null;
    }

    setView(initialSubAgentViewState());

    if (!isTauri()) {
      setView({
        ...initialSubAgentViewState(),
        loading: false,
        error: s.dock.subagent.desktopOnly,
      });
      return;
    }

    (async () => {
      try {
        unlisten = await listen<SubAgentEventEnvelope>(
          "runtime-subagent-event",
          (ev) => {
            if (cancelled) return;
            const env = ev.payload;
            if (!opened) {
              buffered.push(env);
              return;
            }
            setView((prev) => applySubAgentEnvelope(prev, env));
          },
        );
        if (cancelled) {
          unlisten();
          return;
        }
        const res = await invoke<SubAgentOpenResult>("subagent_open", {
          project: payload.projectId,
          agent: payload.agent,
          childId: payload.childId,
          parentChatId: payload.parentChatId,
          parentNativeId: payload.parentNativeId ?? null,
          source: payload.source ?? null,
          initialPrompt: payload.initialPrompt ?? null,
        });
        if (cancelled) {
          releaseSubscription(res.subscriptionId);
          return;
        }
        subIdRef.current = res.subscriptionId || null;
        opened = true;
        let next = applySubAgentOpen(res);
        for (const env of buffered) {
          next = applySubAgentEnvelope(next, env);
        }
        setView(next);
      } catch (err) {
        if (cancelled) return;
        const msg = err instanceof Error ? err.message : String(err);
        setView({
          ...initialSubAgentViewState(),
          loading: false,
          error: msg || s.dock.subagent.loadFailed,
        });
      }
    })();

    return () => {
      cancelled = true;
      if (unlisten) unlisten();
      if (subIdRef.current) {
        releaseSubscription(subIdRef.current);
        subIdRef.current = null;
      }
    };
  }, [
    payload.projectId,
    payload.agent,
    payload.childId,
    payload.parentChatId,
    payload.parentNativeId,
    payload.source,
    payload.initialPrompt,
    reloadNonce,
    s.dock.subagent.desktopOnly,
    s.dock.subagent.loadFailed,
  ]);

  const tone = statusTone(view.status, view.live);
  const statusLabel =
    s.activityStatuses[view.status as ActivityStatusKey] ??
    (view.live ? s.activityStatuses.running : view.status);
  const modelLabel = [view.model ?? payload.model, view.effort ?? payload.effort]
    .filter(Boolean)
    .join(" · ");
  const metaParts = [
    payload.typeName && payload.typeName !== title ? payload.typeName : "",
    modelLabel,
  ].filter(Boolean);

  return (
    <div className={styles.root} data-active={active ? "true" : "false"}>
      <div className={styles.header}>
        <div className={styles.headerMain}>
          <span className={`${styles.statusDot} ${styles[tone]}`} aria-hidden="true" />
          <span className={`${styles.title} clip`} title={title}>
            {title}
          </span>
          <span className={`${styles.statusText} ${styles[tone]}`}>
            {statusLabel}
          </span>
        </div>
        <div className={styles.headerActions}>
          {onLocateInChat && (
            <button
              type="button"
              className={styles.iconBtn}
              title={s.overview.locateInChat}
              aria-label={s.overview.locateInChat}
              onClick={onLocateInChat}
            >
              <Icon name="chat" />
            </button>
          )}
          <button
            type="button"
            className={styles.iconBtn}
            title={s.dock.subagent.refresh}
            aria-label={s.dock.subagent.refresh}
            disabled={view.loading}
            onClick={reload}
          >
            <Icon name="refresh" />
          </button>
        </div>
      </div>

      {(metaParts.length > 0 || view.notice) && (
        <div className={styles.metaBar}>
          {metaParts.length > 0 && (
            <span className={`${styles.metaText} clip`}>{metaParts.join(" · ")}</span>
          )}
          <span className={styles.readOnlyBadge}>{s.dock.subagent.readOnly}</span>
        </div>
      )}

      {hasPendingApproval && (
        <div className={styles.approvalBanner} role="status">
          <Icon name="alert" />
          <span className={styles.approvalText}>{s.dock.subagent.approvalPending}</span>
          {onLocateInChat && (
            <button
              type="button"
              className={styles.approvalBtn}
              onClick={onLocateInChat}
            >
              {s.dock.subagent.goToApproval}
            </button>
          )}
        </div>
      )}

      <div className={styles.body}>
        {view.loading ? (
          <div className={styles.stateBox}>
            <span className="statusShimmer">{s.dock.subagent.loading}</span>
          </div>
        ) : view.error ? (
          <div className={styles.stateBox}>
            <p className={styles.errorText}>{view.error}</p>
            <button type="button" className="btn" onClick={reload}>
              {s.dock.browser.retry}
            </button>
          </div>
        ) : view.turns.length === 0 ? (
          <div className={styles.stateBox}>
            <p className={styles.emptyText}>
              {view.live ? s.dock.subagent.waitingOutput : s.dock.subagent.empty}
            </p>
          </div>
        ) : (
          <TurnStream
            agent={payload.agent}
            turns={view.turns}
            live={view.live}
            projectPath={projectPath}
            onOpenFile={onOpenFile}
            onOpenUrl={onOpenUrl}
            onOpenDiff={onOpenDiff}
          />
        )}
      </div>
    </div>
  );
});
