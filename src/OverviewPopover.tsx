import { useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import type { Chat } from "./chat";
import type { Status } from "./git";
import {
  collectOverviewTasks,
  countActiveOverviewTasks,
  type OverviewSummary,
  type OverviewTask,
} from "./overview";
import type { ActivityStatusKey } from "./locales/en";
import "./overview.css";

type Props = {
  chat: Chat | undefined;
  gitStatus: Status | null | undefined;
  noProject: boolean;
  canStopTurn: boolean;
  onStopTurn: () => void;
  onOpenGit: () => void;
  onOpenFiles: () => void;
  onLocateActivity: (activityId: string) => void;
};

function formatElapsed(ms: number, s: ReturnType<typeof useStrings>): string {
  if (ms < 1000) return s.reply.underOneSec;
  const seconds = Math.max(0, Math.floor(ms / 1000));
  return seconds >= 60
    ? s.reply.durationMinSec(Math.floor(seconds / 60), seconds % 60)
    : s.reply.durationSec(seconds);
}

function LiveDuration({
  start,
  duration,
  tick = true,
}: {
  start?: number;
  duration?: number;
  tick?: boolean;
}) {
  const s = useStrings();
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!tick || duration != null || start == null) return;
    setNow(Date.now());
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, [tick, duration, start]);
  if (duration != null) return <span>{formatElapsed(duration, s)}</span>;
  if (start != null) return <span>{formatElapsed(Math.max(0, now - start), s)}</span>;
  return null;
}

function taskIcon(task: OverviewTask): string {
  if (task.category === "subAgent") return "subagent";
  if (task.category === "wait") return "clock";
  return "term";
}

function statusTone(status: string, active: boolean): string {
  if (active) return "live";
  if (status === "failed" || status === "errored" || status === "declined") return "err";
  if (status === "stopped" || status === "interrupted" || status === "unknown") return "warn";
  return "done";
}

