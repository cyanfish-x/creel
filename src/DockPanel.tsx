import { useRef, useState } from "react";
import { Icon } from "./Icon";
import { useTheme } from "./ThemeRoot";
import { useStrings } from "./i18n";
import { GitPanel } from "./GitPanel";
import { FileTab } from "./FileTab";
import { DiffTab } from "./DiffTab";
import { BrowserPane, useBrowserHost } from "./BrowserPane";
import { TerminalTab } from "./TerminalTab";
import { SubAgentTab } from "./SubAgentTab";
import type { Chat } from "./chat";
import type { OpenDiffFn } from "./Reply";
import type { Status } from "./git";
import type { GitAutoFetchMode } from "./settings";
import {
  TAB_REGISTRY,
  activeTabId,
  closeTab,
  focusTab,
  isTabVisible,
  openEmptyFileTab,
  openFileTab,
  openGitTab,
  openBrowserTab,
  openTerminalTab,
  showNewTab,
  visibleTabs,
  type DockContext,
  type DockState,
  type DockTab,
  type TabKind,
} from "./dock";
import {
  normalizeAbsoluteFilePath,
  normalizeProjectRelPath,
} from "./fileRef";
import { dockCx, dockStyles } from "./dockStyles";

type Props = {
  state: DockState;
  setState: React.Dispatch<React.SetStateAction<DockState>>;
  ctx: DockContext;
  dockOpen?: boolean;
  noProject?: boolean;
  projectPath?: string;
  projectLabel: string;
  chat?: Chat;
  chatTitle: string;
  maximized: boolean;
  onShowChat: () => void;
  onLocateActivity?: (activityId: string) => void;
  onOpenDiff?: OpenDiffFn;
  activity: string;
  gitDrafts: Map<number, string>;
  gitStatus: Record<number, Status | null>;
  gitSync: number;
  gitAutoFetch?: GitAutoFetchMode;
  onGitStatus: (projectId: number, next: Status | null) => void;
  onGitDraft?: (projectId: number, text: string) => void;
  width?: number | null;
  onWidthChange?: (width: number | null) => void;
  fileTreeWidth?: number | null;
  onFileTreeWidthChange?: (width: number | null) => void;
  onRequestOpenFileSearch?: () => void;
  close: () => void;
};

