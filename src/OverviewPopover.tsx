import { useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import type { Chat, StepStatus } from "./chat";
import type { Status } from "./git";
import {
  collectOverviewTasks,
  countActiveOverviewTasks,
  latestStepPlan,
  readOverviewPrefs,
  writeOverviewPrefs,
  type OverviewPrefs,
  type OverviewSummary,
  type OverviewTask,
} from "./overview";
import type { ActivityStatusKey } from "./locales/en";
import { canInspectSubAgent } from "./subagent";
import styles from "./overview.module.css";

type Props = {
  open: boolean;
  setOpen: (open: boolean) => void;
  onToggle: () => void;
  chat: Chat | undefined;
  gitStatus: Status | null | undefined;
  noProject: boolean;
  canStopTurn: boolean;
  onStopTurn: () => void;
  onOpenGit: () => void;
  onOpenFiles: () => void;
  onOpenTerminal: () => void;
  onOpenSubAgent?: (task: OverviewTask) => void;
  onLocateActivity: (activityId: string) => void;
  onLocateTurn?: (turnIndex: number) => void;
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

function stepStatusIcon(status: StepStatus) {
  switch (status) {
    case "completed":
      return <Icon name="check" />;
    case "in_progress":
      return <span className={`${styles.overviewStepDot} ${styles.active}`} aria-hidden="true" />;
    case "failed":
      return <Icon name="x" />;
    case "skipped":
    case "stopped":
      return <Icon name="minus" />;
    default:
      return <span className={styles.overviewStepDot} aria-hidden="true" />;
  }
}

export function OverviewPopover({
  open,
  setOpen,
  onToggle,
  chat,
  gitStatus,
  noProject,
  canStopTurn,
  onStopTurn,
  onOpenGit,
  onOpenFiles,
  onOpenTerminal,
  onOpenSubAgent,
  onLocateActivity,
  onLocateTurn,
}: Props) {
  const s = useStrings();
  const [prefs, setPrefs] = useState<OverviewPrefs>(() => readOverviewPrefs());
  const [autoExpandedTasks, setAutoExpandedTasks] = useState(false);
  const [onlyActive, setOnlyActive] = useState(false);
  const [expandedKey, setExpandedKey] = useState<string | null>(null);
  const [hiddenByChat, setHiddenByChat] = useState<Record<string, string[]>>({});
  const [menuOpen, setMenuOpen] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const autoOpenedPlanKeysRef = useRef<Set<string>>(new Set());
  const wrapRef = useRef<HTMLDivElement>(null);

  const chatId = chat?.id ?? "";
  useEffect(() => {
    setExpandedKey(null);
    setMenuOpen(false);
    setAutoExpandedTasks(false);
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
  const stepInfo = useMemo(() => latestStepPlan(chat), [chat]);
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
  const stepsOpen = prefs.stepsOpen ?? true;
  const tasksOpen = prefs.tasksOpen ?? autoExpandedTasks;

  // 当前前台实时轮次首次出现多步骤清单时自动打开概览面板一次，手动关闭后本轮不再复弹。
  useEffect(() => {
    if (!chatId || !stepInfo || !stepInfo.live) return;
    const key = `${chatId}:${stepInfo.turnIndex}`;
    if (autoOpenedPlanKeysRef.current.has(key)) return;
    autoOpenedPlanKeysRef.current.add(key);
    setOpen(true);
  }, [chatId, stepInfo, setOpen]);

  // 概览打开且存在活跃后台任务时，若用户未显式保存偏好则自动展开后台任务分区一次。
  useEffect(() => {
    if (!open || prefs.tasksOpen !== undefined) return;
    if (summary.activeCount > 0 && !autoExpandedTasks) {
      setAutoExpandedTasks(true);
    }
  }, [open, prefs.tasksOpen, summary.activeCount, autoExpandedTasks]);

  const toggleSteps = () => {
    setPrefs((prev) => {
      const next = { ...prev, stepsOpen: !(prev.stepsOpen ?? true) };
      writeOverviewPrefs(next);
      return next;
    });
  };

  const toggleTasks = () => {
    setPrefs((prev) => {
      const current = prev.tasksOpen ?? autoExpandedTasks;
      const next = { ...prev, tasksOpen: !current };
      writeOverviewPrefs(next);
      return next;
    });
  };

  // 非模态：不因点击外部关闭，仅支持手动切换、导航跳转或按 Esc 关闭。
  useEffect(() => {
    if (!open) {
      setMenuOpen(false);
      return;
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        if (menuOpen) setMenuOpen(false);
        else setOpen(false);
      }
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open, menuOpen, setOpen]);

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
  const hasLiveSteps = Boolean(
    stepInfo?.live && stepInfo.plan.steps.some((st) => st.status === "in_progress"),
  );
  const doneSteps = stepInfo
    ? stepInfo.plan.steps.filter((st) => st.status === "completed").length
    : 0;

  return (
    <div className={`${styles.overviewWrap} overviewWrap`} ref={wrapRef}>
      <button
        type="button"
        className={`tbIcon ${styles.overviewTrigger} overviewTrigger${badgeCount > 0 || hasLiveSteps ? ` ${styles.hasLive}` : ""}`}
        title={s.overview.title}
        aria-label={
          badgeCount > 0
            ? s.overview.triggerActiveAria(badgeCount)
            : s.overview.title
        }
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={onToggle}
      >
        <Icon name="overview" />
        {badgeCount > 0 && <span className={styles.overviewBadge}>{badgeCount}</span>}
      </button>

      <div
        className={`${styles.overviewPopover} overviewPopover${open ? ` ${styles.open} open` : ""}`}
        role="dialog"
        aria-label={s.overview.title}
        aria-hidden={!open}
      >
          <div className={styles.overviewHead}>
            <span className={styles.overviewHeading}>{s.overview.title}</span>
            <div className={styles.overviewHeadActions}>
              <button
                type="button"
                className={styles.overviewIconBtn}
                aria-label={s.overview.moreActions}
                aria-expanded={menuOpen}
                onClick={() => setMenuOpen((v) => !v)}
              >
                <Icon name="more" />
              </button>
              <div
                className={`${styles.overviewMenu}${menuOpen ? ` ${styles.open}` : ""}`}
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

          <div className={`${styles.overviewBody} overviewBody`}>
            <div className={styles.overviewNav}>
            <button
              type="button"
              className={`${styles.overviewNavItem} overviewNavItem`}
              disabled={noProject}
              onClick={() => {
                onOpenGit();
                setOpen(false);
              }}
            >
              <Icon name="diff" />
              <span className={styles.overviewNavLabel}>{s.overview.review}</span>
              {gitHasConflicts ? (
                <span className={`${styles.overviewNavMeta} ${styles.err}`}>
                  {s.overview.gitConflicts}
                </span>
              ) : gitFileCount > 0 ? (
                <span className={styles.overviewNavMeta}>
                  {s.overview.gitChanges(gitFileCount)}
                </span>
              ) : null}
            </button>
            <button
              type="button"
              className={`${styles.overviewNavItem} overviewNavItem`}
              disabled={noProject}
              onClick={() => {
                onOpenFiles();
                setOpen(false);
              }}
            >
              <Icon name="file" />
              <span className={styles.overviewNavLabel}>{s.overview.files}</span>
            </button>
            <button
              type="button"
              className={`${styles.overviewNavItem} overviewNavItem`}
              onClick={() => {
                onOpenTerminal();
                setOpen(false);
              }}
            >
              <Icon name="term" />
              <span className={styles.overviewNavLabel}>{s.overview.terminal}</span>
            </button>
          </div>

          {stepInfo && (
            <div className={styles.overviewSection}>
              <button
                type="button"
                className={styles.overviewSectionToggle}
                aria-expanded={stepsOpen}
                onClick={toggleSteps}
              >
                <span className={styles.overviewSectionLabel}>{s.overview.steps}</span>
                <span className={`${styles.overviewCount}${hasLiveSteps ? ` ${styles.live}` : ""}`}>
                  {doneSteps}/{stepInfo.plan.steps.length}
                </span>
                <span className={`${styles.overviewChevron}${stepsOpen ? ` ${styles.open}` : ""}`}>
                  <Icon name="right" />
                </span>
              </button>

              <div
                className={`${styles.overviewCollapse}${stepsOpen ? ` ${styles.open}` : ""}`}
                aria-hidden={!stepsOpen}
              >
                <div className={styles.overviewCollapseInner}>
                  <div className={styles.overviewStepList}>
                    {stepInfo.plan.explanation && (
                      <div className={styles.overviewStepExplanation}>
                        {stepInfo.plan.explanation}
                      </div>
                    )}
                    <ol className={styles.overviewSteps}>
                      {stepInfo.plan.steps.map((st, idx) => (
                        <li key={idx} className={`${styles.overviewStepItem}${styles[st.status] ? ` ${styles[st.status]}` : ""}`}>
                          <button
                            type="button"
                            className={styles.overviewStepBtn}
                            onClick={() => {
                              if (st.anchorId) {
                                onLocateActivity(st.anchorId);
                              } else {
                                onLocateTurn?.(stepInfo.turnIndex);
                              }
                            }}
                          >
                            <span className={styles.overviewStepIcon}>
                              {stepStatusIcon(st.status)}
                            </span>
                            <span className={styles.overviewStepTitle}>{st.title}</span>
                          </button>
                        </li>
                      ))}
                    </ol>
                  </div>
                </div>
              </div>
            </div>
          )}

          <div className={styles.overviewSection}>
            <button
              type="button"
              className={styles.overviewSectionToggle}
              aria-expanded={tasksOpen}
              onClick={toggleTasks}
            >
              <span className={styles.overviewSectionLabel}>{s.overview.tasks}</span>
              <span
                className={`${styles.overviewCount}${summary.activeCount > 0 ? ` ${styles.live}` : ""}`}
              >
                {summary.activeCount > 0
                  ? `${summary.activeCount}/${summary.tasks.length}`
                  : summary.tasks.length}
              </span>
              <span className={`${styles.overviewChevron}${tasksOpen ? ` ${styles.open}` : ""}`}>
                <Icon name="right" />
              </span>
              {onlyActive && (
                <span className={styles.overviewFilterPill}>
                  {s.overview.activeOnlyBadge}
                </span>
              )}
            </button>

            <div
              className={`${styles.overviewCollapse}${tasksOpen ? ` ${styles.open}` : ""}`}
              aria-hidden={!tasksOpen}
            >
              <div className={styles.overviewCollapseInner}>
                <div className={styles.overviewTaskList}>
                {displayedTasks.length === 0 ? (
                  <div className={styles.overviewEmpty}>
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
                    const inspectable =
                      task.category === "subAgent" &&
                      Boolean(onOpenSubAgent) &&
                      canInspectSubAgent(chat?.agent, task.subAgent?.threadId);
                    return (
                      <div
                        key={task.key}
                        className={`${styles.overviewTask}${expanded ? ` ${styles.expanded}` : ""}`}
                      >
                        <div className={styles.overviewTaskHeader}>
                          <button
                            type="button"
                            className={styles.overviewTaskRow}
                            aria-expanded={expanded}
                            onClick={() =>
                              setExpandedKey((cur) =>
                                cur === task.key ? null : task.key,
                              )
                            }
                          >
                            <span className={`${styles.overviewTaskIcon}${styles[tone] ? ` ${styles[tone]}` : ""}`}>
                              <Icon name={taskIcon(task)} />
                            </span>
                            <span className={styles.overviewTaskMain}>
                              <span className={`${styles.overviewTaskTitle} clip`} title={displayTitle}>
                                {displayTitle}
                              </span>
                              <span className={`${styles.overviewTaskSub} clip`}>
                                <span className={`${styles.overviewStatusText} overviewStatusText${tone === "live" ? ` ${styles.live} live` : styles[tone] ? ` ${styles[tone]}` : ""}`}>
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
                          {inspectable && (
                            <button
                              type="button"
                              className={styles.overviewInspectBtn}
                              title={s.overview.viewProcess}
                              aria-label={s.overview.viewProcess}
                              onClick={(e) => {
                                e.stopPropagation();
                                onOpenSubAgent?.(task);
                                setOpen(false);
                              }}
                            >
                              <Icon name="panel" />
                            </button>
                          )}
                        </div>

                        {expanded && (
                          <div className={styles.overviewTaskDetail}>
                            {task.subtitle && (
                              <div className={styles.overviewMetaLine}>{task.subtitle}</div>
                            )}
                            {task.subAgent?.lastMessage && (
                              <pre className={styles.overviewDetailPre}>
                                {task.subAgent.lastMessage}
                              </pre>
                            )}
                            {(task.command || task.detail) && (
                              <pre className={styles.overviewDetailPre}>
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
                            <div className={styles.overviewTaskActions}>
                              {inspectable && (
                                <button
                                  type="button"
                                  className={`overviewActBtn ${styles.overviewActBtn}`}
                                  onClick={() => {
                                    onOpenSubAgent?.(task);
                                    setOpen(false);
                                  }}
                                >
                                  {s.overview.viewProcess}
                                </button>
                              )}
                              {task.locatable && (
                                <button
                                  type="button"
                                  className={`overviewActBtn ${styles.overviewActBtn}`}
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
                                  className={`overviewActBtn ${styles.overviewActBtn}`}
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
                                  className={`overviewActBtn danger ${styles.overviewActBtn}`}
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
    </div>
  );
}