export function OverviewPopover({
  chat,
  gitStatus,
  noProject,
  canStopTurn,
  onStopTurn,
  onOpenGit,
  onOpenFiles,
  onLocateActivity,
}: Props) {
  const s = useStrings();
  const [open, setOpen] = useState(false);
  const [tasksOpen, setTasksOpen] = useState(true);
  const [onlyActive, setOnlyActive] = useState(false);
  const [expandedKey, setExpandedKey] = useState<string | null>(null);
  const [hiddenByChat, setHiddenByChat] = useState<Record<string, string[]>>({});
  const [menuOpen, setMenuOpen] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const wrapRef = useRef<HTMLDivElement>(null);

  const chatId = chat?.id ?? "";
  useEffect(() => {
    setExpandedKey(null);
    setMenuOpen(false);
  }, [chatId]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current != null) clearTimeout(copyTimerRef.current);
    };
  }, []);

  const hiddenSet = useMemo(
    () => new Set(hiddenByChat[chatId] ?? []),
    [hiddenByChat, chatId],
  );
  const summary = useMemo<OverviewSummary>(() => {
    if (!open) {
      return {
        tasks: [],
        activeCount: countActiveOverviewTasks(chat, hiddenSet),
      };
    }
    return collectOverviewTasks(chat, hiddenSet);
  }, [open, chat, hiddenSet]);
  const displayedTasks = useMemo(
    () => (onlyActive ? summary.tasks.filter((t) => t.active) : summary.tasks),
    [onlyActive, summary.tasks],
  );
  const finishedCount = summary.tasks.length - summary.activeCount;
  const gitFileCount = gitStatus?.files.length ?? 0;
  const gitHasConflicts = Boolean(gitStatus?.files.some((f) => f.conflict));

  useEffect(() => {
    if (!open) {
      setMenuOpen(false);
      return;
    }
    const onPointerDown = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        if (menuOpen) setMenuOpen(false);
        else setOpen(false);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open, menuOpen]);

  const clearFinished = () => {
    const finishedKeys = summary.tasks.filter((t) => !t.active).map((t) => t.key);
    if (!finishedKeys.length || !chatId) return;
    setHiddenByChat((prev) => ({
      ...prev,
      [chatId]: Array.from(new Set([...(prev[chatId] ?? []), ...finishedKeys])),
    }));
    setMenuOpen(false);
  };

  const resetHidden = () => {
    if (!chatId) return;
    setHiddenByChat((prev) => {
      const next = { ...prev };
      delete next[chatId];
      return next;
    });
    setMenuOpen(false);
  };

  const copyDetail = async (task: OverviewTask) => {
    const text = [task.command, task.subAgent?.lastMessage, task.detail]
      .filter(Boolean)
      .join("\n");
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(task.key);
      if (copyTimerRef.current != null) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => {
        copyTimerRef.current = null;
        setCopiedKey((cur) => (cur === task.key ? null : cur));
      }, 1500);
    } catch {
      // Clipboard unavailable in restricted context
    }
  };

  const hasHidden = (hiddenByChat[chatId]?.length ?? 0) > 0;
  const badgeCount = summary.activeCount > 0 ? summary.activeCount : 0;

  return (
    <div className="overviewWrap" ref={wrapRef}>
      <button
        type="button"
        className={`tbIcon overviewTrigger${badgeCount > 0 ? " hasLive" : ""}`}
        title={s.overview.title}
        aria-label={
          badgeCount > 0
            ? s.overview.triggerActiveAria(badgeCount)
            : s.overview.title
        }
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => setOpen((v) => !v)}
      >
        <Icon name="overview" />
        {badgeCount > 0 && <span className="overviewBadge">{badgeCount}</span>}
      </button>

      <div
        className={`overviewPopover${open ? " open" : ""}`}
        role="dialog"
        aria-label={s.overview.title}
        aria-hidden={!open}
      >
          <div className="overviewHead">
            <span className="overviewHeading">{s.overview.title}</span>
            <div className="overviewHeadActions">
              <button
                type="button"
                className="overviewIconBtn"
                aria-label={s.overview.moreActions}
                aria-expanded={menuOpen}
                onClick={() => setMenuOpen((v) => !v)}
              >
                <Icon name="more" />
              </button>
              <div
                className={`overviewMenu${menuOpen ? " open" : ""}`}
                role="menu"
                aria-hidden={!menuOpen}
              >
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    setOnlyActive((v) => !v);
                    setMenuOpen(false);
                  }}
                >
                  <span>
                    {onlyActive
                      ? s.overview.showAllTasks
                      : s.overview.onlyActiveTasks}
                  </span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  disabled={finishedCount === 0}
                  onClick={clearFinished}
                >
                  <span>{s.overview.clearFinished}</span>
                </button>
                {hasHidden && (
                  <button
                    type="button"
                    role="menuitem"
                    onClick={resetHidden}
                  >
                    <span>{s.overview.restoreHidden}</span>
                  </button>
                )}
              </div>
            </div>
          </div>

          <div className="overviewNav">
            <button
              type="button"
              className="overviewNavItem"
              disabled={noProject}
              onClick={() => {
                onOpenGit();
                setOpen(false);
              }}
            >
              <Icon name="diff" />
              <span className="overviewNavLabel">{s.overview.review}</span>
              {gitHasConflicts ? (
                <span className="overviewNavMeta err">
                  {s.overview.gitConflicts}
                </span>
              ) : gitFileCount > 0 ? (
                <span className="overviewNavMeta">
                  {s.overview.gitChanges(gitFileCount)}
                </span>
              ) : null}
            </button>
            <button
              type="button"
              className="overviewNavItem"
              disabled={noProject}
              onClick={() => {
                onOpenFiles();
                setOpen(false);
              }}
            >
              <Icon name="file" />
              <span className="overviewNavLabel">{s.overview.files}</span>
            </button>
          </div>

          <div className="overviewSection">
            <button
              type="button"
              className="overviewSectionToggle"
              aria-expanded={tasksOpen}
              onClick={() => setTasksOpen((v) => !v)}
            >
              <span className="overviewSectionLabel">{s.overview.tasks}</span>
              <span
                className={`overviewCount${summary.activeCount > 0 ? " live" : ""}`}
              >
                {summary.activeCount > 0
                  ? `${summary.activeCount}/${summary.tasks.length}`
                  : summary.tasks.length}
              </span>
              <span className={`overviewChevron${tasksOpen ? " open" : ""}`}>
                <Icon name="right" />
              </span>
              {onlyActive && (
                <span className="overviewFilterPill">
                  {s.overview.activeOnlyBadge}
                </span>
              )}
            </button>

            <div
              className={`overviewCollapse${tasksOpen ? " open" : ""}`}
              aria-hidden={!tasksOpen}
            >
              <div className="overviewCollapseInner">
                <div className="overviewTaskList">
                {displayedTasks.length === 0 ? (
                  <div className="overviewEmpty">
                    {onlyActive
                      ? s.overview.noActiveTasks
                      : s.overview.emptyTasks}
                  </div>
                ) : (
                  displayedTasks.map((task) => {
                    const expanded = expandedKey === task.key;
                    const displayTitle =
                      task.kind === "collabAgentToolCall"
                        ? (s.subAgentTools as Record<string, string>)[
                            task.toolName || task.title
                          ] ?? task.title
                        : task.kind === "sleep"
                          ? s.activityKinds.sleep
                          : task.title;
                    const statusLabel =
                      s.activityStatuses[task.status as ActivityStatusKey] ??
                      task.status;
                    const tone = statusTone(task.status, task.active);
                    const hasDetail = Boolean(
                      task.command ||
                        task.detail ||
                        task.subAgent?.lastMessage ||
                        task.subAgent?.path,
                    );
                    return (
                      <div
                        key={task.key}
                        className={`overviewTask${expanded ? " expanded" : ""}`}
                      >
                        <button
                          type="button"
                          className="overviewTaskRow"
                          aria-expanded={expanded}
                          onClick={() =>
                            setExpandedKey((cur) =>
                              cur === task.key ? null : task.key,
                            )
                          }
                        >
                          <span className={`overviewTaskIcon ${tone}`}>
                            <Icon name={taskIcon(task)} />
                          </span>
                          <span className="overviewTaskMain">
                            <span className="overviewTaskTitle clip" title={displayTitle}>
                              {displayTitle}
                            </span>
                            <span className="overviewTaskSub clip">
                              <span className={`overviewStatusText ${tone}`}>
                                {statusLabel}
                              </span>
                              {(task.start != null || task.duration != null) && (
                                <>
                                  <span> · </span>
                                  <LiveDuration
                                    start={task.start}
                                    duration={task.active ? undefined : task.duration}
                                    tick={open && tasksOpen && task.active}
                                  />
                                </>
                              )}
                              {task.exit != null && (
                                <span> · {s.reply.exitCode(task.exit)}</span>
                              )}
                            </span>
                          </span>
                          <Icon name={expanded ? "down" : "right"} />
                        </button>

                        {expanded && (
                          <div className="overviewTaskDetail">
                            {task.subtitle && (
                              <div className="overviewMetaLine">{task.subtitle}</div>
                            )}
                            {task.subAgent?.lastMessage && (
                              <pre className="overviewDetailPre">
                                {task.subAgent.lastMessage}
                              </pre>
                            )}
                            {(task.command || task.detail) && (
                              <pre className="overviewDetailPre">
                                {[
                                  task.command,
                                  task.truncated
                                    ? [s.chat.truncatedTail, task.detail]
                                        .filter(Boolean)
                                        .join("\n")
                                    : task.detail,
                                ]
                                  .filter(Boolean)
                                  .join("\n")}
                              </pre>
                            )}
                            <div className="overviewTaskActions">
                              {task.locatable && (
                                <button
                                  type="button"
                                  className="overviewActBtn"
                                  onClick={() => {
                                    onLocateActivity(task.id);
                                    setOpen(false);
                                  }}
                                >
                                  {s.overview.locateInChat}
                                </button>
                              )}
                              {hasDetail && (
                                <button
                                  type="button"
                                  className="overviewActBtn"
                                  onClick={() => void copyDetail(task)}
                                >
                                  {copiedKey === task.key
                                    ? s.common.copied
                                    : s.overview.copyOutput}
                                </button>
                              )}
                              {task.active && canStopTurn && (
                                <button
                                  type="button"
                                  className="overviewActBtn danger"
                                  onClick={() => {
                                    onStopTurn();
                                    setOpen(false);
                                  }}
                                >
                                  {s.overview.stopTurn}
                                </button>
                              )}
                            </div>
                          </div>
                        )}
                      </div>
                    );
                  })
                )}
                </div>
              </div>
            </div>
          </div>
      </div>
    </div>
  );
}