export function DockPanel({
  state,
  setState,
  ctx,
  dockOpen = true,
  noProject = false,
  projectPath,
  projectLabel,
  chat,
  chatTitle,
  maximized,
  onShowChat,
  onLocateActivity,
  onOpenDiff,
  activity,
  gitDrafts,
  gitStatus,
  gitSync,
  gitAutoFetch,
  onGitStatus,
  onGitDraft,
  width,
  onWidthChange,
  fileTreeWidth = null,
  onFileTreeWidthChange,
  onRequestOpenFileSearch,
  close,
}: Props) {
  const { mode } = useTheme();
  const panelRef = useRef<HTMLDivElement>(null);
  const drag = useRef({ x: 0, width: 0 });
  const [resizing, setResizing] = useState(false);
  const s = useStrings();

  const tabs = visibleTabs(state, ctx);
  const currentId = activeTabId(state, ctx);
  const browser = useBrowserHost(state, setState, ctx, dockOpen ? currentId : null);
  const recentFiles = state.recentFiles[ctx.projectId] ?? [];

  function launch(kind: TabKind) {
    if (kind === "git") {
      setState((prev) => openGitTab(prev, ctx));
    } else if (kind === "file") {
      setState((prev) => openEmptyFileTab(prev, ctx, s.openFile.label));
    } else if (kind === "browser") {
      setState((prev) => openBrowserTab(prev, ctx));
    } else if (kind === "terminal") {
      setState((prev) => openTerminalTab(prev, ctx));
    }
  }

  function tabTitle(tab: DockTab): string {
    if (tab.kind === "browser") return browser.pages[tab.id]?.title || s.dock.tabs.browser.label;
    return tab.kind === "terminal"
      ? s.dock.terminalTitle(tab.payload.seq)
      : tab.title;
  }

  function tabIcon(tab: DockTab): string {
    if (tab.kind === "browser") return "globe";
    if (tab.kind === "git") return "git";
    if (tab.kind === "diff") return "diff";
    if (tab.kind === "terminal") return "term";
    if (tab.kind === "subagent") return "subagent";
    return "file";
  }

  const hasPendingSubAgentApproval = (taskId?: string): boolean => {
    if (!chat) return false;
    const pendingTaskApproval = (t: Chat["turns"][number]) =>
      (t.blocks ?? []).some(
        (b) =>
          typeof b !== "string" &&
          b.kind === "approval" &&
          b.approval &&
          !b.approval.outcome,
      );
    if (!taskId) return chat.turns.some(pendingTaskApproval);
    return chat.turns.some(
      (t) =>
        (t.blocks ?? []).some((b) => typeof b !== "string" && b.id === taskId) &&
        pendingTaskApproval(t),
    );
  };

  function handleOpenFile(
    relPath: string,
    line?: number,
    external?: boolean,
    replaceEmptyTabId?: string,
  ) {
    setState((prev) =>
      openFileTab(prev, ctx, relPath, line, external, replaceEmptyTabId),
    );
  }

  function handleOpenReplyFile(rawPath: string, line?: number) {
    const rel = projectPath
      ? normalizeProjectRelPath(rawPath, projectPath)
      : null;
    if (rel) {
      handleOpenFile(rel, line);
      return;
    }
    const abs = normalizeAbsoluteFilePath(rawPath);
    if (!abs) return;
    handleOpenFile(abs, line, true);
  }

  function handleOpenUrl(url: string) {
    setState((prev) => openBrowserTab(prev, ctx, url));
  }

  const gitChangeCount = gitStatus[ctx.projectId]?.files.length ?? 0;

  return (
    <div
      className="gitDock"
      ref={panelRef}
      style={
        width
          ? ({ "--width": `${width}px` } as React.CSSProperties)
          : undefined
      }
    >
      <div
        className={resizing ? "gGrip active" : "gGrip"}
        role="separator"
        aria-orientation="vertical"
        aria-label={s.dock.resizeAria}
        onDoubleClick={() => {
          panelRef.current?.style.removeProperty("--width");
          onWidthChange?.(null);
        }}
        onPointerDown={(e) => {
          if (e.button !== 0 || !panelRef.current) return;
          drag.current = { x: e.clientX, width: panelRef.current.offsetWidth };
          e.preventDefault();
          e.currentTarget.setPointerCapture(e.pointerId);
          setResizing(true);
        }}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId)) {
            panelRef.current?.style.setProperty(
              "--width",
              `${Math.round(drag.current.width + drag.current.x - e.clientX)}px`,
            );
          }
        }}
        onPointerUp={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId)) {
            e.currentTarget.releasePointerCapture(e.pointerId);
            if (e.clientX !== drag.current.x && panelRef.current) {
              panelRef.current.style.setProperty(
                "--width",
                `${Math.round(drag.current.width + drag.current.x - e.clientX)}px`,
              );
              // 使用经过 CSS clamp 约束后的实际渲染宽度落盘，避免拖超窗口上限后保存过大值。
              const next = Math.round(panelRef.current.offsetWidth);
              panelRef.current.style.setProperty("--width", `${next}px`);
              if (next !== drag.current.width) onWidthChange?.(next);
            }
          }
          setResizing(false);
        }}
        onPointerCancel={() => {
          if (width) panelRef.current?.style.setProperty("--width", width + "px");
          else panelRef.current?.style.removeProperty("--width");
          setResizing(false);
        }}
      />

      <div className={dockCx("dockTabBar")}>
        {maximized && (
          <>
            <button
              type="button"
              className={dockCx("dockChatTab")}
              title={s.dock.returnToChat(chatTitle)}
              aria-label={s.dock.returnToChatAria(chatTitle)}
              onClick={onShowChat}
            >
              <Icon name="chat" />
              <span className={dockCx("dockTabTitle")}>{chatTitle}</span>
            </button>
            <span className={dockCx("dockTabDivider")} aria-hidden="true" />
          </>
        )}
        <div className={dockCx("dockTabs")} role="tablist" aria-label={s.dock.tabsAria}>
          {tabs.map((tab) => {
            const isActive = tab.id === currentId;
            const title = tabTitle(tab);
            return (
              <div
                key={tab.id}
                role="tab"
                aria-selected={isActive}
                className={dockCx(isActive ? "dockTab active" : "dockTab")}
                title={
                  tab.kind === "file"
                    ? tab.payload.path
                    : tab.kind === "diff"
                      ? s.dock.diffTitleSuffix(tab.payload.path)
                      : title
                }
                onClick={() => setState((prev) => focusTab(prev, ctx, tab.id))}
                onAuxClick={(e) => {
                  if (e.button === 1) {
                    e.preventDefault();
                    setState((prev) => closeTab(prev, ctx, tab.id));
                  }
                }}
              >
                <Icon name={tabIcon(tab)} />
                <span className={dockCx("dockTabTitle")}>{title}</span>
                {tab.kind === "git" && gitChangeCount > 0 && (
                  <span className={dockCx("dockTabBadge")}>{gitChangeCount}</span>
                )}
                {tab.kind === "diff" && (
                  <span className={dockCx("dockTabBadge")}>{s.dock.diffBadge}</span>
                )}
                <button
                  type="button"
                  className={dockCx("dockTabClose")}
                  title={s.dock.closeTab(title)}
                  aria-label={s.dock.closeTab(title)}
                  onClick={(e) => {
                    e.stopPropagation();
                    setState((prev) => closeTab(prev, ctx, tab.id));
                  }}
                >
                  <Icon name="x" />
                </button>
              </div>
            );
          })}
        </div>
        <button
          type="button"
          className={dockCx(currentId === null ? "dockAddBtn active" : "dockAddBtn")}
          title={s.dock.newTab}
          aria-label={s.dock.newTab}
          aria-pressed={currentId === null}
          onClick={() => setState((prev) => showNewTab(prev, ctx))}
        >
          <Icon name="plus" />
        </button>
      </div>

      <div className={dockCx("dockContent")}>
        {tabs
          .filter(
            (t): t is Exclude<DockTab, { kind: "terminal" | "browser" | "subagent" }> =>
              t.kind !== "terminal" && t.kind !== "browser" && t.kind !== "subagent",
          )
          .map((tab) => {
            const isActive = tab.id === currentId;
            return (
              <div
                key={tab.id}
                className={dockCx("dockPane")}
                hidden={!isActive}
                role="tabpanel"
              >
                {tab.kind === "git" ? (
                  <GitPanel
                    project={ctx.projectId}
                    drafts={gitDrafts}
                    activity={activity}
                    active={dockOpen && isActive}
                    autoFetchMode={gitAutoFetch}
                    syncKey={gitSync}
                    onStatus={(next) => onGitStatus(ctx.projectId, next)}
                    onDraftChange={onGitDraft}
                    close={close}
                  />
                ) : tab.kind === "diff" ? (
                  <DiffTab
                    payload={tab.payload}
                    projectLabel={projectLabel}
                    onOpenFile={handleOpenFile}
                  />
                ) : (
                  <FileTab
                    active={isActive}
                    projectId={tab.payload.projectId}
                    projectLabel={projectLabel}
                    path={tab.payload.path}
                    external={tab.payload.external}
                    displayName={tab.payload.displayName}
                    jumpTo={tab.payload.jumpTo}
                    dark={mode === "dark"}
                    recentFiles={recentFiles}
                    treeWidth={fileTreeWidth}
                    onTreeWidthChange={onFileTreeWidthChange}
                    onRequestOpenFileSearch={onRequestOpenFileSearch}
                    onOpenFile={(relPath, line) =>
                      handleOpenFile(
                        relPath,
                        line,
                        undefined,
                        !tab.payload.path ? tab.id : undefined,
                      )
                    }
                  />
                )}
              </div>
            );
          })}

        {browser.tabs.map(tab => (
          <div key={tab.id} className={dockCx("dockPane")} hidden={currentId !== tab.id} role="tabpanel">
            <BrowserPane tab={tab} active={!!dockOpen && currentId === tab.id}
              page={browser.pages[tab.id]} send={browser.send} />
          </div>
        ))}

        {state.tabs
          .filter(
            (t): t is Extract<DockTab, { kind: "subagent" }> =>
              t.kind === "subagent",
          )
          .map((tab) => {
            const isVisible = isTabVisible(tab, ctx) && tab.id === currentId;
            return (
              <div
                key={tab.id}
                className={dockCx("dockPane")}
                hidden={!isVisible}
                role="tabpanel"
              >
                <SubAgentTab
                  payload={tab.payload}
                  title={tab.title}
                  active={dockOpen && isVisible}
                  projectPath={projectPath}
                  hasPendingApproval={
                    tab.payload.parentChatId === ctx.chatId &&
                    hasPendingSubAgentApproval(tab.payload.taskId)
                  }
                  onLocateInChat={
                    tab.payload.taskId && onLocateActivity
                      ? () => {
                          if (maximized) onShowChat();
                          onLocateActivity(tab.payload.taskId!);
                        }
                      : undefined
                  }
                  onOpenFile={handleOpenReplyFile}
                  onOpenUrl={handleOpenUrl}
                  onOpenDiff={onOpenDiff}
                />
              </div>
            );
          })}

        {state.tabs
          .filter(
            (t): t is Extract<DockTab, { kind: "terminal" }> =>
              t.kind === "terminal",
          )
          .map((tab) => {
            const isVisible = isTabVisible(tab, ctx) && tab.id === currentId;
            return (
              <div
                key={tab.id}
                className={dockCx("dockPane")}
                hidden={!isVisible}
                role="tabpanel"
              >
                <TerminalTab
                  active={dockOpen && isVisible}
                  projectId={tab.payload.projectId}
                />
              </div>
            );
          })}

        {currentId === null && (
          <div className={dockCx("dockLauncher")}>
            <p className={dockCx("dockLauncherTitle")}>{s.dock.openTabTitle}</p>
            {TAB_REGISTRY.filter(
              (entry) => !noProject || (entry.kind !== "git" && entry.kind !== "file"),
            ).map((entry) => {
              const meta = s.dock.tabs[entry.kind];
              return (
                <button
                  key={entry.kind}
                  type="button"
                  className={dockCx("dockLauncherItem")}
                  onClick={() => launch(entry.kind)}
                >
                  <Icon name={entry.icon} />
                  <span className={dockCx("dockLauncherText")}>
                    <strong>{meta.label}</strong>
                    <small>{meta.description}</small>
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
