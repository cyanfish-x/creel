import { useRef, useState } from "react";
import { Icon } from "./Icon";
import { GitPanel } from "./GitPanel";
import { FileTab } from "./FileTab";
import { OpenFileDialog } from "./OpenFileDialog";
import type { Status } from "./git";
import {
  TAB_REGISTRY,
  activeTabId,
  closeTab,
  focusTab,
  openFileTab,
  openGitTab,
  showNewTab,
  visibleTabs,
  type DockContext,
  type DockState,
  type TabKind,
} from "./dock";
import "./dock.css";

type Props = {
  state: DockState;
  setState: React.Dispatch<React.SetStateAction<DockState>>;
  ctx: DockContext;
  projectLabel: string;
  dark: boolean;
  activity: string;
  gitDrafts: Map<number, string>;
  gitStatus: Record<number, Status | null>;
  gitSync: number;
  onGitStatus: (projectId: number, next: Status | null) => void;
  close: () => void;
};

export function DockPanel({
  state,
  setState,
  ctx,
  projectLabel,
  dark,
  activity,
  gitDrafts,
  gitStatus,
  gitSync,
  onGitStatus,
  close,
}: Props) {
  const panelRef = useRef<HTMLDivElement>(null);
  const [openFileOpen, setOpenFileOpen] = useState(false);

  const tabs = visibleTabs(state, ctx);
  const currentId = activeTabId(state, ctx);
  const recentFiles = state.recentFiles[ctx.projectId] ?? [];

  function launch(kind: TabKind) {
    if (kind === "git") {
      setState((prev) => openGitTab(prev, ctx));
    } else if (kind === "file") {
      setOpenFileOpen(true);
    }
  }

  function handleOpenFile(relPath: string) {
    setState((prev) => openFileTab(prev, ctx, relPath));
  }

  const gitChangeCount = gitStatus[ctx.projectId]?.files.length ?? 0;

  return (
    <div className="gitDock" ref={panelRef}>
      <div
        className="gGrip"
        onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId)) {
            panelRef.current?.style.setProperty(
              "--width",
              innerWidth - e.clientX + "px",
            );
          }
        }}
      />

      <div className="dockTabBar">
        <div className="dockTabs" role="tablist" aria-label="右侧栏标签页">
          {tabs.map((tab) => {
            const isActive = tab.id === currentId;
            return (
              <div
                key={tab.id}
                role="tab"
                aria-selected={isActive}
                className={isActive ? "dockTab active" : "dockTab"}
                title={tab.kind === "file" ? tab.payload.path : tab.title}
                onClick={() => setState((prev) => focusTab(prev, ctx, tab.id))}
                onAuxClick={(e) => {
                  if (e.button === 1) {
                    e.preventDefault();
                    setState((prev) => closeTab(prev, ctx, tab.id));
                  }
                }}
              >
                <Icon name={tab.kind === "git" ? "git" : "file"} />
                <span className="dockTabTitle">{tab.title}</span>
                {tab.kind === "git" && gitChangeCount > 0 && (
                  <span className="dockTabBadge">{gitChangeCount}</span>
                )}
                <button
                  type="button"
                  className="dockTabClose"
                  title={`关闭 ${tab.title}`}
                  aria-label={`关闭 ${tab.title}`}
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
          className={currentId === null ? "dockAddBtn active" : "dockAddBtn"}
          title="新建标签页"
          aria-label="新建标签页"
          aria-pressed={currentId === null}
          onClick={() => setState((prev) => showNewTab(prev, ctx))}
        >
          <Icon name="plus" />
        </button>
      </div>

      <div className="dockContent">
        {tabs.map((tab) => {
          const isActive = tab.id === currentId;
          return (
            <div
              key={tab.id}
              className="dockPane"
              hidden={!isActive}
              role="tabpanel"
            >
              {tab.kind === "git" ? (
                <GitPanel
                  project={ctx.projectId}
                  drafts={gitDrafts}
                  activity={activity}
                  syncKey={gitSync}
                  onStatus={(next) => onGitStatus(ctx.projectId, next)}
                  close={close}
                />
              ) : (
                <FileTab
                  active={isActive}
                  projectId={tab.payload.projectId}
                  projectLabel={projectLabel}
                  path={tab.payload.path}
                  dark={dark}
                  onOpenFile={handleOpenFile}
                />
              )}
            </div>
          );
        })}

        {currentId === null && (
          <div className="dockLauncher">
            <p className="dockLauncherTitle">打开标签页</p>
            {TAB_REGISTRY.map((entry) => (
              <button
                key={entry.kind}
                type="button"
                className="dockLauncherItem"
                onClick={() => launch(entry.kind)}
              >
                <Icon name={entry.icon} />
                <span className="dockLauncherText">
                  <strong>{entry.label}</strong>
                  <small>{entry.description}</small>
                </span>
              </button>
            ))}
          </div>
        )}
      </div>

      <OpenFileDialog
        open={openFileOpen}
        projectId={ctx.projectId}
        recentFiles={recentFiles}
        onPick={handleOpenFile}
        onClose={() => setOpenFileOpen(false)}
      />
    </div>
  );
}
