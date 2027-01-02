import { ContextMenu } from "./ContextMenu";
import { FileActions } from "./FileContextMenu";
import { useDesktopUpdate, startUpdateChecks } from "./desktopUpdate";
import { Icon } from "./Icon";
import { DockPanel } from "./DockPanel";
import { overviewBounds, overviewLayout } from "./overview";
import { OverviewPopover } from "./OverviewPopover";
import { installHoverScroll } from "./hoverScroll";
import {
  activeTabId,
  closeProjectTabs,
  initialDockState,
  openDiffTab,
  openEmptyFileTab,
  openBrowserTab,
  openFileTab,
  openGitTab,
  openSubAgentTab,
  openTerminalTab,
  visibleTabs,
} from "./dock";
import { ComposerInput, type ComposerInputHandle } from "./ComposerInput";
import {
  MAX_IMAGES_PER_TURN,
  deleteAttachment,
  imageSrc,
  saveAttachment,
  type ChatImage,
} from "./attachments";
import { ImageContextMenu } from "./ImageContextMenu";
import { useImageActions } from "./hooks/useImageActions";
import { ImageLightbox } from "./ImageLightbox";
import { baseName, revealFile, searchFiles } from "./fs";
import {
  normalizeAbsoluteFilePath,
  normalizeProjectRelPath,
  splitMentions,
} from "./fileRef";
import { BranchPicker } from "./BranchPicker";
import { git, type Status } from "./git";
import { MessageActions } from "./MessageActions";
import { Reply } from "./Reply";
import { TurnIndicator } from "./TurnIndicator";
import { ModelPicker } from "./ModelPicker";
import { UsagePopover } from "./UsagePopover";
import type { UsageSnapshot } from "./usage";
import { resolveMode, selectModel, trySelectModel, type Catalog } from "./models";
import { Select } from "./Select";
import mentionStyles from "./mention.module.css";
import { settingsCx } from "./settingsStyles";
import { dockCx } from "./dockStyles";
import {
  getAgentDescriptor,
  getAgentDisplayName,
  getAgentIds,
  getCreateTargets,
  splitCreateTargets,
  getPermissionModes,
  getProfileDescriptor,
  getRegisteredAgents,
  listenAgentsUpdated,
  loadRegisteredAgents,
  supportsStructuredSkillInput,
  type AgentDescriptor,
} from "./agents";
import { loadSettings, saveSettings, type Settings } from "./settings";
import {
  areBothCliUnavailable,
  hasAnyCliUpdate,
  cliInlineNotice,
  shouldRefreshEnvOnError,
} from "./cliEnv";
import { useCliEnv } from "./hooks/useCliEnv";
import { SettingsDialog, type SectionId } from "./SettingsDialog";
import { extractErrorCode, formatError } from "./errors";
import {
  I18nProvider,
  applyDocumentLang,
  getStrings,
  resolveLocale,
  useStrings,
  type LocalePreference,
} from "./i18n";
import type {
  ChatPhaseKey,
  PermissionModeKey,
  Strings,
  TurnOutcomeKey,
} from "./locales/en";
import { OnboardingDialog } from "./OnboardingDialog";
import {
  evaluateFirstRunOnboarding,
  loadOnboardingCompleted,
  markOnboardingCompleted,
} from "./onboarding";
import {
  cleanupAttachments,
  formatCleanupFeedback,
  getStorageStats,
  openAttachmentsDir,
  pickAttachmentsDir,
  resetAttachmentsDir,
  updateStoragePolicy,
  type CleanupMode,
  type StorageStats,
} from "./storage";
import {
  NO_PROJECT_KEY,
  loadDrafts,
  loadLayout,
  loadWorkspace,
  normalizeProjectPath,
  projectKey,
  saveDrafts,
  saveLayout,
  saveWorkspace,
  type DraftsState,
} from "./persistence";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ThemeRoot, ThemeToggle } from "./ThemeRoot";
import { createRoot } from "react-dom/client";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

import {
  applyHistoryError,
  applyLoadedHistory,
  applyManagedSnapshot,
  canSteerQueued,
  clearQueuedInterrupt,
  defaultSourceForAgent,
  eventQueue,
  isChatReading,
  isDeliveredEvent,
  matchesManagedSession,
  promoteQueuedInterrupt,
  receiveManagedEvent,
  removeQueuedItem,
  chatHistory,
  chatTitle,
  isDesktopSource,
  mergeRemoteSessions,
  newChatDraft,
  normalizeSessionSource,
  receive,
  resolveChatSource,
  shouldLoadChatHistory,
  type Agent,
  type LoadedSession,
  type Project,
  type SessionSource,
  type SessionSummary,
  type FollowUp,
  type Chat,
  type Event,
} from "./chat";
import {
  beginSync,
  canSendManaged,
  createSyncState,
  deriveManagedChatStatus,
  latestControl,
  onEnvelope,
  onRecoverySnapshot,
  type ManagedSyncState,
  type RuntimeBinding,
  type RuntimeEventEnvelope,
  type RuntimeRecoverySnapshot,
  type RuntimeSnapshot,
} from "./runtimeControl";

const MANAGED_RUNTIME_AGENTS = new Set<string>(["zcode-desktop", "codex"]);
import {
  chatKey,
  chatSortAt,
  chatUpdatedAt,
  clampSidebarWidth,
  defaultListPrefs,
  filterAndSortChats,
  projectPreview,
  folderIndicatorKind,
  formatFullTime,
  formatSessionTime,
  hasActiveFilters,
  isChatArchived,
  isChatPinned,
  isChatUnread,
  isProjectPinned,
  loadArchivedChats,
  loadHiddenProjects,
  loadListPrefs,
  loadPinnedChats,
  loadPinnedProjects,
  loadReadState,
  loadSidebarWidth,
  markAllRead,
  markChatRead,
  markChatUnread,
  partitionPinnedSidebar,
  saveArchivedChats,
  saveHiddenProjects,
  saveListPrefs,
  savePinnedChats,
  savePinnedProjects,
  saveReadState,
  saveSidebarWidth,
  shortTime,
  threadIndicatorKind,
  toggleArchivedChat,
  togglePinnedChat,
  togglePinnedKey,
  type AgentFilter,
  type GroupMode,
  type ListPrefs,
  type SortOrder,
  type TimeFilter,
} from "./sidebar";

import {
  commandIconName,
  extractSelectedSkills,
  isSkillCommand,
  splitSlashCommands,
} from "./slashCommand";
function sourceDisplayName(
  source: SessionSource,
  strings: Strings,
  descriptors: readonly AgentDescriptor[],
): string {
  const map = strings.main.sourceNames as Record<string, string>;
  if (map[source]) return map[source];
  const info = getProfileDescriptor(source, descriptors);
  if (info) {
    if (info.profile.channel === "desktop") {
      return `${info.agent.name} ${strings.main.channelDesktop}`;
    }
    if (info.agent.profiles.length > 1) {
      return `${info.agent.name} ${strings.main.channelCli}`;
    }
    return info.agent.name;
  }
  return getAgentDisplayName(source, descriptors);
}
const projectName = (p: Project, noProjectLabel = "No project") =>
  p.isNoProject
    ? noProjectLabel
    : p.path.split(/[\\/]/).filter(Boolean).at(-1) || p.path;
function UnreadDot({
  title,
  tone = "accent",
}: {
  title?: string;
  tone?: "accent" | "waiting" | "failed";
}) {
  const className = tone === "accent" ? "unreadDot" : `unreadDot ${tone}`;
  return (
    <svg
      className={className}
      viewBox="0 0 8 8"
      aria-label={title}
      aria-hidden={title ? undefined : true}
    >
      {title && <title>{title}</title>}
      <circle cx="4" cy="4" r="2.75" fill="currentColor" />
    </svg>
  );
}
function StatusSpinner({ title }: { title?: string }) {
  return (
    <svg
      className="statusSpinner"
      viewBox="0 0 14 14"
      fill="none"
      aria-label={title}
      aria-hidden={title ? undefined : true}
    >
      {title && <title>{title}</title>}
      <circle
        className="statusSpinnerTrack"
        cx="7"
        cy="7"
        r="5"
        stroke="currentColor"
        strokeWidth="1.6"
      />
      <path
        className="statusSpinnerArc"
        d="M7 2a5 5 0 0 1 5 5"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinecap="round"
      />
    </svg>
  );
}
function highlight(text: string, query: string) {
  const q = query.trim();
  if (!q) return text;
  const lower = text.toLowerCase();
  const qLower = q.toLowerCase();
  const parts: (string | { mark: string })[] = [];
  let from = 0;
  while (from < text.length) {
    const idx = lower.indexOf(qLower, from);
    if (idx < 0) {
      parts.push(text.slice(from));
      break;
    }
    if (idx > from) parts.push(text.slice(from, idx));
    parts.push({ mark: text.slice(idx, idx + q.length) });
    from = idx + q.length;
  }
  return parts.map((p, i) =>
    typeof p === "string" ? p : <mark key={i}>{p.mark}</mark>,
  );
}
function relativeTime(ts: number | undefined, justNowLabel: string) {
  if (!ts) return "";
  const diff = Math.max(0, Date.now() - ts);
  const mins = Math.floor(diff / 60000);
  if (mins < 1) return justNowLabel;
  if (mins < 60) return `${mins}m`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs}h`;
  const days = Math.floor(hrs / 24);
  if (days < 30) return `${days}d`;
  return shortTime(ts);
}
// 只容忍缩放导致的亚像素误差，短对话滚到顶部也应能保持位置。
function atBottom(el: HTMLElement) {
  return el.scrollHeight - el.scrollTop - el.clientHeight <= 1;
}
function blank(
  project: Project,
  agent: Agent,
  preferredMode?: string,
  source?: SessionSource,
): Chat {
  return {
    project,
    agent,
    source: source ?? defaultSourceForAgent(agent),
    id: crypto.randomUUID(),
    turns: [],
    draft: "",
    status: "",
    historyState: "ready",
    preferredMode,
  };
}

const platform: "macos" | "windows" | "web" = isTauri()
  ? /Mac/i.test(navigator.userAgent)
    ? "macos"
    : "windows"
  : "web";

function QuestionImage({
  src,
  alt,
  missing,
  missingLabel,
  clickZoomTitle,
  onPreview,
  onContextMenu,
}: {
  src: string | null | undefined;
  alt: string;
  missing?: boolean;
  missingLabel: string;
  clickZoomTitle: string;
  onPreview: () => void;
  onContextMenu?: (e: React.MouseEvent<HTMLButtonElement>) => void;
}) {
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  if (missing || !src || failedSrc === src) {
    return (
      <span className="questionImgMissing">
        <Icon name="file" />
        <span>{missingLabel}</span>
      </span>
    );
  }
  return (
    <button
      type="button"
      className="questionImgBtn"
      title={clickZoomTitle}
      onClick={onPreview}
      onContextMenu={onContextMenu}
    >
      <img src={src} alt={alt} onError={() => setFailedSrc(src)} />
    </button>
  );
}

function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    const root = document.documentElement;
    void invoke<boolean>("window_uses_css_border")
      .then((useCss) => {
        if (useCss) root.dataset.winBorder = "true";
        else delete root.dataset.winBorder;
      })
      .catch(() => {});
    const win = getCurrentWindow();
    let unlisten: (() => void) | undefined;
    void win.isMaximized().then(setMaximized).catch(() => {});
    void win
      .onResized(() => {
        void win.isMaximized().then(setMaximized).catch(() => {});
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      unlisten?.();
    };
  }, []);
  useEffect(() => {
    const root = document.documentElement;
    if (maximized) root.dataset.maximized = "true";
    else delete root.dataset.maximized;
  }, [maximized]);
  const s = useStrings();
  const win = getCurrentWindow();
  return (
    <div className="winControls">
      <button
        className="winBtn"
        title={s.main.minimize}
        aria-label={s.main.minimize}
        onClick={() => void win.minimize()}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">
          <path d="M2 6h8" stroke="currentColor" strokeWidth="1.2" />
        </svg>
      </button>
      <button
        className="winBtn"
        title={maximized ? s.main.restore : s.main.maximize}
        aria-label={maximized ? s.main.restore : s.main.maximize}
        onClick={() => void win.toggleMaximize()}
      >
        {maximized ? (
          <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <rect
              x="2"
              y="3.5"
              width="6.5"
              height="6.5"
              rx="1"
              stroke="currentColor"
              strokeWidth="1.1"
            />
            <path
              d="M4 3.5V2.5a1 1 0 0 1 1-1h4.5a1 1 0 0 1 1 1V7a1 1 0 0 1-1 1H8.5"
              stroke="currentColor"
              strokeWidth="1.1"
            />
          </svg>
        ) : (
          <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <rect
              x="2"
              y="2"
              width="8"
              height="8"
              rx="1"
              stroke="currentColor"
              strokeWidth="1.2"
            />
          </svg>
        )}
      </button>
      <button
        className="winBtn winClose"
        title={s.main.close}
        aria-label={s.main.close}
        onClick={() => void win.close()}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">
          <path
            d="M2.5 2.5l7 7m0-7l-7 7"
            stroke="currentColor"
            strokeWidth="1.2"
            strokeLinecap="round"
          />
        </svg>
      </button>
    </div>
  );
}

function App({
  initial,
  noProject,
  restoredProjects = [],
  initialActiveProject,
}: {
  initial: Project;
  noProject: Project | null;
  restoredProjects?: Project[];
  initialActiveProject?: string;
}) {
  const [savedLayout] = useState(() => loadLayout());
  const savedDraftsRef = useRef<DraftsState>(loadDrafts());
  const openedFoldersRef = useRef<string[]>(loadWorkspace().folders);
  const draftSaveTimer = useRef<number | undefined>(undefined);
  const scheduleDraftSave = useCallback(() => {
    if (draftSaveTimer.current !== undefined) {
      window.clearTimeout(draftSaveTimer.current);
    }
    draftSaveTimer.current = window.setTimeout(() => {
      draftSaveTimer.current = undefined;
      saveDrafts(savedDraftsRef.current);
    }, 250);
  }, []);
  useEffect(() => {
    return () => {
      if (draftSaveTimer.current !== undefined) {
        window.clearTimeout(draftSaveTimer.current);
        saveDrafts(savedDraftsRef.current);
      }
    };
  }, []);
  const hydrateSessionDrafts = useCallback((list: Chat[]) => {
    let changed = false;
    const next = list.map((c) => {
      if (!c.nativeId || c.draft) return c;
      const saved = savedDraftsRef.current.sessions[`${c.agent}:${c.nativeId}`];
      if (!saved) return c;
      changed = true;
      return { ...c, draft: saved };
    });
    return changed ? next : list;
  }, []);
  const [registeredAgents, setRegisteredAgents] = useState<AgentDescriptor[]>(
    () => getRegisteredAgents(),
  );
  const agentIds = getAgentIds(registeredAgents);
  const createTargets = getCreateTargets(registeredAgents);
  const agentNameOf = (id: Agent) => getAgentDisplayName(id, registeredAgents);
  const agentIconOf = (id: Agent) =>
    getAgentDescriptor(id, registeredAgents)?.icon ?? id;
  const [settings, setSettings] = useState<Settings>(() => {
    const loaded = loadSettings();
    applyDocumentLang(resolveLocale(loaded.locale));
    return loaded;
  });
  const activeLocale = resolveLocale(settings.locale);
  const strings = getStrings(activeLocale);
  const { state: desktopUpdate } = useDesktopUpdate();
  const availableVersion = desktopUpdate.status === "available" ? desktopUpdate.version : undefined;
  const installingDesktop = desktopUpdate.status === "downloading" || desktopUpdate.status === "installing";
  useEffect(startUpdateChecks, []);
  const stringsRef = useRef(strings);
  stringsRef.current = strings;
  const [settingsSuspended, setSettingsSuspended] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsSection, setSettingsSection] =
    useState<SectionId>("general");
  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const onboardingEvaluatedRef = useRef(false);
  const reloadAgentDataRef = useRef<(agent: Agent) => void>(() => {});
  const {
    cliEnv,
    cliLatestVersions,
    cliChecking,
    cliLogin,
    cliUpdate,
    cliInstall,
    cliError,
    setCliError,
    proxyConfig: proxyConfigState,
    proxyError,
    refreshCliEnv,
    refreshProxyConfig,
    handlePickCli,
    handleClearCli,
    handleStartCliLogin,
    handleCancelCliLogin,
    handleStartCliUpdate,
    handleCancelCliUpdate,
    handleStartCliInstall,
    handleCancelCliInstall,
    handleSaveProxyConfig,
  } = useCliEnv({
    native: isTauri(),
    stringsRef,
    onAgentReady: (target) => reloadAgentDataRef.current(target),
  });
  const [storageStats, setStorageStats] = useState<StorageStats | null>(null);
  const [storageLoading, setStorageLoading] = useState(false);
  const [storageBusy, setStorageBusy] = useState(false);
  const [storageNotice, setStorageNotice] = useState("");
  const [storageError, setStorageError] = useState("");
  const [chats, setChats] = useState<Chat[]>(() => {
    const defaultAgent: Agent = "codex";
    const seedProjectList: Project[] = [initial];
    const seenIds = new Set<number>([initial.id]);
    for (const rp of restoredProjects) {
      if (!seenIds.has(rp.id)) {
        seenIds.add(rp.id);
        seedProjectList.push(rp);
      }
    }
    if (noProject && !seenIds.has(noProject.id) && initialActiveProject === NO_PROJECT_KEY) {
      seenIds.add(noProject.id);
      seedProjectList.push({ ...noProject, isNoProject: true });
    }
    return seedProjectList.map((p) => {
      const c = blank(p, defaultAgent, settings.defaultPermissions[defaultAgent]);
      const savedDraft = savedDraftsRef.current.newChats[projectKey(p)];
      return savedDraft ? { ...c, draft: savedDraft } : c;
    });
  });
  const [active, setActive] = useState(() => {
    if (initialActiveProject) {
      const match = chats.find((c) => projectKey(c.project) === initialActiveProject);
      if (match) return match.id;
    }
    return chats[0].id;
  });
  const appRef = useRef<HTMLDivElement>(null);
  const sideRef = useRef<HTMLElement>(null);
  const sideDragRef = useRef<{ id: number; x: number; width: number } | null>(null);
  const [side, setSide] = useState(savedLayout.side);
  const [sideWidth, setSideWidth] = useState<number | null>(loadSidebarWidth);
  const [sideResizing, setSideResizing] = useState(false);
  const finishSideDrag = (restore: boolean) => {
    sideDragRef.current = null;
    if (restore) {
      if (sideWidth === null) {
        appRef.current?.style.removeProperty("--side-w-custom");
      } else {
        appRef.current?.style.setProperty("--side-w-custom", `${sideWidth}px`);
      }
    }
    setSideResizing(false);
  };
  const [hoverCard, setHoverCard] = useState<{
    chat: Chat;
    top: number;
    left: number;
  } | null>(null);
  const hoverTimerRef = useRef<number | null>(null);
  const [nowTick, setNowTick] = useState(() => Date.now());
  useEffect(() => {
    return () => {
      if (hoverTimerRef.current !== null) {
        window.clearTimeout(hoverTimerRef.current);
      }
    };
  }, []);
  const clearHoverCard = () => {
    if (hoverTimerRef.current !== null) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = null;
    }
    setHoverCard(null);
  };
  const scheduleHoverCard = (chat: Chat, el: HTMLElement) => {
    if (hoverTimerRef.current !== null) {
      window.clearTimeout(hoverTimerRef.current);
    }
    const rect = el.getBoundingClientRect();
    hoverTimerRef.current = window.setTimeout(() => {
      hoverTimerRef.current = null;
      const maxTop = Math.max(8, window.innerHeight - 108);
      setHoverCard({
        chat,
        top: Math.min(rect.top, maxTop),
        left: rect.right + 10,
      });
    }, 500);
  };
  const native = isTauri();
  const [dock, setDock] = useState(false);
  const [dockWidth, setDockWidth] = useState<number | null>(savedLayout.dockWidth);
  const [fileTreeWidth, setFileTreeWidth] = useState<number | null>(
    savedLayout.fileTreeWidth,
  );
  const [dockMax, setDockMax] = useState(false);
  const [overviewOpen, setOverviewOpen] = useState(false);
  const conversation = useRef<HTMLElement>(null);
  const [overviewFits, setOverviewFits] = useState(true);
  const docked = native && dock && !dockMax;
  const showOverview = overviewOpen && overviewFits && !dockMax;
  useLayoutEffect(() => {
    if (dock || dockMax) setOverviewOpen(false);
  }, [dock, dockMax]);

  useLayoutEffect(() => {
    const main = conversation.current;
    const app = appRef.current;
    if (!main || !app) return;
    const panel = docked ? app.querySelector<HTMLElement>(".gitDock") : null;
    const { chatWidth, gutters, panelWidth, gap, inset } = overviewLayout;
    app.style.setProperty("--chat-max-width", chatWidth + "px");
    app.style.setProperty("--chat-gutters", gutters + "px");
    app.style.setProperty("--overview-width", panelWidth + "px");
    app.style.setProperty("--overview-reserve", panelWidth + gap + "px");
    app.style.setProperty("--overview-inset", inset + "px");
    // 覆盖式右栏不改变 main 宽度。用布局宽度计算最终边界，避免读到进场动画的位移。
    const update = () => {
      const { left, right } = main.getBoundingClientRect();
      const overlay = panel && getComputedStyle(panel).position === "absolute";
      const dockLeft = overlay ? right - panel.offsetWidth : right;
      const bounds = overviewBounds(left, right, dockLeft);
      app.style.setProperty("--chat-right", window.innerWidth - bounds.edge + "px");
      app.style.setProperty("--chat-width", bounds.width + "px");
      app.toggleAttribute("data-overview-room", bounds.sideBySide);
      setOverviewFits(bounds.fits);
    };
    const observer = new ResizeObserver(update);
    observer.observe(main, { box: "border-box" });
    if (panel) observer.observe(panel, { box: "border-box" });
    observer.observe(app);
    update();
    return () => observer.disconnect();
  }, [docked]);
  const gitDrafts = useRef(new Map<number, string>());
  const [gitStatus, setGitStatus] = useState<Record<number, Status | null>>({});
  const autoOpenedGitRef = useRef<Set<number>>(new Set());
  const [gitSync, setGitSync] = useState(0);
  const [dockState, setDockState] = useState(initialDockState);
  const [search, setSearch] = useState("");
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchScope, setSearchScope] = useState<"chats" | "files">("chats");
  const [searchScopeMenuOpen, setSearchScopeMenuOpen] = useState(false);
  const [searchIdx, setSearchIdx] = useState(0);
  const [remoteHits, setRemoteHits] = useState<SessionSummary[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [fileSearchResults, setFileSearchResults] = useState<string[]>([]);
  const [fileSearchLoading, setFileSearchLoading] = useState(false);
  const [fileSearchError, setFileSearchError] = useState("");
  const searchSeq = useRef(0);
  const [indexRevision, setIndexRevision] = useState(0);
  useEffect(() => {
    if (!native) return;
    const unlisten = listen("history-index-updated", () => setIndexRevision(n => n + 1));
    return () => { void unlisten.then(stop => stop()); };
  }, [native]);
  const fileSearchSeq = useRef(0);
  const searchDialog = useRef<HTMLDialogElement>(null);
  const searchInput = useRef<HTMLInputElement>(null);
  const [menu, setMenu] = useState("");
  const [agentSubOpen, setAgentSubOpen] = useState(false);
  const agentSubTimer = useRef<number | null>(null);
  function clearAgentSubTimer() {
    if (agentSubTimer.current != null) {
      window.clearTimeout(agentSubTimer.current);
      agentSubTimer.current = null;
    }
  }
  useEffect(() => {
    if (menu !== "plus") {
      clearAgentSubTimer();
      setAgentSubOpen(false);
    }
    return clearAgentSubTimer;
  }, [menu]);
  const [usageByAgent, setUsageByAgent] = useState<
    Partial<Record<Agent, UsageSnapshot>>
  >({});
  const [usageLoading, setUsageLoading] = useState<
    Partial<Record<Agent, boolean>>
  >({});
  const [usageError, setUsageError] = useState<Partial<Record<Agent, string>>>(
    {},
  );
  const [foldedPaths, setFoldedPaths] = useState<string[]>(savedLayout.foldedPaths);
  const [expandedHistory, setExpandedHistory] = useState<string[]>([]);
  const [collapsedSections, setCollapsedSections] = useState<string[]>([]);
  const [navHasMoreBelow, setNavHasMoreBelow] = useState(false);
  const [listMenuPos, setListMenuPos] = useState<{ top: number; left: number }>({
    top: 80,
    left: 260,
  });
  const navRef = useRef<HTMLElement>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [listPrefs, setListPrefs] = useState<ListPrefs>(loadListPrefs);
  const [readState, setReadState] = useState(() => loadReadState());
  const [pinnedKeys, setPinnedKeys] = useState<string[]>(() => loadPinnedChats());
  const [archivedKeys, setArchivedKeys] = useState<string[]>(() =>
    loadArchivedChats(),
  );
  const [pinnedProjects, setPinnedProjects] = useState<string[]>(() =>
    loadPinnedProjects(),
  );
  const [hiddenProjects, setHiddenProjects] = useState<string[]>(() =>
    loadHiddenProjects(),
  );
  const [chatMenu, setChatMenu] = useState<{
    chat: Chat;
    top: number;
    left: number;
  } | null>(null);
  const [projectMenu, setProjectMenu] = useState<{
    project: Project;
    top: number;
    left: number;
  } | null>(null);
  const positions = useRef(new Map<string, number>());
  const stream = useRef<HTMLElement>(null);
  const input = useRef<ComposerInputHandle>(null);
  const [away, setAway] = useState(false);
  const selectedId = useRef(active);
  const follow = useRef(true);
  const isNoProject = (p: Project) =>
    Boolean(p.isNoProject || (noProject && p.id === noProject.id));
  const normalizeProject = (p: Project): Project =>
    isNoProject(p) ? { ...p, isNoProject: true } : p;
  const current = chats.find((c) => c.id === active)!;
  const { agent, status, turns, draft } = current;
  const attachments = current.attachments ?? [];
  const [attNotice, setAttNotice] = useState("");
  const [attUploading, setAttUploading] = useState(0);
  useEffect(() => {
    setAttNotice("");
  }, [active]);
  const handlePasteImages = useCallback(
    (files: File[]) => {
      if (!files.length) return;
      if (!native) {
        setAttNotice(stringsRef.current.main.pasteDesktopOnly);
        return;
      }
      const targetChatId = active;
      const existing = chats.find((c) => c.id === targetChatId)?.attachments ?? [];
      const room = MAX_IMAGES_PER_TURN - existing.length;
      if (room <= 0) {
        setAttNotice(stringsRef.current.main.maxImagesPerTurn(MAX_IMAGES_PER_TURN));
        return;
      }
      const picked = files.slice(0, room);
      if (files.length > room) {
        setAttNotice(stringsRef.current.main.maxImagesSkipped(MAX_IMAGES_PER_TURN));
      } else {
        setAttNotice("");
      }
      setAttUploading((n) => n + picked.length);
      for (const file of picked) {
        saveAttachment(file)
          .then((saved) => {
            patch(targetChatId, (c) => ({
              ...c,
              attachments: [...(c.attachments ?? []), saved],
            }));
          })
          .catch((err) => {
            setAttNotice(formatError(err, stringsRef.current.errors));
          })
          .finally(() => {
            setAttUploading((n) => Math.max(0, n - 1));
          });
      }
    },
    [native, active, chats],
  );
  const removeAttachment = useCallback((chatId: string, imgId: string) => {
    patch(chatId, (c) => ({
      ...c,
      attachments: (c.attachments ?? []).filter((a) => a.id !== imgId),
    }));
    void deleteAttachment(imgId);
  }, []);
  const project = normalizeProject(current.project);
  const activeTargetRef = useRef({
    id: active,
    agent,
    projectId: project.id,
  });
  activeTargetRef.current = { id: active, agent, projectId: project.id };
  const noProj = isNoProject(project);
  const openFilePreview = useCallback(
    (rawPath: string, line?: number, displayName?: string) => {
      if (!native) return;
      const rel = !noProj
        ? normalizeProjectRelPath(rawPath, project.path)
        : null;
      if (rel) {
        setDockState((prev) =>
          openFileTab(
            prev,
            { projectId: project.id, chatId: active },
            rel,
            line,
            undefined,
            undefined,
            displayName,
          ),
        );
        setDock(true);
        return;
      }
      const abs = normalizeAbsoluteFilePath(rawPath);
      if (!abs) return;
      setDockState((prev) =>
        openFileTab(
          prev,
          { projectId: project.id, chatId: active },
          abs,
          line,
          true,
          undefined,
          displayName,
        ),
      );
      setDock(true);
    },
    [native, noProj, project.id, project.path, active],
  );
  const openWebUrl = useCallback(
    (url: string) => {
      if (!native) return;
      setDockState((prev) =>
        openBrowserTab(prev, { projectId: project.id, chatId: active }, url),
      );
      setDock(true);
    },
    [native, project.id, active],
  );
  const fileActionsValue = useMemo(
    () => ({
      root: project.path,
      add: (path: string) => {
        setDockMax(false);
        if (innerWidth <= 1040) setDock(false);
        input.current?.insertFile(path);
      },
      open: (path: string) => openFilePreview(path),
    }),
    [project.path, openFilePreview],
  );
  const [previewExternalImg, setPreviewExternalImg] = useState<{
    src: string;
    image: ChatImage;
  } | null>(null);
  const {
    previewImg,
    setPreviewImg,
    imageMenu,
    closeImageMenu,
    actionToast,
    showToast,
    openImageContextMenu,
    handleCopyImage,
    handleOpenImageInTab,
    handleRevealImage,
    handleSaveImageAs,
  } = useImageActions({
    projectId: project.id,
    stringsRef,
    onBeforeOpenMenu: () => {
      clearHoverCard();
      setChatMenu(null);
      setProjectMenu(null);
    },
    onOpenFilePreview: openFilePreview,
  });
  const title = chatTitle(current, strings);
  const projects = [
    ...new Map(
      chats.map((c) => {
        const np = normalizeProject(c.project);
        return [np.id, np];
      }),
    ).values(),
  ];

  const hiddenProjectSet = new Set(hiddenProjects);
  const visibleProjects = projects.filter(
    (p) => !hiddenProjectSet.has(projectKey(p)),
  );
  const { catalog, loading, problem } = current;
  const currentSource = resolveChatSource(current);
  const [previousSource, setPreviousSource] = useState<string>();
  const { primary, overflow } = splitCreateTargets(
    createTargets, currentSource, previousSource,
  );
  const history = chatHistory(chats, "", strings).filter(
    (c) => !hiddenProjectSet.has(projectKey(normalizeProject(c.project))),
  );
  const archivedCount = history.filter((c) =>
    isChatArchived(archivedKeys, c),
  ).length;
  const filteredHistory = filterAndSortChats(
    history,
    listPrefs,
    nowTick,
    archivedKeys,
  );
  const filtering =
    listPrefs.agent !== "all" ||
    listPrefs.time !== "all" ||
    Boolean(listPrefs.archived);
  const filtersActive = hasActiveFilters(listPrefs);
  const [foreground, setForeground] = useState(!native);
  const foregroundRef = useRef(foreground);
  foregroundRef.current = foreground;
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let revision = 0;
    const refresh = async () => {
      const request = ++revision;
      const visible = await invoke<boolean>("window_foreground");
      if (!disposed && request === revision) setForeground(visible);
    };
    const subscription = getCurrentWindow().onFocusChanged(({ payload }) => {
      if (payload) void refresh();
      else {
        revision++;
        if (!disposed) setForeground(false);
      }
    });
    void subscription.then(refresh);
    return () => {
      disposed = true;
      void subscription.then(unlisten => unlisten());
    };
  }, [native]);
  const [narrowDock, setNarrowDock] = useState(
    () => typeof window !== "undefined" && window.matchMedia("(max-width: 1040px)").matches,
  );
  useEffect(() => {
    if (typeof window === "undefined") return;
    const mq = window.matchMedia("(max-width: 1040px)");
    const sync = () => setNarrowDock(mq.matches);
    sync();
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  }, []);
  const reading = isChatReading({
    foreground,
    settingsOpen,
    settingsSuspended,
    onboardingOpen,
    searchOpen,
    showOverview,
    previewOpen: Boolean(previewImg),
    dockCovering: dock && (dockMax || narrowDock),
  });
  const readingId = reading ? active : "";
  useEffect(() => {
    if (!reading || !current.unread) return;
    setReadState(prev => markChatRead(prev, current));
    patch(current.id, c => ({ ...c, unread: false }));
  }, [reading, current]);
  const unreadCount = history
    .filter((c) => !isChatArchived(archivedKeys, c))
    .filter((c) => isChatUnread(c, readState, readingId)).length;
  const visibleRealProjects = visibleProjects.filter((p) => !isNoProject(p));
  const {
    pinnedProjects: pinnedProjectItems,
    unpinnedProjects: visible,
    pinnedFlatChats,
    pinnedProjectChats,
    unpinnedProjectChats,
    standaloneChats,
    flatUnpinnedChats,
  } = partitionPinnedSidebar({
    projects: visibleRealProjects,
    filteredChats: filteredHistory,
    pinnedChatKeys: pinnedKeys,
    pinnedProjectKeys: pinnedProjects,
    getProjectKey: (p) => projectKey(p),
    isNoProject: (c) => isNoProject(normalizeProject(c.project)),
    group: listPrefs.group,
    includeEmptyProjects: !filtering,
    disablePinned: Boolean(listPrefs.archived),
  });
  const hasPinnedSection =
    pinnedProjectItems.length > 0 || pinnedFlatChats.length > 0;
  const toolsOnPinned =
    listPrefs.group === "project" &&
    visible.length === 0 &&
    standaloneChats.length === 0 &&
    hasPinnedSection;
  const localSearchHits = chatHistory(chats, search, strings).map((c) => ({
    key: c.id,
    chatId: c.id,
    agent: c.agent,
    project: normalizeProject(c.project),
    title: chatTitle(c, strings),
    updatedAt: c.updatedAt ?? c.turns.at(-1)?.ended ?? c.turns.at(-1)?.started,
    snippet: undefined as string | undefined,
    summary: undefined as SessionSummary | undefined,
  }));
  const searchResults = (() => {
    if (!search.trim() || !remoteHits) return localSearchHits;
    const byKey = new Map<string, (typeof localSearchHits)[number]>();
    for (const h of remoteHits) {
      const existing = chats.find(
        (c) => c.agent === h.agent && c.nativeId === h.nativeId,
      );
      const id = existing?.id ?? `native:${h.agent}:${h.nativeId}`;
      byKey.set(`${h.agent}:${h.nativeId}`, {
        key: id,
        chatId: id,
        agent: h.agent,
        project:
          existing?.project ??
          normalizeProject({
            id: h.project,
            path: h.cwd,
            ...(h.isNoProject ? { isNoProject: true } : {}),
          }),
        title: existing ? chatTitle(existing, strings) : h.title || strings.chat.untitled,
        updatedAt: h.updatedAt,
        snippet: h.snippet,
        summary: h,
      });
    }
    for (const l of localSearchHits) {
      const c = chats.find((x) => x.id === l.chatId);
      const dedupeKey = c?.nativeId ? `${c.agent}:${c.nativeId}` : l.chatId;
      if (!byKey.has(dedupeKey)) byKey.set(dedupeKey, l);
    }
    return [...byKey.values()].sort(
      (a, b) => (b.updatedAt ?? 0) - (a.updatedAt ?? 0),
    );
  })();

  async function refreshModelsSilently(
    chatId: string,
    targetAgent: Agent,
    projectId: number,
  ) {
    try {
      const fresh = await invoke<Catalog>("models", {
        agent: targetAgent,
        project: projectId,
        force: true,
      });
      patch(chatId, (c) => {
        if (c.agent !== targetAgent || c.project.id !== projectId || c.loading)
          return c;
        const prev = c.catalog;
        const prevMode = prev?.mode ?? c.preferredMode;
        const keepModel =
          prev?.model && fresh.models.some((m) => m.value === prev.model)
            ? prev.model
            : fresh.model;
        const { catalog: raw } = trySelectModel(fresh, keepModel, prev?.effort, prevMode);
        if (!raw) return c;
        const data: Catalog = {
          ...raw,
          mode: resolveMode(raw.modes, prevMode, raw.mode),
          stale: false,
        };
        return { ...c, catalog: data, preferredMode: data.mode };
      });
    } catch {
      // 后台静默刷新失败时保留现有缓存，避免打断正常使用。
    }
  }
  const zcodeUsageRequest = useRef(0);
  const loadUsage = useCallback(
    async (target: Agent, force = false) => {
      if (!isTauri()) return;
      if (getAgentDescriptor(target)?.capabilities.quotaUsage === false) {
        return;
      }
      const request = target === "zcode-desktop" ? ++zcodeUsageRequest.current : null;
      const currentRequest = () => request === null || request === zcodeUsageRequest.current;
      if (request !== null) {
        setUsageByAgent((prev) => ({ ...prev, [target]: undefined }));
        setUsageError((prev) => ({ ...prev, [target]: "" }));
      }
      setUsageLoading((prev) => ({ ...prev, [target]: true }));
      if (force) setUsageError((prev) => ({ ...prev, [target]: "" }));
      try {
        const snap = await invoke<UsageSnapshot>("get_usage", {
          agent: target,
          force,
        });
        if (!currentRequest()) return;
        setUsageByAgent((prev) => ({ ...prev, [target]: snap }));
        setUsageError((prev) => ({ ...prev, [target]: "" }));
      } catch (err) {
        if (!currentRequest()) return;
        setUsageError((prev) => ({
          ...prev,
          [target]: formatError(err, stringsRef.current.errors),
        }));
      } finally {
        if (currentRequest()) setUsageLoading((prev) => ({ ...prev, [target]: false }));
      }
    },
    [],
  );
  const reloadAgentData = useCallback(
    (target: Agent) => {
      if (!isTauri()) return;
      void invoke<SessionSummary[]>("list_sessions", {
        agent: target,
        force: true,
      })
        .then((items) => {
          setChats((prev) =>
            hydrateSessionDrafts(
              mergeRemoteSessions(prev, items, {
                reconcileAgent: target,
                keepId: selectedId.current,
              }),
            ),
          );
        })
        .catch(() => {});
      if (target !== "zcode-desktop") void loadUsage(target, true);
      const cur = activeTargetRef.current;
      if (cur.agent === target) {
        void refreshModelsSilently(cur.id, target, cur.projectId);
      }
    },
    [hydrateSessionDrafts, loadUsage],
  );
  const refreshStorageStats = useCallback(async () => {
    if (!isTauri()) return;
    setStorageLoading(true);
    setStorageError("");
    try {
      const next = await getStorageStats();
      setStorageStats(next);
    } catch (err) {
      setStorageError(formatError(err, stringsRef.current.errors));
    } finally {
      setStorageLoading(false);
    }
  }, []);
  const handlePickStorageDir = useCallback(async () => {
    setStorageBusy(true);
    setStorageError("");
    setStorageNotice("");
    try {
      const updated = await pickAttachmentsDir(stringsRef.current);
      if (!updated) return;
      setStorageStats(updated);
      setStorageNotice(stringsRef.current.storageUi.migratedNotice);
    } catch (err) {
      setStorageError(formatError(err, stringsRef.current.errors));
    } finally {
      setStorageBusy(false);
    }
  }, []);
  const handleResetStorageDir = useCallback(async () => {
    setStorageBusy(true);
    setStorageError("");
    setStorageNotice("");
    try {
      const updated = await resetAttachmentsDir();
      setStorageStats(updated);
      setStorageNotice(stringsRef.current.storageUi.resetDirNotice);
    } catch (err) {
      setStorageError(formatError(err, stringsRef.current.errors));
    } finally {
      setStorageBusy(false);
    }
  }, []);
  const handleOpenStorageDir = useCallback(async () => {
    setStorageError("");
    try {
      await openAttachmentsDir();
    } catch (err) {
      setStorageError(formatError(err, stringsRef.current.errors));
    }
  }, []);
  const handleUpdateStoragePolicy = useCallback(
    async (maxTotalBytes: number | null, maxAgeDays: number | null) => {
      setStorageBusy(true);
      setStorageError("");
      setStorageNotice("");
      try {
        const updated = await updateStoragePolicy(maxTotalBytes, maxAgeDays);
        setStorageStats(updated);
        setStorageNotice(stringsRef.current.storageUi.policyUpdatedNotice);
      } catch (err) {
        setStorageError(formatError(err, stringsRef.current.errors));
      } finally {
        setStorageBusy(false);
      }
    },
    [],
  );
  const handleCleanupStorage = useCallback(async (mode: CleanupMode) => {
    setStorageBusy(true);
    setStorageError("");
    setStorageNotice("");
    try {
      const result = await cleanupAttachments(mode);
      setStorageStats(result.stats);
      setStorageNotice(formatCleanupFeedback(result, mode));
    } catch (err) {
      setStorageError(formatError(err, stringsRef.current.errors));
    } finally {
      setStorageBusy(false);
    }
  }, []);
  const openSettings = useCallback(
    (section: SectionId = "general") => {
      if (settingsSuspended) {
        setSettingsSuspended(false);
        return;
      }
      setSettingsSection(section);
      setSettingsOpen(true);
      if (section === "cli" && isTauri()) {
        setCliError("");
        void refreshCliEnv();
        void refreshProxyConfig();
      } else if (section === "general" && isTauri()) {
        void refreshProxyConfig();
      } else if (section === "storage" && isTauri()) {
        setStorageNotice("");
        void refreshStorageStats();
      }
    },
    [refreshCliEnv, refreshStorageStats, settingsSuspended],
  );
  const openOnboardingPreview = useCallback(() => {
    setSettingsSuspended(false);
    setSettingsOpen(false);
    setCliError("");
    setStorageError("");
    setOnboardingOpen(true);
    if (isTauri()) {
      void refreshCliEnv();
      void refreshStorageStats();
    }
  }, [refreshCliEnv, refreshStorageStats]);
  const completeOnboarding = useCallback(() => {
    markOnboardingCompleted();
    setOnboardingOpen(false);
  }, []);
  reloadAgentDataRef.current = reloadAgentData;

  async function loadModels(model?: string) {
    const prevMode = catalog?.mode ?? current.preferredMode;
    const localTarget =
      model && catalog?.models.find((m) => m.value === model && m.levels);
    if (localTarget && catalog) {
      const raw = selectModel(catalog, model, "", prevMode);
      const data: Catalog = {
        ...raw,
        mode: resolveMode(raw.modes, prevMode, raw.mode),
        stale: catalog.stale,
      };
      patch(active, (c) => ({
        ...c,
        catalog: data,
        preferredMode: data.mode,
        problem: "",
        retryModel: undefined,
      }));
      updateSettings({
        ...settings,
        defaultModels: {
          ...settings.defaultModels,
          [agent]: { model: data.model, effort: data.effort },
        },
      });
      return;
    }
    const token = crypto.randomUUID();
    const chatId = active;
    const targetAgent = agent;
    const projectId = project.id;
    const isNewChat = !turns.length && !current.nativeId;
    const modelPref =
      !model && isNewChat
        ? settings.defaultModels?.[targetAgent]
        : !model && (current.historyModel || current.historyEffort)
          ? { model: current.historyModel, effort: current.historyEffort }
          : undefined;
    patch(chatId, (c) => ({ ...c, loading: token, problem: "" }));
    const update = (values: Partial<Chat>) =>
      patch(chatId, (c) =>
        c.loading === token ? { ...c, ...values, loading: undefined } : c,
      );
    try {
      const fetched = await invoke<Catalog>("models", {
        agent: targetAgent,
        project: projectId,
        model: model ?? modelPref?.model,
      });
      patch(chatId, (c) => {
        if (c.loading !== token) return c;
        const preferredModel =
          model ??
          (isNewChat
            ? modelPref?.model
            : (c.historyModel ?? modelPref?.model)) ??
          fetched.model;
        const preferredEffort = isNewChat
          ? (modelPref?.effort ?? fetched.effort)
          : (c.historyEffort ?? modelPref?.effort ?? fetched.effort);
        const { catalog: raw, error } = trySelectModel(fetched, preferredModel, preferredEffort);
        if (!raw) return { ...c, loading: undefined, problem: error, retryModel: model };
        const latestMode =
          c.catalog?.mode ??
          c.preferredMode ??
          settings.defaultPermissions[targetAgent];
        const data: Catalog = {
          ...raw,
          mode: resolveMode(raw.modes, latestMode, raw.mode),
          stale: fetched.stale,
        };
        return {
          ...c,
          catalog: data,
          preferredMode: data.mode,
          retryModel: undefined,
          loading: undefined,
        };
      });
      if (model) {
        const raw = selectModel(fetched, model, fetched.effort);
        updateSettings({
          ...settings,
          defaultModels: {
            ...settings.defaultModels,
            [targetAgent]: { model: raw.model, effort: raw.effort },
          },
        });
      }
      if (fetched.stale) {
        void refreshModelsSilently(chatId, targetAgent, projectId);
      }
    } catch (e) {
      const msg = String(e);
      update({ problem: msg, retryModel: model });
      if (shouldRefreshEnvOnError(msg)) void refreshCliEnv(targetAgent);
    }
  }
  const locateFlashRef = useRef<{
    el: HTMLElement | null;
    timer: ReturnType<typeof setTimeout> | null;
  }>({ el: null, timer: null });
  const flashLocated = (el: HTMLElement) => {
    if (locateFlashRef.current.timer != null) {
      clearTimeout(locateFlashRef.current.timer);
    }
    locateFlashRef.current.el?.classList.remove("locateFlash");
    void el.offsetWidth;
    el.classList.add("locateFlash");
    locateFlashRef.current = {
      el,
      timer: setTimeout(() => {
        el.classList.remove("locateFlash");
        locateFlashRef.current = { el: null, timer: null };
      }, 1400),
    };
  };
  useEffect(() => {
    return () => {
      if (locateFlashRef.current.timer != null) {
        clearTimeout(locateFlashRef.current.timer);
      }
      locateFlashRef.current.el?.classList.remove("locateFlash");
    };
  }, []);
  useEffect(() => installHoverScroll(), []);
  useEffect(() => {
    if (!native || noProj) return;
    let alive = true;
    const load = () => {
      git<Status>(project.id, "status")
        .then((data) => {
          if (!alive) return;
          setGitStatus((prev) => ({ ...prev, [project.id]: data }));
          // 契约：项目检测到 Git 仓库时自动创建一次 Git 标签；无 Git 项目或无项目会话不自动创建。
          if (!autoOpenedGitRef.current.has(project.id)) {
            autoOpenedGitRef.current.add(project.id);
            setDockState((prev) => {
              const hasGitTab = prev.tabs.some(
                (t) => t.kind === "git" && t.scopeKey === String(project.id),
              );
              return hasGitTab
                ? prev
                : openGitTab(prev, { projectId: project.id, chatId: active });
            });
          }
        })
        .catch(() => {
          if (alive) setGitStatus((prev) => ({ ...prev, [project.id]: null }));
        });
    };
    load();
    const onFocus = () => {
      if (!document.hidden) load();
    };
    window.addEventListener("focus", onFocus);
    return () => {
      alive = false;
      window.removeEventListener("focus", onFocus);
    };
  }, [native, noProj, project.id, status]);
  useEffect(() => {
    if (native && !catalog && !loading && !problem) void loadModels();
  }, [active, agent, project]);
  function refreshSessions() {
    if (!native || refreshing) return;
    setRefreshing(true);
    void Promise.allSettled(
      agentIds.map((a) =>
        invoke<SessionSummary[]>("list_sessions", {
          agent: a,
          force: true,
        }).then((items) => {
          setChats((prev) =>
            hydrateSessionDrafts(
              mergeRemoteSessions(prev, items, {
                reconcileAgent: a,
                keepId: selectedId.current,
              }),
            ),
          );
        }),
      ),
    ).finally(() => setRefreshing(false));
  }
  useEffect(() => {
    if (!native || onboardingEvaluatedRef.current) return;
    const decision = evaluateFirstRunOnboarding(
      cliEnv,
      loadOnboardingCompleted(),
    );
    if (decision === "pending") return;
    onboardingEvaluatedRef.current = true;
    if (decision === "skip") {
      markOnboardingCompleted();
    } else {
      setOnboardingOpen(true);
      void refreshStorageStats();
    }
  }, [native, cliEnv, refreshStorageStats]);
  useEffect(() => {
    if (!native) return;
    let alive = true;
    void refreshCliEnv();
    void refreshProxyConfig();
    for (const a of getAgentIds()) {
      invoke<SessionSummary[]>("list_sessions", { agent: a })
        .then((items) => {
          if (alive) {
            setChats((prev) =>
              hydrateSessionDrafts(
                mergeRemoteSessions(prev, items, {
                  reconcileAgent: a,
                  keepId: selectedId.current,
                }),
              ),
            );
          }
        })
        .catch(console.error);
    }
    const unlistenPromise = listen<{ agent: Agent; items: SessionSummary[] }>(
      "sessions-updated",
      (event) => {
        if (alive && event.payload?.items) {
          setChats((prev) =>
            hydrateSessionDrafts(
              mergeRemoteSessions(prev, event.payload.items, {
                reconcileAgent: event.payload.agent,
                keepId: selectedId.current,
              }),
            ),
          );
        }
      },
    );
    const unlistenUsagePromise = listen<{
      agent: Agent;
      snapshot: UsageSnapshot;
    }>("usage-updated", (event) => {
      if (alive && event.payload?.snapshot) {
        const snap = event.payload.snapshot;
        setUsageByAgent((prev) => ({ ...prev, [snap.agent]: snap }));
        setUsageError((prev) => ({ ...prev, [snap.agent]: "" }));
      }
    });
    const unlistenAgentsPromise = listenAgentsUpdated((list) => {
      if (!alive) return;
      setRegisteredAgents(list);
      void refreshCliEnv();
      for (const desc of list) {
        if (!desc.custom) continue;
        invoke<SessionSummary[]>("list_sessions", { agent: desc.id })
          .then((items) => {
            if (alive) {
              setChats((prev) =>
                hydrateSessionDrafts(
                  mergeRemoteSessions(prev, items, {
                    reconcileAgent: desc.id,
                    keepId: selectedId.current,
                  }),
                ),
              );
            }
          })
          .catch(() => {});
      }
    });
    return () => {
      alive = false;
      void unlistenPromise.then((unlisten) => unlisten());
      void unlistenUsagePromise.then((unlisten) => unlisten());
      void unlistenAgentsPromise.then((unlisten) => unlisten());
    };
  }, [native]);
  useEffect(() => {
    saveListPrefs(listPrefs);
  }, [listPrefs]);
  useEffect(() => {
    saveReadState(readState);
  }, [readState]);
  useEffect(() => {
    savePinnedChats(pinnedKeys);
  }, [pinnedKeys]);
  useEffect(() => {
    saveArchivedChats(archivedKeys);
  }, [archivedKeys]);
  useEffect(() => {
    savePinnedProjects(pinnedProjects);
  }, [pinnedProjects]);
  useEffect(() => {
    saveHiddenProjects(hiddenProjects);
  }, [hiddenProjects]);
  useEffect(() => {
    function onContextMenu(e: MouseEvent) {
      const target = e.target;
      if (
        target instanceof HTMLElement &&
        (target.isContentEditable ||
          target.closest('input, textarea, [contenteditable="true"]'))
      ) {
        return;
      }
      if (window.getSelection()?.toString().trim()) return;
      e.preventDefault();
    }
    document.addEventListener("contextmenu", onContextMenu);
    return () => document.removeEventListener("contextmenu", onContextMenu);
  }, []);
  useEffect(() => {
    saveLayout({ side, dockWidth, fileTreeWidth, foldedPaths });
  }, [side, dockWidth, fileTreeWidth, foldedPaths]);
  useEffect(() => {
    saveWorkspace({
      folders: openedFoldersRef.current,
      activeProject: projectKey(project),
    });
  }, [project.id, project.path, project.isNoProject]);
  useEffect(() => {
    const newChats: Record<string, string> = { ...savedDraftsRef.current.newChats };
    const sessions: Record<string, string> = { ...savedDraftsRef.current.sessions };
    const blankDrafts = new Map<string, string>();
    let changed = false;
    for (const c of chats) {
      if (c.nativeId) {
        const key = `${c.agent}:${c.nativeId}`;
        if (c.draft) {
          if (sessions[key] !== c.draft) {
            sessions[key] = c.draft;
            changed = true;
          }
        } else if (key in sessions) {
          delete sessions[key];
          changed = true;
        }
      } else if (!c.turns.length) {
        const key = projectKey(normalizeProject(c.project));
        const prevDraft = blankDrafts.get(key);
        if (c.draft || prevDraft === undefined) {
          blankDrafts.set(key, c.draft);
        }
      }
    }
    for (const [key, value] of blankDrafts) {
      if (value) {
        if (newChats[key] !== value) {
          newChats[key] = value;
          changed = true;
        }
      } else if (key in newChats) {
        delete newChats[key];
        changed = true;
      }
    }
    if (changed) {
      savedDraftsRef.current = {
        ...savedDraftsRef.current,
        newChats,
        sessions,
      };
      scheduleDraftSave();
    }
  }, [chats, scheduleDraftSave]);
  useEffect(() => {
    for (const p of projects) {
      if (gitDrafts.current.has(p.id)) continue;
      const saved = savedDraftsRef.current.git[projectKey(p)];
      if (saved) gitDrafts.current.set(p.id, saved);
    }
  }, [projects.length, project.id]);
  useEffect(() => {
    const update = () => setNowTick(Date.now());
    const timer = window.setInterval(update, 30_000);
    const onVisible = () => {
      if (!document.hidden) update();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, []);

  useLayoutEffect(() => {
    let media: MediaQueryList | undefined;
    const syncGripWidth = () => {
      const dpr = window.devicePixelRatio || 1;
      const physPx = Math.max(1, Math.floor(2 * dpr));
      appRef.current?.style.setProperty("--grip-w", `${physPx / dpr}px`);
      media?.removeEventListener("change", syncGripWidth);
      media = window.matchMedia(`(resolution: ${dpr}dppx)`);
      media.addEventListener("change", syncGripWidth);
    };
    syncGripWidth();
    window.addEventListener("resize", syncGripWidth);
    return () => {
      media?.removeEventListener("change", syncGripWidth);
      window.removeEventListener("resize", syncGripWidth);
    };
  }, []);
  useEffect(() => {
    const dialog = searchDialog.current;
    if (!dialog) return;
    if (searchOpen) {
      setSearchIdx(0);
      setSearchScopeMenuOpen(false);
      if (!dialog.open) dialog.showModal();
      requestAnimationFrame(() => searchInput.current?.focus());
    } else if (dialog.open) {
      dialog.close();
      setSearch("");
      setSearchScopeMenuOpen(false);
      setRemoteHits(null);
      setSearching(false);
      setFileSearchResults([]);
      setFileSearchError("");
      setFileSearchLoading(false);
    }
  }, [searchOpen]);
  useEffect(() => {
    if (!searchScopeMenuOpen) return;
    function onPointerDown(e: PointerEvent) {
      if (!(e.target as Element).closest(".searchScopeWrap")) {
        setSearchScopeMenuOpen(false);
      }
    }
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [searchScopeMenuOpen]);
  useEffect(() => {
    if (!searchOpen || searchScope !== "chats" || !native) return;
    const q = search.trim();
    if (!q) {
      searchSeq.current++;
      setRemoteHits(null);
      setSearching(false);
      return;
    }
    const seq = ++searchSeq.current;
    setSearching(true);
    const timer = setTimeout(() => {
      invoke<SessionSummary[]>("search_sessions", { query: q })
        .then((hits) => {
          if (seq !== searchSeq.current) return;
          setRemoteHits(hits);
          setSearchIdx(0);
        })
        .catch(console.error)
        .finally(() => {
          if (seq === searchSeq.current) setSearching(false);
        });
    }, 250);
    return () => clearTimeout(timer);
  }, [search, searchOpen, searchScope, native, indexRevision]);
  useEffect(() => {
    if (!searchOpen || searchScope !== "files" || !native || noProj) {
      fileSearchSeq.current++;
      setFileSearchLoading(false);
      setFileSearchError("");
      setFileSearchResults([]);
      return;
    }
    const q = search.trim();
    if (!q) {
      fileSearchSeq.current++;
      setFileSearchLoading(false);
      setFileSearchError("");
      setFileSearchResults([]);
      return;
    }
    const seq = ++fileSearchSeq.current;
    setFileSearchLoading(true);
    const timer = setTimeout(() => {
      searchFiles(project.id, q, 50)
        .then((res) => {
          if (seq !== fileSearchSeq.current) return;
          setFileSearchResults(res.files);
          setSearchIdx(0);
          setFileSearchError("");
        })
        .catch((err) => {
          if (seq !== fileSearchSeq.current) return;
          setFileSearchError(formatError(err, strings.errors));
          setFileSearchResults([]);
        })
        .finally(() => {
          if (seq === fileSearchSeq.current) setFileSearchLoading(false);
        });
    }, 90);
    return () => clearTimeout(timer);
  }, [search, searchOpen, searchScope, native, noProj, project.id]);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      const inActiveTerminal =
        dock &&
        !chatMenu &&
        !projectMenu &&
        !imageMenu &&
        !searchOpen &&
        !menu &&
        Boolean((e.target as HTMLElement | null)?.closest("[data-terminal-host]"));
      if (e.key === "Escape") {
        if (chatMenu || projectMenu) {
          setChatMenu(null);
          setProjectMenu(null);
          return;
        }
        if (searchOpen) {
          setSearchOpen(false);
          return;
        }
        if (inActiveTerminal) {
          return;
        }
        setMenu(menu === "models" ? "strength" : "");
      }
      if (!inActiveTerminal && e.ctrlKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        closeImageMenu();
        openNewChat();
      }
      if (!inActiveTerminal && e.ctrlKey && e.key.toLowerCase() === "p") {
        e.preventDefault();
        closeImageMenu();
        const ctx = { projectId: project.id, chatId: active };
        const currentDockTabId = activeTabId(dockState, ctx);
        const currentDockTab = currentDockTabId
          ? visibleTabs(dockState, ctx).find((t) => t.id === currentDockTabId)
          : undefined;
        const preferFiles =
          native && !noProj && dock && currentDockTab?.kind === "file";
        setSearchScope(preferFiles ? "files" : "chats");
        setSearchOpen(true);
      }
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "m") {
        e.preventDefault();
        if (!dock) {
          setDock(true);
          setDockMax(true);
        } else {
          setDockMax((v) => !v);
        }
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });
  useLayoutEffect(() => {
    const el = stream.current!;
    el.scrollTop = positions.current.get(active) ?? el.scrollHeight;
    follow.current = atBottom(el);
    setAway(!follow.current);
    const observer = new ResizeObserver(() => {
      if (!el.clientHeight || !el.clientWidth || el.closest(".dockMax")) return;
      if (follow.current) el.scrollTop = el.scrollHeight;
      else if (atBottom(el)) {
        follow.current = true;
        setAway(false);
      }
    });
    observer.observe(el);
    observer.observe(el.firstElementChild!);
    return () => observer.disconnect();
  }, [active]);
  useLayoutEffect(() => {
    const el = stream.current!;
    if (follow.current) el.scrollTop = el.scrollHeight;
  }, [active, turns]);
  function patch(id: string, update: (c: Chat) => Chat) {
    setChats((prev) => prev.map((c) => (c.id === id ? update(c) : c)));
  }
  const selectFromTray = useRef<(id: string) => void>(() => {});
  useLayoutEffect(() => {
    selectFromTray.current = id => {
      const target = chats.find(c => matchesManagedSession(c, id));
      if (!target) return;
      if (settingsOpen) setSettingsSuspended(true);
      setOnboardingOpen(false);
      setSearchOpen(false);
      setOverviewOpen(false);
      setPreviewImg(null);
      setChatMenu(null);
      setProjectMenu(null);
      closeImageMenu();
      setDockMax(false);
      if (innerWidth <= 1040) setDock(false);
      select(target.id, true);
    };
  });
  useEffect(() => {
    if (!native) return;
    void invoke("tray_preferences", {
      mode: settings.closeMode ?? "busy", english: activeLocale.startsWith("en"),
    }).catch(console.warn);
  }, [native, settings.closeMode, activeLocale]);
  useEffect(() => {
    if (!native) return;
    const subscription = listen<string>("tray-select", e => selectFromTray.current(e.payload));
    return () => { void subscription.then(unlisten => unlisten()); };
  }, [native]);

  // M2b：会话级长订阅与 WebView 重载快照恢复（先按会话缓冲，再拉取权威快照并重放其后事件）。
  const chatsRef = useRef(chats);
  chatsRef.current = chats;
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let initialSyncing = true;
    const syncStates = new Map<string, ManagedSyncState>();
    const sessionAgents = new Map<string, Agent>();
    const resyncing = new Set<string>();

    const resolveSessionAgent = (sessionId: string): Agent | undefined => {
      const cached = sessionAgents.get(sessionId);
      if (cached) return cached;
      const found = chatsRef.current.find((c) =>
        matchesManagedSession(c, sessionId),
      );
      if (found) {
        sessionAgents.set(sessionId, found.agent);
        return found.agent;
      }
      return undefined;
    };

    const applyEnvelopes = (envelopes: RuntimeEventEnvelope[]) => {
      if (!envelopes.length || disposed) return;
      const postFinishActions: Array<{
        agent: Agent;
        stopped: boolean;
        error?: string;
      }> = [];
      for (const ev of envelopes) {
        if (ev.kind === "rateLimits") {
          const rl = ev.payload?.rateLimits as UsageSnapshot | undefined;
          if (rl?.agent) {
            setUsageByAgent((prev) => ({ ...prev, [rl.agent]: rl }));
          }
        } else if (ev.kind === "turnFinished") {
          const agent = resolveSessionAgent(ev.binding.sessionId);
          if (agent) {
            postFinishActions.push({
              agent,
              stopped: Boolean(ev.payload?.stopped),
              error:
                typeof ev.payload?.error === "string"
                  ? ev.payload.error
                  : undefined,
            });
          }
        }
      }
      setChats((prev) =>
        envelopes.reduce((acc, ev) => {
          const matched = acc.find((c) =>
            matchesManagedSession(c, ev.binding.sessionId),
          );
          const bg =
            !foregroundRef.current ||
            (matched ? matched.id !== selectedId.current : true);
          return receiveManagedEvent(acc, ev, Date.now(), bg);
        }, prev),
      );
      for (const action of postFinishActions) {
        if (action.error && shouldRefreshEnvOnError(action.error)) {
          void refreshCliEnv(action.agent);
        }
        if (!action.stopped && action.agent !== "zcode-desktop") {
          void loadUsage(action.agent, true);
        }
      }
    };

    const resyncSession = async (sessionId: string) => {
      if (disposed || resyncing.has(sessionId)) return;
      resyncing.add(sessionId);
      try {
        for (let attempt = 0; attempt < 3 && !disposed; attempt++) {
          const prev = syncStates.get(sessionId) ?? createSyncState(true);
          syncStates.set(sessionId, beginSync(prev));
          const snap = await invoke<RuntimeRecoverySnapshot | null>(
            "runtime_session_snapshot",
            { sessionId },
          );
          if (disposed) return;
          if (!snap) {
            syncStates.delete(sessionId);
            return;
          }
          sessionAgents.set(snap.binding.sessionId, snap.agent);
          setChats((list) => {
            const projectMap = new Map(list.map((c) => [c.project.id, c.project]));
            return applyManagedSnapshot(list, snap, projectMap);
          });
          const cur = syncStates.get(sessionId) ?? createSyncState(true);
          const res = onRecoverySnapshot(cur, snap);
          syncStates.set(sessionId, res.state);
          applyEnvelopes(res.apply);
          if (!res.needsResync) return;
        }
        // 超过重试上限时清理死状态，待下次事件触发恢复。
        const latest = syncStates.get(sessionId);
        if (latest?.syncing) {
          syncStates.delete(sessionId);
        }
      } catch (err) {
        syncStates.delete(sessionId);
        console.warn("runtime_session_snapshot failed:", err);
      } finally {
        resyncing.delete(sessionId);
      }
    };

    const unlistenPromise = listen<RuntimeEventEnvelope>(
      "runtime-session-event",
      ({ payload }) => {
        if (disposed || !payload?.binding?.sessionId) return;
        const sid = payload.binding.sessionId;
        if (initialSyncing) {
          const cur = syncStates.get(sid) ?? createSyncState(true);
          syncStates.set(sid, onEnvelope(cur, payload).state);
          return;
        }
        const existing = syncStates.get(sid);
        if (!existing) {
          const created = onEnvelope(createSyncState(true), payload);
          syncStates.set(sid, created.state);
          void resyncSession(sid);
          return;
        }
        const res = onEnvelope(existing, payload);
        syncStates.set(sid, res.state);
        applyEnvelopes(res.apply);
        if (res.needsResync) {
          void resyncSession(sid);
        }
      },
    );

    void unlistenPromise
      .then(async () => {
        if (disposed) return;
        const snapshots = await invoke<RuntimeRecoverySnapshot[]>(
          "runtime_snapshots",
        );
        if (disposed) return;
        initialSyncing = false;

        const restoredIds = new Set<string>();
        if (snapshots.length) {
          setChats((list) => {
            const projectMap = new Map(list.map((c) => [c.project.id, c.project]));
            return snapshots.reduce(
              (acc, snap) => applyManagedSnapshot(acc, snap, projectMap),
              list,
            );
          });
          for (const snap of snapshots) {
            const sid = snap.binding.sessionId;
            sessionAgents.set(sid, snap.agent);
            restoredIds.add(sid);
            const seeded = syncStates.get(sid) ?? createSyncState(true);
            const res = onRecoverySnapshot(seeded, snap);
            syncStates.set(sid, res.state);
            applyEnvelopes(res.apply);
            if (res.needsResync) {
              void resyncSession(sid);
            }
          }
        }
        for (const sid of [...syncStates.keys()]) {
          if (!restoredIds.has(sid)) {
            void resyncSession(sid);
          }
        }
      })
      .catch((err) => {
        initialSyncing = false;
        syncStates.clear();
        console.warn("runtime_snapshots failed:", err);
      });

    return () => {
      disposed = true;
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [native]);

  function select(id: string, fromTray = false) {
    if (atBottom(stream.current!)) positions.current.delete(active);
    else positions.current.set(active, stream.current!.scrollTop);
    if (innerWidth <= 800) setSide(false);
    setSearch("");
    selectedId.current = id;
    const target = chats.find((c) => c.id === id);
    if (!fromTray && target) setReadState((prev) => markChatRead(prev, target));
    patch(id, (c) => ({ ...c, unread: fromTray ? c.unread : false }));
    setActive(id);
    setMenu("");
    input.current?.focus();
    if (shouldLoadChatHistory(target, native)) {
      loadHistory(
        target!.id,
        target!.project.id,
        target!.agent,
        target!.nativeId!,
        resolveChatSource(target!),
      );
    }
  }
  function loadHistory(
    id: string,
    projectId: number,
    targetAgent: Agent,
    nativeId: string,
    source?: SessionSource,
  ) {
    patch(id, (c) => ({ ...c, historyState: "loading", historyError: "" }));
    invoke<LoadedSession>("load_session", {
      project: projectId,
      agent: targetAgent,
      chat: id,
      nativeId,
      ...(source ? { source } : {}),
    })
      .then((data) => {
        patch(id, (c) => {
          const next = applyLoadedHistory(c, data);
          if (next.turns === c.turns) return next;
          let nextCatalog = next.catalog;
          if (nextCatalog && next.historyModel) {
            const prevMode = nextCatalog.mode ?? next.preferredMode;
            const { catalog: synced } = trySelectModel(
              nextCatalog,
              next.historyModel,
              next.historyEffort ?? "",
              prevMode,
            );
            if (synced) nextCatalog = {
              ...synced,
              mode: resolveMode(synced.modes, prevMode, synced.mode),
              stale: nextCatalog.stale,
            };
          }
          return nextCatalog !== next.catalog
            ? { ...next, catalog: nextCatalog }
            : next;
        });
      })
      .catch((err) => {
        const msg = String(err);
        const busy = extractErrorCode(msg).code === "SESSION_BUSY";
        patch(id, (c) => applyHistoryError(c, msg, busy));
        if (!busy && shouldRefreshEnvOnError(msg)) void refreshCliEnv(targetAgent);
      });
  }
  const [forking, setForking] = useState(false);
  async function forkSession(keep: number) {
    if (forking || !current.nativeId) return;
    setForking(true);
    try {
      const source = resolveChatSource(current);
      const nativeId = await invoke<string>("fork_session", {
        project: project.id, agent, chat: active, nativeId: current.nativeId,
        source, keep, total: turns.length,
      });
      const summary = {
        agent, source, nativeId, project: project.id, cwd: project.path,
        isNoProject: project.isNoProject, title: "⑂ " + current.title, updatedAt: Date.now(),
      };
      if (selectedId.current === active) openSummary(summary, "native:" + agent + ":" + nativeId);
      else setChats(prev => mergeRemoteSessions(prev, [summary]));
    } catch (err) {
      showToast(formatError(err, strings.errors), true);
    } finally {
      setForking(false);
    }
  }
  function openSearchHit(hit: (typeof searchResults)[number]) {
    setSearchOpen(false);
    const existing = chats.find((c) => c.id === hit.chatId);
    if (!hit.summary || existing) {
      select(hit.chatId);
      return;
    }
    openSummary(hit.summary, hit.chatId);
  }
  function openSummary(s: SessionSummary, id: string) {

    if (atBottom(stream.current!)) positions.current.delete(active);
    else positions.current.set(active, stream.current!.scrollTop);
    if (innerWidth <= 800) setSide(false);
    setMenu("");
    selectedId.current = id;
    setReadState((prev) =>
      markChatRead(prev, {
        id,
        agent: s.agent,
        nativeId: s.nativeId,
        updatedAt: s.updatedAt,
        turns: [],
      }),
    );
    const existing = chats.find((c) => c.id === id);
    const willLoad = native && (!existing || shouldLoadChatHistory(existing, native));
    setChats((prev) =>
      mergeRemoteSessions(prev, [s]).map((c) =>
        c.id === id
          ? {
              ...c,
              unread: false,
              ...(willLoad ? { historyState: "loading" as const, historyError: "" } : {}),
            }
          : c,
      ),
    );
    setActive(id);
    input.current?.focus();
    if (willLoad) {
      loadHistory(
        id,
        s.project,
        s.agent,
        s.nativeId,
        normalizeSessionSource(s.agent, s.source, s.originator, s.appDataDir),
      );
    }
  }
  useEffect(() => {
    const el = navRef.current;
    if (!el) return;
    const update = () => {
      setNavHasMoreBelow(el.scrollHeight - el.scrollTop - el.clientHeight > 2);
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    const onTransitionEnd = (e: TransitionEvent) => {
      if (e.propertyName === "grid-template-rows") update();
    };
    el.addEventListener("transitionend", onTransitionEnd);
    return () => {
      ro.disconnect();
      el.removeEventListener("transitionend", onTransitionEnd);
    };
  }, [
    visible.length,
    pinnedProjectItems.length,
    standaloneChats.length,
    pinnedFlatChats.length,
    foldedPaths,
    collapsedSections,
    listPrefs.group,
    chats.length,
  ]);
  const toggleSection = (id: string) =>
    setCollapsedSections((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  const renderListTools = () => (
    <div className="navHeadActions">
      <button
        type="button"
        className={refreshing ? "navFilterBtn spinning" : "navFilterBtn"}
        title={strings.main.refreshSessions}
        aria-label={strings.main.refreshSessions}
        disabled={!native || refreshing}
        onClick={(e) => {
          e.stopPropagation();
          refreshSessions();
        }}
      >
        <Icon name="refresh" />
      </button>
      <button
        type="button"
        className="navFilterBtn"
        title={strings.main.sortAndFilter}
        aria-label={strings.main.sortAndFilter}
        aria-expanded={menu === "list"}
        onClick={(e) => {
          e.stopPropagation();
          if (menu === "list") {
            setMenu("");
            return;
          }
          const rect = e.currentTarget.getBoundingClientRect();
          const menuWidth = 280;
          const left = Math.min(
            rect.right + 10,
            window.innerWidth - menuWidth - 8,
          );
          const top = Math.min(
            Math.max(8, rect.top - 4),
            window.innerHeight - 320,
          );
          setListMenuPos({ top, left });
          setMenu("list");
        }}
      >
        <Icon name="sliders" />
        {filtersActive && <span className="navFilterDot" aria-hidden="true" />}
      </button>
    </div>
  );
  function positionMenuFromTrigger(
    trigger: HTMLElement,
    menuWidth = 160,
    menuHeight = 84,
  ) {
    const rect = trigger.getBoundingClientRect();
    const left = Math.min(
      Math.max(8, rect.right - menuWidth),
      window.innerWidth - menuWidth - 8,
    );
    const top =
      rect.bottom + 4 + menuHeight > window.innerHeight - 8
        ? Math.max(8, rect.top - menuHeight - 4)
        : rect.bottom + 4;
    return { top, left };
  }
  function projectMenuSize(p: Project): { width: number; height: number } {
    const noProjectTarget = isNoProject(p);
    return {
      width: !noProjectTarget && native ? 196 : 160,
      height: noProjectTarget ? 48 : native ? 120 : 84,
    };
  }
  function openChatMenu(c: Chat, trigger: HTMLElement) {
    clearHoverCard();
    setProjectMenu(null);
    closeImageMenu();
    if (chatMenu?.chat.id === c.id) {
      setChatMenu(null);
      return;
    }
    setChatMenu({ chat: c, ...positionMenuFromTrigger(trigger, 160, 120) });
  }
  function openChatContextMenu(c: Chat, clientX: number, clientY: number) {
    clearHoverCard();
    setProjectMenu(null);
    closeImageMenu();
    setChatMenu({
      chat: c,
      left: clientX, top: clientY,
    });
  }
  function openProjectMenu(p: Project, trigger: HTMLElement) {
    clearHoverCard();
    setChatMenu(null);
    closeImageMenu();
    if (projectMenu?.project.id === p.id) {
      setProjectMenu(null);
      return;
    }
    const { width, height } = projectMenuSize(p);
    setProjectMenu({
      project: p,
      ...positionMenuFromTrigger(trigger, width, height),
    });
  }
  function openProjectContextMenu(p: Project, clientX: number, clientY: number) {
    clearHoverCard();
    setChatMenu(null);
    closeImageMenu();
    setProjectMenu({
      project: p,
      left: clientX, top: clientY,
    });
  }
  function removeProject(target: Project) {
    if (isNoProject(target)) return;
    const key = projectKey(target);
    setHiddenProjects((prev) => (prev.includes(key) ? prev : [...prev, key]));
    setPinnedProjects((prev) => prev.filter((k) => k !== key));
    setFoldedPaths((prev) => prev.filter((k) => k !== key));
    openedFoldersRef.current = openedFoldersRef.current.filter(
      (x) => normalizeProjectPath(x) !== key,
    );
    const nextFallbackProject =
      visibleProjects.find((p) => projectKey(p) !== key) ??
      (noProject ? { ...noProject, isNoProject: true } : undefined);
    saveWorkspace({
      folders: openedFoldersRef.current,
      activeProject: nextFallbackProject ? projectKey(nextFallbackProject) : undefined,
    });
    if (projectKey(project) === key && nextFallbackProject) {
      openDraft(nextFallbackProject);
    }
    setDockState((prev) => closeProjectTabs(prev, target.id));
    setProjectMenu(null);
  }
  function renderHistoryRows(key: string, chats: Chat[]) {
    const standalone = key === NO_PROJECT_KEY;
    const preview = projectPreview(chats, readState, active, pinnedKeys);
    const hidden = chats.length - preview.length;
    const expanded = expandedHistory.includes(key);
    return (
      <>
        {(expanded ? chats : preview).map((c) =>
          renderThreadRow(c, standalone, { showPin: isChatPinned(pinnedKeys, c) }),
        )}
        {hidden > 0 && (
          <button
            type="button"
            className="historyToggle"
            aria-expanded={expanded}
            onClick={(event) => {
              const button = event.currentTarget;
              setExpandedHistory((keys) =>
                expanded ? keys.filter((k) => k !== key) : [...keys, key],
              );
              if (expanded) {
                requestAnimationFrame(() => button.scrollIntoView({ block: "nearest" }));
              }
            }}
          >
            <span className="historyToggleChevron" aria-hidden="true">
              <Icon name="down" />
            </span>
            {expanded ? strings.main.lessHistory : strings.main.moreHistory(hidden)}
          </button>
        )}
      </>
    );
  }

  function renderThreadRow(
    c: Chat,
    flat: boolean,
    opts?: { projectLabel?: string; showPin?: boolean },
  ) {
    const indicator = threadIndicatorKind(c, readState, readingId);
    const sortAt = chatSortAt(c);
    const timeText = formatSessionTime(
      sortAt,
      nowTick,
      c.turns.at(-1)?.time,
      strings,
    );
    const statusLabel = c.status
      ? (strings.phases[c.status as ChatPhaseKey] ?? c.status)
      : undefined;
    const isMenuOpen = chatMenu?.chat.id === c.id;
    const rowClasses = [
      "threadRow",
      flat && "flat",
      active === c.id && "selected",
      isMenuOpen && "menuOpen",
    ]
      .filter(Boolean)
      .join(" ");
    return (
      <div
        key={c.id}
        className={rowClasses}
        onMouseEnter={(e) => {
          if (!chatMenu) scheduleHoverCard(c, e.currentTarget);
        }}
        onMouseLeave={clearHoverCard}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          openChatContextMenu(c, e.clientX, e.clientY);
        }}
      >
        <button
          type="button"
          className={flat ? "thread flat" : "thread"}
          onClick={() => {
            clearHoverCard();
            setChatMenu(null);
            select(c.id);
          }}
        >
          <Icon name={agentIconOf(c.agent)} />
          <span className="clip">{chatTitle(c, strings)}</span>
          {opts?.projectLabel && (
            <span className="threadProjTag" title={c.project.path}>
              {opts.projectLabel}
            </span>
          )}
          {opts?.showPin && (
            <span className="threadPinBadge" aria-hidden="true">
              <Icon name="pin" />
            </span>
          )}
          {(() => {
            const src = resolveChatSource(c);
            const srcLabel = sourceDisplayName(src, strings, registeredAgents);
            return isDesktopSource(src) ? (
              <span
                className="threadSourceBadge"
                title={srcLabel}
                aria-label={srcLabel}
              >
                <Icon name="screen" />
              </span>
            ) : null;
          })()}
        </button>
        <div className="threadEnd">
          <small className="threadTime">
            {indicator === "waiting" ? (
              <span className="threadStatus" title={statusLabel}>
                <UnreadDot tone="waiting" title={statusLabel} />
              </span>
            ) : indicator === "running" ? (
              <span className="threadStatus" title={statusLabel}>
                <StatusSpinner title={statusLabel} />
              </span>
            ) : indicator === "unread_failed" ? (
              <span className="unread">
                <UnreadDot tone="failed" title={strings.outcomes.failed} />
                {timeText}
              </span>
            ) : indicator === "unread" ? (
              <span className="unread">
                <UnreadDot />
                {timeText}
              </span>
            ) : (
              timeText
            )}
          </small>
          <button
            type="button"
            className="threadMoreBtn"
            title={strings.main.chatActions}
            aria-label={strings.main.chatActions}
            aria-haspopup="menu"
            aria-expanded={isMenuOpen}
            onClick={(e) => {
              e.stopPropagation();
              openChatMenu(c, e.currentTarget);
            }}
          >
            <Icon name="more" />
          </button>
        </div>
      </div>
    );
  }
  function openNewChat() {
    openDraft(noProj && noProject ? { ...noProject, isNoProject: true } : project);
  }
  function updateSettings(next: Settings) {
    setSettings(next);
    saveSettings(next);
  }
  const updateLocalePreference = useCallback((locale: LocalePreference) => {
    setSettings((prev) => {
      const next: Settings = { ...prev, locale };
      saveSettings(next);
      return next;
    });
  }, []);
  function openDraft(
    target: Project,
    requestedAgent?: Agent,
    requestedSource?: SessionSource,
  ) {
    setChatMenu(null);
    const saved = newChatDraft(chats, target);
    const nextAgentForBlank = requestedAgent ?? agent;
    const nextSourceForBlank =
      requestedSource ??
      (requestedAgent && requestedAgent !== agent
        ? defaultSourceForAgent(requestedAgent)
        : currentSource);
    const next =
      saved ??
      (turns.length
        ? blank(
            target,
            nextAgentForBlank,
            settings.defaultPermissions[nextAgentForBlank],
            nextSourceForBlank,
          )
        : current);
    if (!saved && turns.length) setChats((prev) => [next, ...prev]);
    const nextAgent = requestedAgent ?? next.agent;
    const nextSource =
      requestedSource ??
      (requestedAgent && requestedAgent !== next.agent
        ? defaultSourceForAgent(requestedAgent)
        : resolveChatSource(next));
    if (
      next.project !== target ||
      next.agent !== nextAgent ||
      resolveChatSource(next) !== nextSource
    )
      patch(next.id, (c) => ({
        ...c,
        project: target,
        agent: nextAgent,
        source: nextSource,
        preferredMode:
          c.agent === nextAgent ? (c.catalog?.mode ?? c.preferredMode) : undefined,
        catalog: c.agent === nextAgent && c.project === target ? c.catalog : undefined,
        loading: undefined,
        problem: "",
        retryModel: undefined,
        sendError: undefined,
      }));
    setFoldedPaths((f) => f.filter((k) => k !== projectKey(target)));
    select(next.id);
  }
  function choose(a: Agent, targetSource?: SessionSource) {
    const resolved = targetSource ?? defaultSourceForAgent(a);
    if (a !== agent || resolved !== currentSource) {
      setPreviousSource(currentSource);
      const draftTarget =
        noProj && noProject ? { ...noProject, isNoProject: true } : project;
      openDraft(draftTarget, a, resolved);
    }
    setMenu("");
  }
  async function pick() {
    const p = await invoke<Project | null>("pick_folder", {
      title: stringsRef.current.dialogs.pickProjectFolder,
    });
    if (!p) return;
    const norm = normalizeProjectPath(p.path);
    setHiddenProjects((prev) => prev.filter((k) => k !== norm));
    if (!openedFoldersRef.current.some((x) => normalizeProjectPath(x) === norm)) {
      openedFoldersRef.current = [...openedFoldersRef.current, p.path];
      saveWorkspace({
        folders: openedFoldersRef.current,
        activeProject: norm,
      });
    }
    const selected = projects.find((x) => x.id === p.id) ?? p;
    switchProject(selected);
  }
  function switchProject(selected: Project) {
    if (selected.id !== project.id) openDraft(selected);
  }
  function changeLevel(i: number) {
    if (catalog) {
      const effort = catalog.levels[i].value;
      patch(active, (c) => ({
        ...c,
        catalog: { ...catalog, effort },
      }));
      updateSettings({
        ...settings,
        defaultModels: {
          ...settings.defaultModels,
          [agent]: { model: catalog.model, effort },
        },
      });
    }
  }
  function changeMode(value: string) {
    patch(active, (c) => ({
      ...c,
      preferredMode: value,
      ...(c.catalog ? { catalog: { ...c.catalog, mode: value } } : {}),
    }));
    setMenu("");
  }
  function permissionsFor(chat: Chat) {
    const modes = chat.catalog?.modes?.length
      ? chat.catalog.modes
      : getPermissionModes(chat.agent, registeredAgents);
    const mode = resolveMode(
      modes,
      chat.catalog?.mode ?? chat.preferredMode,
      settings.defaultPermissions[chat.agent],
    ) ?? modes[0]?.value;
    return { modes, mode };
  }
  const { modes: permissionModes, mode: effectiveMode } = permissionsFor(current);
  const respondPermission = useCallback((approvalId: string, optionId: string) => {
    const binding = current.runtimeBinding;
    if (binding) {
      return invoke<void>("runtime_respond_permission", {
        sessionId: binding.sessionId,
        generation: binding.generation,
        approvalId,
        optionId,
      });
    }
    return invoke<void>("respond_permission", {
      agent,
      project: project.id,
      chat: active,
      approvalId,
      optionId,
    });
  }, [active, agent, current.runtimeBinding, project.id]);
  const openDiffPreview = useCallback(
    (input: {
      key: string;
      path: string;
      diff: string;
      additions?: number;
      deletions?: number;
      line?: number;
      truncated?: boolean;
    }) => {
      const rel = !noProj
        ? normalizeProjectRelPath(input.path, project.path)
        : null;
      const abs = !rel ? normalizeAbsoluteFilePath(input.path) : null;
      const displayPath = rel ?? abs ?? input.path.replace(/\\/g, "/");
      if (!displayPath) return;
      setDockState((prev) =>
        openDiffTab(
          prev,
          { projectId: project.id, chatId: active },
          {
            key: input.key,
            path: displayPath,
            diff: input.diff,
            additions: input.additions,
            deletions: input.deletions,
            line: input.line,
            inProject: Boolean(rel && native && !noProj),
            truncated: input.truncated,
          },
        ),
      );
      setDock(true);
    },
    [native, noProj, project.id, project.path, active],
  );
  const locateActivityInChat = useCallback(
    (activityId: string) => {
      const escaped =
        typeof CSS !== "undefined" && typeof CSS.escape === "function"
          ? CSS.escape(activityId)
          : activityId.replace(/"/g, '\\"');
      const el = document.querySelector<HTMLElement>(
        `[data-activity-id="${escaped}"]`,
      );
      if (!el) return;
      let cur: HTMLElement | null = el;
      while (cur) {
        if (cur.tagName === "DETAILS") {
          (cur as HTMLDetailsElement).open = true;
        }
        cur = cur.parentElement;
      }
      el.scrollIntoView({ behavior: "smooth", block: "center" });
      flashLocated(el);
    },
    [flashLocated],
  );
  const openSubAgentPreview = useCallback(
    (input: {
      childId?: string;
      title?: string;
      taskId?: string;
      role?: string;
      typeName?: string;
      model?: string;
      effort?: string;
      initialPrompt?: string;
    }) => {
      const childId = input.childId?.trim();
      if (!childId) return;
      setDockState((prev) =>
        openSubAgentTab(
          prev,
          { projectId: project.id, chatId: active },
          {
            agent,
            source: resolveChatSource(current),
            parentNativeId: current.nativeId,
            childId,
            title: input.title || input.role || input.typeName || "Sub-agent",
            taskId: input.taskId,
            role: input.role,
            typeName: input.typeName,
            model: input.model,
            effort: input.effort,
            initialPrompt: input.initialPrompt,
          },
        ),
      );
      setDock(true);
    },
    [project.id, active, agent, current],
  );
  const capabilities = getAgentDescriptor(agent, registeredAgents)?.capabilities;
  const canSteer = capabilities?.steer;
  const canRedirect = canSteer || capabilities?.cancel;
  const hasInput = !!(draft.trim() || attachments.length);
  const managedSendBlocked = Boolean(
    !status &&
      current.runtimeControl &&
      !canSendManaged(current.runtimeControl.control),
  );
  const canSend = native && !installingDesktop && cliUpdate[agent]?.phase !== "running" && !loading && !attUploading && hasInput &&
    !managedSendBlocked && status !== "stopping" && !current.steering && current.historyState !== "loading";
  const steerTurnId = turns.at(-1)?.steerTurnId;
  const steerHint = canSteer && (attachments.length ? strings.main.steerTextOnly :
    !steerTurnId ? strings.main.waitTurn : "");

  async function submit(immediate = false) {
    if (!canSend) return;
    setMenu("");
    setAttNotice("");
    if (status && immediate && !canRedirect) return;
    if (status && immediate && canSteer) {
      if (steerHint) {
        setAttNotice(steerHint);
        return;
      }
      patch(active, c => ({ ...c, steering: true, steerError: undefined }));
      try {
        if (current.runtimeBinding || MANAGED_RUNTIME_AGENTS.has(agent)) {
          const binding = current.runtimeBinding;
          await invoke("runtime_steer", {
            agent,
            sessionId: binding?.sessionId ?? active,
            generation: binding?.generation ?? "",
            turnId: steerTurnId,
            text: draft,
          });
        } else {
          await invoke("steer", { agent, project: project.id, chat: active, turnId: steerTurnId, text: draft });
        }
        patch(active, c => ({ ...c, steering: false, draft: c.draft === draft ? "" : c.draft }));
      } catch (error) {
        patch(active, c => ({ ...c, steering: false, steerError: String(error) }));
      }
      return;
    }
    const skills = supportsStructuredSkillInput(agent, registeredAgents)
      ? extractSelectedSkills(draft, catalog?.commands) : [];
    const next: FollowUp = {
      requestId:
        typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
          ? crypto.randomUUID()
          : `req-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
      text: draft, images: attachments,
      choice: { model: catalog?.model, effort: catalog?.effort,
        ...(skills.length && { skills }) },
      interrupt: !!status && immediate,
      pauseAfter: immediate && current.queuePaused,
    };
    if (!status) {
      if (!dispatching.current.has(active)) void sendNext(current, next, false);
      return;
    }
    patch(active, c => ({
      ...c, draft: "", attachments: [], steerError: undefined, sendError: undefined,
      queue: next.interrupt ? [next, ...(c.queue ?? [])] : [...(c.queue ?? []), next],
    }));
    if (next.interrupt) await stopTurn();
  }

  async function steerQueued(item: FollowUp) {
    if (!native || !status || status === "stopping" || !canSteer) return;
    if (!canSteerQueued(item) || !steerTurnId || current.steering) return;
    if (!current.queue?.includes(item) || current.queue.some((q) => q.interrupt)) return;
    const targetChat = active;
    patch(targetChat, (c) => ({ ...c, steering: true, steerError: undefined }));
    try {
      if (current.runtimeBinding || MANAGED_RUNTIME_AGENTS.has(agent)) {
        const binding = current.runtimeBinding;
        await invoke("runtime_steer", {
          agent,
          sessionId: binding?.sessionId ?? targetChat,
          generation: binding?.generation ?? "",
          turnId: steerTurnId,
          text: item.text,
        });
      } else {
        await invoke("steer", {
          agent,
          project: project.id,
          chat: targetChat,
          turnId: steerTurnId,
          text: item.text,
        });
      }
      patch(targetChat, (c) => ({
        ...removeQueuedItem(c, item),
        steering: false,
      }));
    } catch (error) {
      patch(targetChat, (c) => ({
        ...c,
        steering: false,
        steerError: String(error),
        ...(!c.status && c.queue?.length ? { queuePaused: true } : {}),
      }));
    }
  }

  async function interruptQueued(item: FollowUp) {
    if (!native || !status || status === "stopping" || !capabilities?.cancel) return;
    if (current.steering || !current.queue?.includes(item) || current.queue.some((q) => q.interrupt)) return;
    patch(active, (c) => promoteQueuedInterrupt(c, item));
    await stopTurn();
  }

  async function stopTurn() {
    const params = { agent, project: project.id, chat: active };
    if (status) {
      const index = turns.length - 1;
      patch(active, (c) => ({ ...c, status: "stopping" }));
      if (current.runtimeBinding || MANAGED_RUNTIME_AGENTS.has(agent)) {
        try {
          const binding = current.runtimeBinding;
          const stopState = await invoke<"sent" | "already_stopping" | "idle">(
            "runtime_stop",
            {
              agent,
              sessionId: binding?.sessionId ?? active,
              generation: binding?.generation ?? "",
            },
          );
          if (stopState === "idle") {
            dispatching.current.delete(active);
            patch(active, (c) => (c.status === "stopping" ? { ...c, status: "" } : c));
          }
        } catch (error) {
          patch(active, (c) =>
            c.status === "stopping"
              ? {
                  ...c,
                  status,
                  sendError: stringsRef.current.main.stopFailed(
                    formatError(error, stringsRef.current.errors),
                  ),
                  queuePaused: true,
                  ...(c.queue && { queue: clearQueuedInterrupt(c.queue) }),
                }
              : c,
          );
        }
        return;
      }
      try {
        const stopState = await invoke<"sent" | "already_stopping" | "idle">(
          "stop",
          params,
        );
        if (stopState === "idle") {
          setChats((prev) => {
            const cur = prev.find((c) => c.id === active);
            if (
              !cur ||
              cur.status !== "stopping" ||
              cur.turns.length !== index + 1
            ) {
              return prev;
            }
            dispatching.current.delete(active);
            return receive(prev, active, index, {
              finished: true,
              stopped: true,
            });
          });
        }
      } catch (error) {
        setChats((prev) =>
          receive(
            prev.map((c) =>
              c.id === active &&
              c.status === "stopping" &&
              c.turns.length === index + 1
                ? {
                    ...c,
                    status,
                    queuePaused: true,
                    ...(c.queue && { queue: clearQueuedInterrupt(c.queue) }),
                  }
                : c,
            ),
            active,
            index,
            { notice: stringsRef.current.main.stopFailed(formatError(error, stringsRef.current.errors)) },
          ),
        );
      }
      return;
    }
  }

  // Consume only after the ordered terminal event, including for background chats.
  const dispatching = useRef(new Set<string>());
  useEffect(() => {
    for (const chat of chats) {
      const next = chat.queue?.[0];
      const managedBlocked = Boolean(
        chat.runtimeControl && !canSendManaged(chat.runtimeControl.control),
      );
      if (
        chat.status ||
        managedBlocked ||
        chat.steering ||
        !next ||
        chat.queuePaused ||
        dispatching.current.has(chat.id)
      ) continue;
      void sendNext(chat, next, true);
    }
  }, [chats]);

  async function sendNext(chat: Chat, next: FollowUp, queued: boolean) {
    const { mode } = permissionsFor(chat);
    dispatching.current.add(chat.id);
    const { agent, project, id: active, turns } = chat;
    const params = { agent, project: project.id, chat: active };
    const { text: draft, images: sentImages } = next;
    if (selectedId.current === active) {
      follow.current = true;
      setAway(false);
    }
    const index = turns.length;
    const startedAt = Date.now();
    const requestId =
      next.requestId ??
      (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
        ? crypto.randomUUID()
        : `req-${startedAt}-${Math.random().toString(36).slice(2, 8)}`);
    if (!queued) {
      setReadState((prev) =>
        markChatRead(prev, { ...chat, updatedAt: startedAt }, startedAt),
      );
    }
    patch(active, (c) => ({
      ...c,
      status: "connecting",
      historyState: "ready",
      historyError: "",
      runningMode: mode,
      steerError: undefined,
      sendError: undefined,
      lastPromptAt: startedAt,
      updatedAt: Math.max(c.updatedAt ?? 0, startedAt),
      ...(queued
        ? { queue: c.queue?.slice(1), queuePaused: !!next.pauseAfter }
        : { draft: "", attachments: [] }),
      turns: [
        ...c.turns,
        {
          ...(MANAGED_RUNTIME_AGENTS.has(agent) ? { requestId } : {}),
          started: startedAt,
          question: draft,
          ...(sentImages.length ? { images: sentImages } : {}),
          time: new Date(startedAt).toTimeString().slice(0, 5),
          reply: "",
          notice: "",
        },
      ],
    }));

    if (MANAGED_RUNTIME_AGENTS.has(agent)) {
      try {
        const res = await invoke<{
          binding: RuntimeBinding;
          nativeId: string;
          requestId: string;
          delivered: boolean;
          control: RuntimeSnapshot;
        }>("runtime_send", {
          ...params,
          requestId,
          source: resolveChatSource(chat),
          choice: { ...next.choice, mode },
          text: draft,
          ...(sentImages.length
            ? {
                imageIds: sentImages.map((img) => img.id),
                turnIndex: index,
              }
            : {}),
        });
        dispatching.current.delete(active);
        patch(active, (c) => ({
          ...c,
          nativeId: c.nativeId ?? res.nativeId,
          runtimeBinding: res.binding,
          runtimeControl:
            latestControl(res.binding, c.runtimeControl, res.control) ?? res.control,
        }));
      } catch (error) {
        dispatching.current.delete(active);
        const msg = String(error);
        const isUnknownDelivery = msg.includes("待确认");
        patch(active, (c) => {
          const fallbackStatus = c.runtimeControl
            ? deriveManagedChatStatus(c.runtimeControl.control, "")
            : "";
          if (isUnknownDelivery || c.runtimeControl?.control.requests[requestId] === "unknown") {
            return {
              ...c,
              status: fallbackStatus,
              sendError: msg,
              queuePaused: !!c.queue?.length || c.queuePaused,
            };
          }
          const placeholderIdx = c.turns.findIndex(
            (t) => !t.turnId && t.requestId === requestId && !t.reply && !t.blocks?.length,
          );
          if (placeholderIdx < 0) {
            return {
              ...c,
              status: fallbackStatus,
              sendError: msg,
              queuePaused: !!c.queue?.length || c.queuePaused,
            };
          }
          const removed = c.turns[placeholderIdx];
          const prevTurns = [
            ...c.turns.slice(0, placeholderIdx),
            ...c.turns.slice(placeholderIdx + 1),
          ];
          const nextDraft = !removed.question
            ? c.draft
            : !c.draft
              ? removed.question
              : `${removed.question}\n${c.draft}`;
          const nextAttachments = !removed.images?.length
            ? c.attachments
            : !c.attachments?.length
              ? removed.images
              : [
                  ...removed.images,
                  ...c.attachments.filter(
                    (img) => !removed.images!.some((p) => p.id === img.id),
                  ),
                ];
          return {
            ...c,
            status: fallbackStatus,
            draft: nextDraft,
            ...(nextAttachments ? { attachments: nextAttachments } : {}),
            sendError: msg,
            lastPromptAt: prevTurns.at(-1)?.started,
            queuePaused: !!c.queue?.length || c.queuePaused,
            turns: prevTurns,
          };
        });
      }
      return;
    }

    const events = new Channel<Event>();
    let sawContext = false;
    let sawDelivered = false;
    const enqueue = eventQueue(
      (batch) => {
        if (batch.some((e) => e.contextUsage)) sawContext = true;
        const latestRateLimits = [...batch]
          .reverse()
          .find((e) => e.rateLimits)?.rateLimits;
        if (latestRateLimits) {
          setUsageByAgent((prev) => ({
            ...prev,
            [latestRateLimits.agent]: latestRateLimits,
          }));
        }

        setChats((prev) =>
          batch.reduce(
            (list, event) =>
              receive(list, active, index, event, event.receivedAt, true),
            prev,
          ),
        );
        const ended = batch.find((e) => e.finished);
        if (ended) {
          dispatching.current.delete(active);
        }
        if (ended?.error && shouldRefreshEnvOnError(ended.error)) {
          void refreshCliEnv(agent);
        }
        if (ended && ended.delivered !== false && (!ended.stopped || sawContext)) {
          if (agent !== "zcode-desktop") void loadUsage(agent, true);
        }
      },
      () => selectedId.current !== active || !foregroundRef.current,
    );
    events.onmessage = (event) => {
      if (isDeliveredEvent(event)) sawDelivered = true;
      enqueue(event);
    };
    try {
      await invoke("send", {
        ...params,
        source: resolveChatSource(chat),
        choice: { ...next.choice, mode },
        text: draft,
        ...(sentImages.length
          ? {
              imageIds: sentImages.map((img) => img.id),
              turnIndex: index,
            }
          : {}),
        events,
      });
    } catch (error) {
      enqueue({ finished: true, error: String(error), delivered: sawDelivered });
    }
  }
  return (
    <I18nProvider
      preference={settings.locale}
      onChangePreference={updateLocalePreference}
    >
      <ThemeRoot
        appRef={appRef}
        sideResizing={sideResizing}
        sideWidth={sideWidth}
        onClick={menu ? () => setMenu("") : undefined}
      >
      <div
        className={
          platform === "macos"
            ? !side
              ? "titlebar mac sideClosed"
              : "titlebar mac"
            : !side
              ? "titlebar sideClosed"
              : "titlebar"
        }
        data-tauri-drag-region
      >
        <div className="tbLeft" data-tauri-drag-region>
          <div className="tbBrand" data-tauri-drag-region>
            <img src={logo} width="18" alt="" data-tauri-drag-region />
            <strong data-tauri-drag-region>Creel</strong>
          </div>
          <div className="tbLeftTools">
            <button
              className="tbIcon"
              title={side ? strings.main.collapseSidebar : strings.main.openSidebar}
              aria-label={side ? strings.main.collapseSidebar : strings.main.openSidebar}
              aria-pressed={side}
              onClick={() => setSide(!side)}
            >
              <Icon name={side ? "panelOpen" : "panel"} />
            </button>
            <button
              className="tbIcon"
              title={strings.main.searchChatsTitle}
              aria-label={strings.main.searchChatsAria}
              aria-pressed={searchOpen}
              onClick={() => {
                setSearchScope("chats");
                setSearchOpen(true);
              }}
            >
              <Icon name="search" />
            </button>
            {!side && (
              <button
                className="tbIcon"
                title={strings.main.newChatTitle}
                aria-label={strings.main.newChatAria}
                onClick={openNewChat}
              >
                <Icon name="plus" />
              </button>
            )}
          </div>
        </div>
        <div className="tbContext" data-tauri-drag-region>
          <span
            className="clip tbBreadcrumb"
            title={project.path}
            data-tauri-drag-region
          >
            {projectName(project, strings.main.noProject)}
          </span>
          <span className="tbSlash" data-tauri-drag-region>
            /
          </span>
          <strong className="clip tbTitle" title={title} data-tauri-drag-region>
            {title}
          </strong>
          {isDesktopSource(currentSource) && (
            <span
              className="sourcePill"
              title={sourceDisplayName(currentSource, strings, registeredAgents)}
            >
              <Icon name="screen" />
              <span>
                {sourceDisplayName(currentSource, strings, registeredAgents)}
              </span>
            </span>
          )}
        </div>
        <div className="tbSpacer" data-tauri-drag-region />
        <OverviewPopover
          open={showOverview}
          onToggle={() => {
            if (!overviewFits && docked) setDock(false);
            setOverviewOpen(!showOverview);
          }}
          setOpen={setOverviewOpen}
          chat={current}
          gitStatus={gitStatus[project.id]}
          noProject={noProj}
          canStopTurn={Boolean(status) && status !== "stopping"}
          onStopTurn={() => {
            if (status && status !== "stopping") void stopTurn();
          }}
          onOpenGit={() => {
            if (noProj) return;
            setDockState((prev) =>
              openGitTab(prev, { projectId: project.id, chatId: active }),
            );
            setDock(true);
          }}
          onOpenFiles={() => {
            if (noProj) return;
            setDockState((prev) => {
              const ctx = { projectId: project.id, chatId: active };
              const firstFile = prev.tabs.find(
                (t) => t.kind === "file" && t.scopeKey === active,
              );
              if (firstFile) {
                return {
                  ...prev,
                  activeByCtx: {
                    ...prev.activeByCtx,
                    [`${project.id}:${active}`]: firstFile.id,
                  },
                };
              }
              return openEmptyFileTab(prev, ctx, strings.openFile.label);
            });
            setDock(true);
          }}
          onOpenTerminal={() => {
            setDockState((prev) =>
              openTerminalTab(prev, { projectId: project.id, chatId: active }),
            );
            setDock(true);
          }}
          onOpenSubAgent={(task) =>
            openSubAgentPreview({
              childId: task.subAgent?.threadId,
              title: task.title,
              taskId: task.locatable ? task.id : undefined,
              role: task.subAgent?.role,
              typeName: task.subAgent?.typeName,
              model: task.subAgent?.model,
              effort: task.subAgent?.effort,
              initialPrompt: task.detail,
            })
          }
          onLocateActivity={locateActivityInChat}
          onLocateTurn={(turnIndex) => {
            const el = document.querySelector<HTMLElement>(
              `[data-turn-index="${turnIndex}"]`,
            );
            if (!el) return;
            el.scrollIntoView({ behavior: "smooth", block: "start" });
            flashLocated(el);
          }}
        />
        <div className="globalTools" data-tauri-drag-region>
          <div className="tbTools">
            <ThemeToggle />
            <button
              className="tbIcon dockMaxToggle"
              disabled={!dock}
              title={
                dockMax
                  ? strings.main.restoreDockTitle
                  : strings.main.maxDockTitle
              }
              aria-label={
                dockMax ? strings.main.restoreDockAria : strings.main.maxDockAria
              }
              aria-pressed={dockMax}
              onClick={() => setDockMax((v) => !v)}
            >
              <Icon name={dockMax ? "restore" : "maximize"} />
            </button>
            <button
              className="tbIcon flip"
              title={dock ? strings.main.collapseDock : strings.main.openDock}
              aria-label={dock ? strings.main.collapseDock : strings.main.openDock}
              aria-pressed={dock}
              onClick={() => {
                if (dock) setDockMax(false);
                setDock(!dock);
              }}
            >
              <Icon name={dock ? "panelOpen" : "panel"} />
            </button>
          </div>
          {platform === "windows" && <WindowControls />}
        </div>
      </div>
      <div
        className={[
          "workspaceShell",
          !side && "sideClosed",
          !dock && "dockClosed",
          dock && dockMax && "dockMax",
          sideResizing && "sideResizing",
        ]
          .filter(Boolean)
          .join(" ")}
      >
      <aside
        ref={sideRef}
        className={navHasMoreBelow ? "navScrollMore" : undefined}
        aria-hidden={!side}
      >
          <button className="new" onClick={openNewChat}>
            <Icon name="plus" />
            {strings.chat.newChat}<kbd className="push">Ctrl K</kbd>
          </button>
          {menu === "list" && (
            <div
              className="menu listMenu"
              style={{ top: listMenuPos.top, left: listMenuPos.left }}
              role="dialog"
              aria-label={strings.main.sortAndFilter}
              onClick={(e) => e.stopPropagation()}
            >
                <div className="listMenuRow">
                  <span className="listMenuLabel">{strings.main.groupLabel}</span>
                  <div className="listSeg">
                    {(
                      [
                        ["project", strings.main.groupByProject],
                        ["none", strings.main.groupNone],
                      ] as [GroupMode, string][]
                    ).map(([v, label]) => (
                      <button
                        key={v}
                        aria-pressed={listPrefs.group === v}
                        onClick={() => setListPrefs((p) => ({ ...p, group: v }))}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="listMenuRow">
                  <span className="listMenuLabel">{strings.main.sortLabel}</span>
                  <div className="listSeg">
                    {(
                      [
                        ["desc", strings.main.sortNewest],
                        ["asc", strings.main.sortOldest],
                      ] as [SortOrder, string][]
                    ).map(([v, label]) => (
                      <button
                        key={v}
                        aria-pressed={listPrefs.order === v}
                        onClick={() => setListPrefs((p) => ({ ...p, order: v }))}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="listMenuRow">
                  <span className="listMenuLabel">
                    {strings.main.sourceLabel}
                  </span>
                  <div className="listSeg">
                    {(() => {
                      const activeProfileOwner = getProfileDescriptor(
                        listPrefs.agent,
                        registeredAgents,
                      )?.agent.id;
                      const activeGroup =
                        listPrefs.agent === "all"
                          ? "all"
                          : (activeProfileOwner ?? listPrefs.agent);
                      const items: [AgentFilter, string][] = [
                        ["all", strings.main.filterAll],
                        ...registeredAgents.map(
                          (desc): [AgentFilter, string] => [desc.id, desc.name],
                        ),
                      ];
                      return items.map(([v, label]) => (
                        <button
                          key={v}
                          aria-pressed={activeGroup === v}
                          onClick={() =>
                            setListPrefs((p) => ({ ...p, agent: v }))
                          }
                        >
                          {label}
                        </button>
                      ));
                    })()}
                  </div>
                </div>
                {listPrefs.agent !== "all" && (() => {
                  const activeDesc =
                    getAgentDescriptor(listPrefs.agent, registeredAgents) ??
                    getProfileDescriptor(listPrefs.agent, registeredAgents)?.agent;
                  if (!activeDesc || activeDesc.profiles.length <= 1) {
                    return null;
                  }
                  const subItems: [AgentFilter, string][] = [
                    [activeDesc.id, strings.main.channelAll],
                    ...activeDesc.profiles.map(
                      (p): [AgentFilter, string] => [
                        p.id,
                        p.channel === "desktop"
                          ? strings.main.channelDesktop
                          : strings.main.channelCli,
                      ],
                    ),
                  ];
                  return (
                    <div className="listMenuRow">
                      <div className="listSeg">
                        {subItems.map(([v, label]) => (
                          <button
                            key={v}
                            aria-pressed={listPrefs.agent === v}
                            onClick={() =>
                              setListPrefs((p) => ({ ...p, agent: v }))
                            }
                          >
                            {label}
                          </button>
                        ))}
                      </div>
                    </div>
                  );
                })()}
                <div className="listMenuRow">
                  <span className="listMenuLabel">{strings.main.timeLabel}</span>
                  <div className="listSeg">
                    {(
                      [
                        ["all", strings.main.filterAll],
                        ["today", strings.main.timeToday],
                        ["7d", strings.main.time7d],
                        ["30d", strings.main.time30d],
                      ] as [TimeFilter, string][]
                    ).map(([v, label]) => (
                      <button
                        key={v}
                        aria-pressed={listPrefs.time === v}
                        onClick={() => setListPrefs((p) => ({ ...p, time: v }))}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="listMenuDivider" />
                <div className="listMenuActions">
                  <button
                    disabled={unreadCount === 0}
                    onClick={() => {
                      setReadState((prev) => markAllRead(prev, history));
                      setChats((prev) =>
                        prev.some((c) => c.unread)
                          ? prev.map((c) => (c.unread ? { ...c, unread: false } : c))
                          : prev,
                      );
                      setMenu("");
                    }}
                  >
                    <Icon name="check" />
                    {unreadCount > 0
                      ? strings.main.markAllRead(unreadCount)
                      : strings.main.allRead}
                  </button>
                  {(archivedCount > 0 || listPrefs.archived) && (
                    <button
                      aria-pressed={Boolean(listPrefs.archived)}
                      onClick={() =>
                        setListPrefs((p) => ({ ...p, archived: !p.archived }))
                      }
                    >
                      <Icon name="archive" />
                      {listPrefs.archived
                        ? strings.main.viewingArchived
                        : strings.main.showArchived(archivedCount)}
                    </button>
                  )}
                  {filtersActive && (
                    <button
                      className="push"
                      onClick={() => setListPrefs(defaultListPrefs())}
                    >
                      {strings.main.resetFilters}
                    </button>
                  )}
                </div>
              </div>
            )}
          <nav
            ref={navRef}
            onScroll={(e) => {
              const el = e.currentTarget;
              setNavHasMoreBelow(
                el.scrollHeight - el.scrollTop - el.clientHeight > 2,
              );
              clearHoverCard();
              if (chatMenu) setChatMenu(null);
              if (projectMenu) setProjectMenu(null);
            }}
          >
            {hasPinnedSection && (() => {
              const isCollapsed = collapsedSections.includes("pinned");
              const renderFolder = (p: Project, projectChats: Chat[]) => {
                const pKey = projectKey(p);
                const pName = projectName(p, strings.main.noProject);
                const isFolded = foldedPaths.includes(pKey);
                const isProjMenuOpen = projectMenu?.project.id === p.id;
                const folderStatus = folderIndicatorKind(
                  projectChats,
                  readState,
                  readingId,
                  isFolded,
                );
                return (
                  <section
                    key={p.id}
                    className={isFolded ? "folderGroup folded" : "folderGroup"}
                  >
                    <div
                      className={
                        isProjMenuOpen ? "folderRow menuOpen" : "folderRow"
                      }
                      onContextMenu={(e) => {
                        e.preventDefault();
                        e.stopPropagation();
                        openProjectContextMenu(
                          normalizeProject(p),
                          e.clientX,
                          e.clientY,
                        );
                      }}
                    >
                      <button
                        type="button"
                        className="folder"
                        title={p.path}
                        aria-expanded={!isFolded}
                        onClick={() =>
                          setFoldedPaths((f) =>
                            f.includes(pKey)
                              ? f.filter((x) => x !== pKey)
                              : [...f, pKey],
                          )
                        }
                      >
                        <Icon name="folder" />
                        <span className="clip">{pName}</span>
                        <span className="folderPin" aria-hidden="true">
                          <Icon name="pin" />
                        </span>
                      </button>
                      <div className="folderEnd">
                        {folderStatus === "waiting" ? (
                          <UnreadDot
                            tone="waiting"
                            title={strings.phases.waiting_approval}
                          />
                        ) : folderStatus === "running" ? (
                          <StatusSpinner title={strings.phases.running} />
                        ) : folderStatus === "unread" ? (
                          <UnreadDot title={strings.main.hasUnread} />
                        ) : null}
                        <div className="folderActions">
                          <button
                            type="button"
                            className="folderMoreBtn"
                            title={strings.main.projectActions}
                            aria-label={strings.main.projectActions}
                            aria-haspopup="menu"
                            aria-expanded={isProjMenuOpen}
                            onClick={(e) => {
                              e.stopPropagation();
                              openProjectMenu(
                                normalizeProject(p),
                                e.currentTarget,
                              );
                            }}
                          >
                            <Icon name="more" />
                          </button>
                          <button
                            type="button"
                            className="folderAddBtn"
                            title={strings.main.newChatInProject(pName)}
                            aria-label={strings.main.newChatInProject(pName)}
                            onClick={(e) => {
                              e.stopPropagation();
                              openDraft(normalizeProject(p));
                            }}
                          >
                            <Icon name="plus" />
                          </button>
                        </div>
                      </div>
                    </div>
                    <div
                      className="folderBody"
                      aria-hidden={isFolded}
                      {...(isFolded ? { inert: true } : {})}
                    >
                      <div className="folderBodyInner">
                        {renderHistoryRows(pKey, projectChats)}
                      </div>
                    </div>
                  </section>
                );
              };
              return (
                <section
                  className={
                    isCollapsed
                      ? "rootSection pinnedSection folded"
                      : "rootSection pinnedSection"
                  }
                >
                  <div className="navSectionHead">
                    <button
                      type="button"
                      className="navSectionToggle"
                      aria-expanded={!isCollapsed}
                      onClick={() => toggleSection("pinned")}
                    >
                      <span>{strings.main.pinnedLabel}</span>
                      <span className="navSectionChevron" aria-hidden="true">
                        <Icon name="down" />
                      </span>
                    </button>
                    {toolsOnPinned && renderListTools()}
                  </div>
                  <div
                    className="folderBody"
                    aria-hidden={isCollapsed}
                    {...(isCollapsed ? { inert: true } : {})}
                  >
                    <div className="folderBodyInner">
                      {pinnedProjectItems.map((p) =>
                        renderFolder(p, pinnedProjectChats.get(p.id) ?? []),
                      )}
                      {pinnedFlatChats.map((c) => {
                        const np = normalizeProject(c.project);
                        return renderThreadRow(c, true, {
                          projectLabel: isNoProject(np)
                            ? undefined
                            : projectName(np, strings.main.noProject),
                        });
                      })}
                    </div>
                  </div>
                </section>
              );
            })()}
            {listPrefs.group === "project" ? (
              visible.length || standaloneChats.length ? (
                <>
                  {visible.length > 0 && (() => {
                    const isCollapsed = collapsedSections.includes("projects");
                    return (
                      <section
                        className={
                          isCollapsed
                            ? "rootSection projectsSection folded"
                            : "rootSection projectsSection"
                        }
                      >
                        <div className="navSectionHead">
                          <button
                            type="button"
                            className="navSectionToggle"
                            aria-expanded={!isCollapsed}
                            onClick={() => toggleSection("projects")}
                          >
                            <span>{strings.main.projectsSectionLabel}</span>
                            <span
                              className="navSectionChevron"
                              aria-hidden="true"
                            >
                              <Icon name="down" />
                            </span>
                          </button>
                          {renderListTools()}
                        </div>
                        <div
                          className="folderBody"
                          aria-hidden={isCollapsed}
                          {...(isCollapsed ? { inert: true } : {})}
                        >
                          <div className="folderBodyInner">
                            {visible.map((p) => {
                              const pKey = projectKey(p);
                              const pName = projectName(
                                p,
                                strings.main.noProject,
                              );
                              const isFolded = foldedPaths.includes(pKey);
                              const isProjMenuOpen =
                                projectMenu?.project.id === p.id;
                              const projectChats =
                                unpinnedProjectChats.get(p.id) ?? [];
                              const folderStatus = folderIndicatorKind(
                                projectChats,
                                readState,
                                readingId,
                                isFolded,
                              );
                              return (
                                <section
                                  key={p.id}
                                  className={
                                    isFolded
                                      ? "folderGroup folded"
                                      : "folderGroup"
                                  }
                                >
                                  <div
                                    className={
                                      isProjMenuOpen
                                        ? "folderRow menuOpen"
                                        : "folderRow"
                                    }
                                    onContextMenu={(e) => {
                                      e.preventDefault();
                                      e.stopPropagation();
                                      openProjectContextMenu(
                                        normalizeProject(p),
                                        e.clientX,
                                        e.clientY,
                                      );
                                    }}
                                  >
                                    <button
                                      type="button"
                                      className="folder"
                                      title={p.path}
                                      aria-expanded={!isFolded}
                                      onClick={() =>
                                        setFoldedPaths((f) =>
                                          f.includes(pKey)
                                            ? f.filter((x) => x !== pKey)
                                            : [...f, pKey],
                                        )
                                      }
                                    >
                                      <Icon name="folder" />
                                      <span className="clip">{pName}</span>
                                    </button>
                                    <div className="folderEnd">
                                      {folderStatus === "waiting" ? (
                                        <UnreadDot
                                          tone="waiting"
                                          title={
                                            strings.phases.waiting_approval
                                          }
                                        />
                                      ) : folderStatus === "running" ? (
                                        <StatusSpinner
                                          title={strings.phases.running}
                                        />
                                      ) : folderStatus === "unread" ? (
                                        <UnreadDot
                                          title={strings.main.hasUnread}
                                        />
                                      ) : null}
                                      <div className="folderActions">
                                        <button
                                          type="button"
                                          className="folderMoreBtn"
                                          title={strings.main.projectActions}
                                          aria-label={
                                            strings.main.projectActions
                                          }
                                          aria-haspopup="menu"
                                          aria-expanded={isProjMenuOpen}
                                          onClick={(e) => {
                                            e.stopPropagation();
                                            openProjectMenu(
                                              normalizeProject(p),
                                              e.currentTarget,
                                            );
                                          }}
                                        >
                                          <Icon name="more" />
                                        </button>
                                        <button
                                          type="button"
                                          className="folderAddBtn"
                                          title={strings.main.newChatInProject(
                                            pName,
                                          )}
                                          aria-label={strings.main.newChatInProject(
                                            pName,
                                          )}
                                          onClick={(e) => {
                                            e.stopPropagation();
                                            openDraft(normalizeProject(p));
                                          }}
                                        >
                                          <Icon name="plus" />
                                        </button>
                                      </div>
                                    </div>
                                  </div>
                                  <div
                                    className="folderBody"
                                    aria-hidden={isFolded}
                                    {...(isFolded ? { inert: true } : {})}
                                  >
                                    <div className="folderBodyInner">
                                      {renderHistoryRows(pKey, projectChats)}
                                    </div>
                                  </div>
                                </section>
                              );
                            })}
                          </div>
                        </div>
                      </section>
                    );
                  })()}
                  {standaloneChats.length > 0 && (() => {
                    const isCollapsed =
                      collapsedSections.includes("standalone");
                    return (
                      <section
                        className={
                          isCollapsed
                            ? "rootSection standaloneSection folded"
                            : "rootSection standaloneSection"
                        }
                      >
                        <div className="navSectionHead">
                          <button
                            type="button"
                            className="navSectionToggle"
                            aria-expanded={!isCollapsed}
                            onClick={() => toggleSection("standalone")}
                          >
                            <span>{strings.main.chatsSectionLabel}</span>
                            <span
                              className="navSectionChevron"
                              aria-hidden="true"
                            >
                              <Icon name="down" />
                            </span>
                          </button>
                          <div className="navHeadActions">
                            {visible.length === 0 && renderListTools()}
                            {noProject && (
                              <button
                                type="button"
                                className="navFilterBtn"
                                title={strings.main.newStandaloneChat}
                                aria-label={strings.main.newStandaloneChat}
                                onClick={() =>
                                  openDraft({ ...noProject, isNoProject: true })
                                }
                              >
                                <Icon name="plus" />
                              </button>
                            )}
                          </div>
                        </div>
                        <div
                          className="folderBody"
                          aria-hidden={isCollapsed}
                          {...(isCollapsed ? { inert: true } : {})}
                        >
                          <div className="folderBodyInner">
                            {renderHistoryRows(NO_PROJECT_KEY, standaloneChats)}
                          </div>
                        </div>
                      </section>
                    );
                  })()}
                </>
              ) : !hasPinnedSection ? (
                <>
                  <div className="navSectionHead">
                    <span className="navSectionLabel">
                      {strings.main.projectsSectionLabel}
                    </span>
                    {renderListTools()}
                  </div>
                  <div className="navEmpty">
                    {strings.main.noMatchingChats}
                  </div>
                </>
              ) : null
            ) : (() => {
              const isCollapsed = collapsedSections.includes("flat");
              return (
                <section
                  className={
                    isCollapsed
                      ? "rootSection flatSection folded"
                      : "rootSection flatSection"
                  }
                >
                  <div className="navSectionHead">
                    <button
                      type="button"
                      className="navSectionToggle"
                      aria-expanded={!isCollapsed}
                      onClick={() => toggleSection("flat")}
                    >
                      <span>{strings.main.chatsSectionLabel}</span>
                      <span className="navSectionChevron" aria-hidden="true">
                        <Icon name="down" />
                      </span>
                    </button>
                    {renderListTools()}
                  </div>
                  <div
                    className="folderBody"
                    aria-hidden={isCollapsed}
                    {...(isCollapsed ? { inert: true } : {})}
                  >
                    <div className="folderBodyInner">
                      {flatUnpinnedChats.length ? (
                        flatUnpinnedChats.map((c) => renderThreadRow(c, true))
                      ) : !hasPinnedSection ? (
                        <div className="navEmpty">
                          {strings.main.noMatchingChats}
                        </div>
                      ) : null}
                    </div>
                  </div>
                </section>
              );
            })()}
          </nav>
          {chatMenu &&
            (() => {
              const target =
                chats.find((c) => c.id === chatMenu.chat.id) ?? chatMenu.chat;
              const pinned = isChatPinned(pinnedKeys, target);
              const unread = isChatUnread(target, readState, readingId);
              return (
                <ContextMenu top={chatMenu.top} left={chatMenu.left}
                  triggerSelector=".threadMoreBtn, .folderMoreBtn"
                  onClose={() => setChatMenu(null)}>
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setPinnedKeys((prev) => togglePinnedChat(prev, target));
                      setChatMenu(null);
                    }}
                  >
                    <Icon name="pin" />
                    <span>
                      {pinned ? strings.main.unpinChat : strings.main.pinChat}
                    </span>
                  </button>
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      if (unread) {
                        setReadState((prev) => markChatRead(prev, target));
                        if (target.unread) {
                          patch(target.id, (prev) => ({
                            ...prev,
                            unread: false,
                          }));
                        }
                      } else {
                        setReadState((prev) => markChatUnread(prev, target));
                      }
                      setChatMenu(null);
                    }}
                  >
                    <Icon name={unread ? "check" : "chat"} />
                    <span>
                      {unread
                        ? strings.main.markRead
                        : strings.main.markUnread}
                    </span>
                  </button>
                  {(() => {
                    const archived = isChatArchived(archivedKeys, target);
                    return (
                      <button
                        type="button"
                        role="menuitem"
                        onClick={() => {
                          setArchivedKeys((prev) =>
                            toggleArchivedChat(prev, target),
                          );
                          setChatMenu(null);
                        }}
                      >
                        <Icon name="archive" />
                        <span>
                          {archived
                            ? strings.main.unarchiveChat
                            : strings.main.archiveChat}
                        </span>
                      </button>
                    );
                  })()}
                </ContextMenu>
              );
            })()}
          {projectMenu &&
            (() => {
              const target = projectMenu.project;
              const pKey = projectKey(target);
              const pinned = isProjectPinned(pinnedProjects, pKey);
              const canRemove = !isNoProject(target);
              return (
                <ContextMenu top={projectMenu.top} left={projectMenu.left}
                  triggerSelector=".threadMoreBtn, .folderMoreBtn"
                  onClose={() => setProjectMenu(null)}>
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setPinnedProjects((prev) =>
                        togglePinnedKey(prev, pKey),
                      );
                      setProjectMenu(null);
                    }}
                  >
                    <Icon name="pin" />
                    <span>
                      {pinned
                        ? strings.main.unpinProject
                        : strings.main.pinProject}
                    </span>
                  </button>
                  {canRemove && native && (
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        setProjectMenu(null);
                        void revealFile(target.id, "").catch((err) => {
                          showToast(
                            stringsRef.current.main.revealProjectFailed(
                              formatError(err, stringsRef.current.errors),
                            ),
                            true,
                          );
                        });
                      }}
                    >
                      <Icon name="folder" />
                      <span>{strings.main.revealProject}</span>
                    </button>
                  )}
                  {canRemove && (
                    <button
                      type="button"
                      role="menuitem"
                      className="menuItemDanger"
                      onClick={() => removeProject(target)}
                    >
                      <Icon name="trash" />
                      <span>{strings.main.removeProject}</span>
                    </button>
                  )}
                </ContextMenu>
              );
            })()}
          {hoverCard && (
            <div
              className="threadHoverCard"
              style={{ top: hoverCard.top, left: hoverCard.left }}
              role="tooltip"
            >
              <div className="threadHoverTitle">
                {chatTitle(hoverCard.chat, strings)}
              </div>
              <div className="threadHoverMeta">
                <Icon name="folder" />
                <span className="clip">
                  {projectName(hoverCard.chat.project, strings.main.noProject)}
                </span>
              </div>
              {(() => {
                const status = hoverCard.chat.status;
                if (status) {
                  const label =
                    strings.phases[status as ChatPhaseKey] ?? status;
                  return (
                    <div className="threadHoverMeta">
                      {status === "waiting_approval" ? (
                        <UnreadDot tone="waiting" />
                      ) : (
                        <StatusSpinner />
                      )}
                      <span>{label}</span>
                    </div>
                  );
                }
                const outcome = hoverCard.chat.turns.at(-1)?.outcome;
                if (outcome === "failed") {
                  return (
                    <div className="threadHoverMeta">
                      <UnreadDot tone="failed" />
                      <span>{strings.outcomes.failed}</span>
                    </div>
                  );
                }
                return null;
              })()}
              {(() => {
                const updated = formatFullTime(
                  chatUpdatedAt(hoverCard.chat),
                  nowTick,
                  hoverCard.chat.turns.at(-1)?.time,
                );
                return updated ? (
                  <div className="threadHoverMeta">
                    <Icon name="clock" />
                    <span>{strings.main.updatedAt(updated)}</span>
                  </div>
                ) : null;
              })()}
            </div>
          )}
          <footer className={settingsCx("sidebar-foot")}>
            <button
              type="button"
              className={settingsCx("settings-trigger")}
              title={strings.settings.title}
              onClick={() => openSettings("general")}
            >
              <Icon name="settings" />
              <span>{strings.settings.title}</span>
              {(availableVersion || hasAnyCliUpdate(cliEnv, cliLatestVersions)) && (
                <i className={settingsCx("update-dot")} role="img" aria-label={availableVersion ? strings.settings.about.updateAvailable(availableVersion) : strings.cli.agentUpdates} />
              )}
            </button>
          </footer>
        </aside>
      <div
        className={sideResizing ? "sideGrip active" : "sideGrip"}
        role="separator"
        aria-orientation="vertical"
        aria-label={strings.main.resizeSidebarAria}
        title={strings.main.resizeSidebarTitle}
        onDoubleClick={() => {
          finishSideDrag(false);
          appRef.current?.style.removeProperty("--side-w-custom");
          setSideWidth(null);
          saveSidebarWidth(null);
        }}
        onPointerDown={(e) => {
          if (e.button !== 0 || !sideRef.current || sideDragRef.current) return;
          e.preventDefault();
          e.currentTarget.setPointerCapture(e.pointerId);
          sideDragRef.current = {
            id: e.pointerId,
            x: e.clientX,
            width: sideRef.current.offsetWidth,
          };
          setSideResizing(true);
        }}
        onPointerMove={(e) => {
          const drag = sideDragRef.current;
          if (!drag || e.pointerId !== drag.id || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
          const next = clampSidebarWidth(drag.width + e.clientX - drag.x, innerWidth);
          appRef.current?.style.setProperty("--side-w-custom", `${next}px`);
        }}
        onPointerUp={(e) => {
          const drag = sideDragRef.current;
          if (!drag || e.pointerId !== drag.id || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
          sideDragRef.current = null;
          e.currentTarget.releasePointerCapture(e.pointerId);
          const next = clampSidebarWidth(drag.width + e.clientX - drag.x, innerWidth);
          if (e.clientX !== drag.x && next !== drag.width) {
            appRef.current?.style.setProperty("--side-w-custom", `${next}px`);
            setSideWidth(next);
            saveSidebarWidth(next);
            setSideResizing(false);
          } else {
            finishSideDrag(true);
          }
        }}
        onPointerCancel={(e) => {
          if (!sideDragRef.current || e.pointerId !== sideDragRef.current.id) return;
          finishSideDrag(true);
        }}
        onLostPointerCapture={(e) => {
          if (!sideDragRef.current || e.pointerId !== sideDragRef.current.id) return;
          finishSideDrag(true);
        }}
      />
      {side && (
        <button
          className="scrim"
          aria-label={strings.main.collapseSidebar}
          onClick={() => setSide(false)}
        />
      )}
      <div className="stageCard">
      <main
        ref={conversation}
        className={showOverview ? "withOverview" : undefined}
      >
        <div className="chatScrollWrap">
        <article
          ref={stream}
          onClickCapture={(e) => {
            if ((e.target as Element).closest("summary")) {
              follow.current = false;
              requestAnimationFrame(() => {
                if (selectedId.current !== active || !stream.current) return;
                follow.current = atBottom(stream.current);
                setAway(!follow.current);
              });
            }
          }}
          onScroll={(e) => {
            follow.current = atBottom(e.currentTarget);
            setAway(!follow.current);
          }}
        >
          <div className="wrap">
            {!turns.length && current.historyState === "loading" && (
              <div className="empty">
                <p>{strings.main.loadingHistory}</p>
              </div>
            )}
            {!turns.length && current.historyError && (
              <div className="empty">
                <p>{strings.main.historyFailed(formatError(current.historyError, strings.errors))}</p>
              </div>
            )}
            {!turns.length &&
              current.historyState !== "loading" &&
              !current.historyError && (
                <div className="empty">
                  <img src={logo} width="44" alt="" />
                  <h2>{strings.main.chooseAgent}</h2>
                  <div className="agentChoices">
                    {primary.map((t) => {
                      const selected =
                        t.agent === agent && t.source === currentSource;
                      const label = t.multipleTargets
                        ? sourceDisplayName(t.source, strings, registeredAgents)
                        : agentNameOf(t.agent);
                      return (
                        <button
                          key={t.source}
                          aria-pressed={selected}
                          className={
                            selected ? "choice-btn selected" : "choice-btn"
                          }
                          onClick={() => choose(t.agent, t.source)}
                        >
                          <Icon name={agentIconOf(t.agent)} />
                          {label}
                        </button>
                      );
                    })}
                    {overflow.length > 0 && (
                      <div className="agentOverflow">
                        <button
                          className="choice-btn"
                          title={strings.main.moreAgents}
                          aria-label={strings.main.moreAgents}
                          aria-expanded={menu === "agents"}
                          onClick={(event) => {
                            event.stopPropagation();
                            setMenu(menu === "agents" ? "" : "agents");
                          }}
                        >
                          <Icon name="more" />
                        </button>
                        {menu === "agents" && (
                          <div className="menu">
                            {overflow.map((t) => (
                              <button key={t.source} onClick={() => choose(t.agent, t.source)}>
                                <Icon name={agentIconOf(t.agent)} />
                                {t.multipleTargets
                                  ? sourceDisplayName(t.source, strings, registeredAgents)
                                  : agentNameOf(t.agent)}
                              </button>
                            ))}
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                  {native && areBothCliUnavailable(cliEnv) && (
                    <div className="emptyCliHint">
                      <p>{strings.main.noCliBanner}</p>
                      <button
                        type="button"
                        className="btn emptyCliBtn"
                        onClick={() => openSettings("cli")}
                      >
                        <Icon name="term" />
                        <span>{strings.main.openCliSettings}</span>
                      </button>
                    </div>
                  )}
                </div>
              )}
            {turns.map((t, i) => (
              <section key={`${active}-${i}`} data-turn-index={i}>
                {(t.question.trim() || !!t.images?.length) && (
                <div className="questionBlock">
                  <div className="question">
                    {t.images && t.images.length > 0 && (
                      <div className="questionImages">
                        {t.images.map((img) => (
                          <QuestionImage
                            key={img.id}
                            src={imageSrc(img)}
                            alt={img.name || strings.main.attachedImageAlt}
                            missing={img.missing}
                            missingLabel={strings.main.imageMissing}
                            clickZoomTitle={strings.main.clickZoom}
                            onPreview={() => setPreviewImg(img)}
                            onContextMenu={(e) => openImageContextMenu(img, e)}
                          />
                        ))}
                      </div>
                    )}
                    {t.question && (
                      <div className="questionText">
                        {(noProj
                          ? [t.question]
                          : splitMentions(t.question, project.path)
                        ).map((part, idx) => {
                          if (typeof part !== "string") {
                            const label = part.ref.line
                              ? `${baseName(part.ref.path)}:${part.ref.line}`
                              : baseName(part.ref.path);
                            return (
                              <button
                                key={`m-${idx}`}
                                type="button"
                                className={`${mentionStyles.mentionPill} mentionPill`}
                                title={strings.markdown.clickToPreview(
                                  `${part.ref.path}${part.ref.line ? `:${part.ref.line}` : ""}`,
                                )}
                                onClick={() =>
                                  openFilePreview(part.ref.path, part.ref.line)
                                }
                              >
                                <Icon name="file" />
                                <span className={mentionStyles.mentionPillText}>{label}</span>
                              </button>
                            );
                          }
                          return splitSlashCommands(part, catalog?.commands).map(
                            (sp, sidx) => {
                              if (typeof sp === "string") return sp;
                              const cmd = sp.command;
                              const iconName = commandIconName(cmd);
                              const label = cmd.displayName || cmd.name;
                              const canPreview =
                                isSkillCommand(cmd) && Boolean(cmd.path);
                              if (canPreview && cmd.path) {
                                const targetPath = cmd.path;
                                return (
                                  <button
                                    key={`s-${idx}-${sidx}`}
                                    type="button"
                                    className={mentionStyles.skillPill}
                                    title={strings.markdown.clickToPreview(
                                      targetPath,
                                    )}
                                    onClick={() => openFilePreview(targetPath)}
                                  >
                                    <Icon name={iconName} />
                                    <span className={mentionStyles.skillPillText}>
                                      {label}
                                    </span>
                                  </button>
                                );
                              }
                              return (
                                <span
                                  key={`s-${idx}-${sidx}`}
                                  className={`${mentionStyles.skillPill} ${mentionStyles.isCommand}`}
                                  title={cmd.description || `/${cmd.name}`}
                                >
                                  <Icon name={iconName} />
                                  <span className={mentionStyles.skillPillText}>{label}</span>
                                </span>
                              );
                            },
                          );
                        })}
                      </div>
                    )}
                  </div>
                  <MessageActions
                    text={t.question || undefined}
                    ts={t.started}
                    fallbackTime={t.time}
                    label={strings.reply.copyMessage}
                    align="right"
                  />
                </div>
                )}
                {t.guidance?.map((text, j) => (
                  <div className="questionBlock" key={j}>
                    <div className="question"><small>{strings.main.steer}</small>
                      <div className="questionText">{text}</div>
                    </div>
                  </div>
                ))}
                <div className="answerBlock">
                  <Reply
                    onFork={native && current.nativeId && !current.status && current.historyState === "ready" && !forking &&
                      (agent === "codex" || (agent === "agy" && i === turns.length - 1))
                      ? () => forkSession(i + 1) : undefined}
                    agent={agent}
                    turn={t}
                    status={i === turns.length - 1 ? status : ""}
                    onApprove={respondPermission}
                    projectId={native ? project.id : undefined}
                    projectPath={project.path}
                    onOpenFile={native ? openFilePreview : undefined}
                    onOpenUrl={native ? openWebUrl : undefined}
                    onOpenDiff={openDiffPreview}
                    onPreviewImage={(src, image) => {
                      setPreviewImg(null);
                      setPreviewExternalImg({ src, image });
                    }}
                    onImageContextMenu={openImageContextMenu}
                    onOpenSubAgent={
                      native
                        ? (item) =>
                            openSubAgentPreview({
                              childId: item.subAgent?.threadId,
                              title:
                                item.subAgent?.role ||
                                item.label ||
                                item.subAgent?.path ||
                                item.subAgent?.typeName ||
                                "Sub-agent",
                              taskId: item.id,
                              role: item.subAgent?.role,
                              typeName: item.subAgent?.typeName,
                              model: item.subAgent?.model,
                              effort: item.subAgent?.effort,
                              initialPrompt: item.detail,
                            })
                        : undefined
                    }
                  />
                </div>
              </section>
            ))}
          </div>
        </article>
        <TurnIndicator
          agent={agent}
          live={!!status}
          turns={turns}
          scrollRef={stream}
          activeKey={active}
          onJump={(index) => {
            const el = stream.current;
            if (!el) return;
            const target = el.querySelector<HTMLElement>(
              `section[data-turn-index="${index}"]`,
            );
            if (!target) return;
            follow.current = false;
            setAway(true);
            const nextTop = Math.max(
              0,
              el.scrollTop +
                (target.getBoundingClientRect().top -
                  el.getBoundingClientRect().top) -
                16,
            );
            el.scrollTop = nextTop;
          }}
        />
        </div>
        <div className="wrap composer">
          {away && (
            <button
              className="jump"
              title={strings.main.scrollBottom}
              onClick={() => {
                follow.current = true;
                stream.current!.scrollTop = stream.current!.scrollHeight;
                setAway(false);
              }}
            >
              <Icon name="down" />
            </button>
          )}
          {native &&
            !areBothCliUnavailable(cliEnv) &&
            (() => {
              const notice = cliInlineNotice(cliEnv[agent], strings);
              if (!notice) return null;
              const running = cliLogin[agent]?.phase === "running";
              return (
                <div className="cliInlineBanner" role="status">
                  <Icon name="term" />
                  <span className="clip">{notice.text}</span>
                  <div className="cliInlineActions">
                    {notice.action === "login" ? (
                      running ? (
                        <>
                          <button type="button" disabled>
                            {strings.cli.waitingBrowser}
                          </button>
                          <button
                            type="button"
                            onClick={() => void handleCancelCliLogin(agent)}
                          >
                            {strings.common.cancel}
                          </button>
                        </>
                      ) : (
                        <>
                          <button
                            type="button"
                            className="primary"
                            onClick={() => void handleStartCliLogin(agent)}
                          >
                            {strings.cli.signIn}
                          </button>
                          <button
                            type="button"
                            onClick={() => openSettings("cli")}
                          >
                            {strings.main.cliSettingsShort}
                          </button>
                        </>
                      )
                    ) : (
                      <button
                        type="button"
                        className="primary"
                        onClick={() => openSettings("cli")}
                      >
                        {strings.main.goLocate}
                      </button>
                    )}
                  </div>
                </div>
              );
            })()}
          <div className="context">
            <button
              title={noProj ? strings.main.noProjectTitle : project.path}
              onClick={(e) => {
                e.stopPropagation();
                setMenu(menu === "workspace" ? "" : "workspace");
              }}
            >
              <Icon name={noProj ? "chat" : "folder"} />
              <span className="clip">{projectName(project, strings.main.noProject)}</span>
              <Icon name="down" />
            </button>
            {native && !noProj && (
              <BranchPicker
                project={project.id}
                projectLabel={projectName(project, strings.main.noProject)}
                status={gitStatus[project.id]}
                busy={!!status}
                open={menu === "branch"}
                toggle={() => setMenu(menu === "branch" ? "" : "branch")}
                close={() => setMenu("")}
                onStatus={(next) =>
                  setGitStatus((prev) => ({ ...prev, [project.id]: next }))
                }
                onChanged={() => setGitSync((n) => n + 1)}
              />
            )}
            {menu === "workspace" && (
              <div className="menu workspace">
                <small>
                  {turns.length ? strings.main.switchCreatesNewChat : strings.main.selectProject}
                </small>
                <div className="workspaceList">
                  {projects
                    .filter((p) => !isNoProject(p))
                    .map((p) => (
                      <button
                        key={p.id}
                        className={p.id === project.id ? "active" : undefined}
                        title={p.path}
                        onClick={() => switchProject(p)}
                      >
                        <Icon name="folder" />
                        <span className="clip">{projectName(p, strings.main.noProject)}</span>
                      </button>
                    ))}
                </div>
                <div className="menuDivider" role="separator" />
                <button
                  disabled={!native}
                  title={strings.main.openLocalFolder}
                  onClick={pick}
                >
                  <Icon name="plus" />
                  <span className="clip">{strings.main.newProject}</span>
                </button>
                {noProject && (
                  <>
                    <div className="menuDivider" role="separator" />
                    <button
                      key={`no-project-${noProject.id}`}
                      className={noProj ? "active" : undefined}
                      title={strings.main.noProjectTitle}
                      onClick={() => switchProject(noProject)}
                    >
                      <Icon name="chat" />
                      <span className="clip">{strings.main.noProject}</span>
                    </button>
                  </>
                )}
              </div>
            )}
          </div>
          <div className="box">
            {!!current.queue?.length && (
              <div className="followQueue">
                {current.queuePaused && !status && (
                  <button onClick={() => patch(active, c => ({ ...c, queuePaused: false }))}>
                    {strings.main.resumeQueue}
                  </button>
                )}
                {(() => {
                  const hasInterrupt = current.queue.some((q) => q.interrupt);
                  const canAct = native && !!status && status !== "stopping" && !current.steering && !hasInterrupt;
                  return current.queue.map((item, i) => {
                    const showSteer = !!status && !!canSteer && canSteerQueued(item);
                    const showSendNow = !!status && !!capabilities?.cancel;
                    return (
                      <div key={i}>
                        <small>{item.interrupt ? strings.main.interruptSend : strings.main.queueSend}</small>
                        <span className="clip" title={item.text}>{item.text || item.images.map(img => img.name).join(", ")}</span>
                        {showSteer && (
                          <button
                            className="followQueueAction"
                            disabled={!canAct || !steerTurnId}
                            title={!steerTurnId ? strings.main.waitTurn : strings.main.steerQueuedHint}
                            onClick={() => void steerQueued(item)}
                          >
                            {strings.main.steer}
                          </button>
                        )}
                        {showSendNow && (
                          <button
                            className="followQueueAction"
                            disabled={!canAct}
                            title={strings.main.interruptSendTitle}
                            onClick={() => void interruptQueued(item)}
                          >
                            {strings.main.sendNow}
                          </button>
                        )}
                        <button
                          className="followQueueRemove"
                          title={strings.main.removeQueued}
                          disabled={(!!item.interrupt && !!status) || !!current.steering}
                          onClick={() => patch(active, c => removeQueuedItem(c, item))}
                        >
                          <Icon name="x" />
                        </button>
                      </div>
                    );
                  });
                })()}
              </div>
            )}
            {current.steerError && <div className="attNotice">{current.steerError}</div>}
            {current.sendError && (
              <div className="attNotice">
                {strings.main.sendUndelivered(formatError(current.sendError, strings.errors))}
              </div>
            )}
            {attachments.length > 0 && (
              <div className="composerAttachments" aria-label={strings.main.pendingImagesAria}>
                {attachments.map((img) => {
                  const src = imageSrc(img);
                  return (
                    <div key={img.id} className="attThumb">
                      <button
                        type="button"
                        className="attThumbBtn"
                        title={img.name || strings.main.clickZoom}
                        onClick={() => src && setPreviewImg(img)}
                        onContextMenu={
                          src ? (e) => openImageContextMenu(img, e) : undefined
                        }
                      >
                        {src ? (
                          <img src={src} alt={img.name || strings.main.pendingImageAlt} />
                        ) : (
                          <Icon name="file" />
                        )}
                      </button>
                      <button
                        type="button"
                        className="attRemove"
                        aria-label={strings.main.removeImage}
                        title={strings.main.removeImage}
                        onClick={() => removeAttachment(active, img.id)}
                      >
                        <Icon name="x" />
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
            {attNotice && <div className="attNotice">{attNotice}</div>}
            <ComposerInput
              ref={input}
              placeholder={
                noProj
                  ? strings.main.composerPlaceholderNoProj(agentNameOf(agent))
                  : strings.main.composerPlaceholder(agentNameOf(agent))
              }
              value={draft}
              projectId={project.id}
              projectPath={project.path}
              recentFiles={noProj ? [] : (dockState.recentFiles[project.id] ?? [])}
              native={native}
              disableMentions={noProj}
              commands={catalog?.commands}
              onChange={(next) =>
                patch(active, (c) => ({ ...c, draft: next }))
              }
              onSubmit={submit}
              onOpenFile={openFilePreview}
              onPasteImages={handlePasteImages}
            />
            <div className="row">
              {menu === "plus" && (
                <div
                  className="menu plusMenu"
                  role="menu"
                  onClick={(e) => e.stopPropagation()}
                >
                  {!noProj && (
                    <button
                      role="menuitem"
                      onClick={() => {
                        setMenu("");
                        input.current?.trigger("@");
                      }}
                    >
                      <span className="menuGlyph" aria-hidden="true">
                        @
                      </span>
                      {strings.main.referenceFile}
                    </button>
                  )}
                  <button
                    role="menuitem"
                    onClick={() => {
                      setMenu("");
                      input.current?.trigger("/");
                    }}
                  >
                    <span className="menuGlyph" aria-hidden="true">
                      /
                    </span>
                    {strings.main.invokeSkill}
                  </button>
                  <div className="menuDivider" role="separator" />
                  <div
                    className="submenuWrap"
                    onMouseEnter={() => {
                      clearAgentSubTimer();
                      setAgentSubOpen(true);
                    }}
                    onMouseLeave={() => {
                      clearAgentSubTimer();
                      agentSubTimer.current = window.setTimeout(() => {
                        setAgentSubOpen(false);
                        agentSubTimer.current = null;
                      }, 150);
                    }}
                  >
                    <button
                      role="menuitem"
                      aria-haspopup="menu"
                      aria-expanded={agentSubOpen}
                      className={agentSubOpen ? "active" : undefined}
                      onClick={() => setAgentSubOpen((v) => !v)}
                    >
                      <Icon name={agentIconOf(agent)} />
                      <span>{strings.main.switchAgent}</span>
                      <Icon name="right" />
                    </button>
                    {agentSubOpen && (
                      <div className="menu submenu" role="menu">
                        {turns.length > 0 && <small>{strings.main.switchNewChatHint}</small>}
                        {createTargets.map((t) => {
                          const checked =
                            t.agent === agent && t.source === currentSource;
                          const label = t.multipleTargets
                            ? sourceDisplayName(
                                t.source,
                                strings,
                                registeredAgents,
                              )
                            : agentNameOf(t.agent);
                          return (
                            <button
                              key={t.source}
                              role="menuitemradio"
                              aria-checked={checked}
                              onClick={() => choose(t.agent, t.source)}
                            >
                              <Icon name={agentIconOf(t.agent)} />
                              <span>{label}</span>
                              {checked && <Icon name="check" />}
                            </button>
                          );
                        })}
                      </div>
                    )}
                  </div>
                </div>
              )}
              <button
                className="plusBtn"
                title={strings.main.moreActionsTitle}
                aria-label={strings.main.moreActionsAria}
                aria-haspopup="menu"
                aria-expanded={menu === "plus"}
                onClick={(e) => {
                  e.stopPropagation();
                  setMenu(menu === "plus" ? "" : "plus");
                }}
              >
                <Icon name="plus" />
              </button>
              {native && permissionModes.length > 0 && (
                <Select
                  label={strings.main.permissionMode}
                  header={strings.main.permissionHeader(agentNameOf(agent))}
                  variant="ghost"
                  placement="top"
                  align="left"
                  minWidth={0}
                  showArrow={false}
                  value={effectiveMode}
                  options={permissionModes.map((m) => {
                    const loc =
                      strings.permissionModes[m.value as PermissionModeKey];
                    return {
                      value: m.value,
                      label: loc?.name ?? m.name ?? m.value,
                      description: loc?.description ?? m.description,
                      tone: m.tone,
                    };
                  })}
                  onChange={changeMode}
                />
              )}
              <ModelPicker
                chat={current}
                icon={agentIconOf(agent)}
                native={native}
                menu={menu}
                setMenu={setMenu}
                loadModels={loadModels}
                changeLevel={changeLevel}
              />
              {native && (
                <UsagePopover
                  open={menu === "usage"}
                  toggle={() => {
                    const next = menu === "usage" ? "" : "usage";
                    setMenu(next);
                    if (next === "usage") void loadUsage(agent, false);
                  }}
                  contextUsage={current.contextUsage}
                  hasHistory={turns.length > 0}
                  supportsQuota={
                    getAgentDescriptor(agent, registeredAgents)?.capabilities
                      .quotaUsage ?? true
                  }
                  usage={usageByAgent[agent]}
                  loading={usageLoading[agent]}
                  error={usageError[agent]}
                  now={nowTick}
                  onRefresh={() => void loadUsage(agent, true)}
                />
              )}
              <button
                className="send"
                disabled={
                  status ? !native || !capabilities?.cancel || status === "stopping" : !canSend
                }
                title={status ? strings.main.stop : strings.main.send}
                onClick={() => status ? void stopTurn() : void submit()}
              >
                <Icon name={status ? "stop" : "up"} />
              </button>
              {status && hasInput && (
                <div className="followActions">
                  <button className="send" disabled={!canSend} title={strings.main.queueSend}
                    onClick={() => void submit()}><Icon name="up" /></button>
                  {canRedirect && <button disabled={!canSend} title={strings.main.sendOptions} aria-expanded={menu === "follow"}
                    onClick={e => { e.stopPropagation(); setMenu(menu === "follow" ? "" : "follow"); }}>
                    <Icon name="down" />
                  </button>}
                  {canRedirect && menu === "follow" && (
                    <div className="menu followMenu">
                      <button disabled={!canSend} onClick={() => void submit()}>
                        {strings.main.queueSend}<kbd>Enter</kbd>
                      </button>
                      <button disabled={!canSend || !!steerHint} title={steerHint || undefined}
                        onClick={() => void submit(true)}>
                        {canSteer ? strings.main.steer : strings.main.interruptSend}<kbd>Ctrl + Enter</kbd>
                      </button>
                    </div>
                  )}
                </div>
              )}
            </div>
          </div>
          <footer>
            {native
              ? problem
                ? catalog
                  ? strings.main.footerSwitchFailed
                  : strings.main.footerModelsFailed
                : status === "waiting_approval"
                  ? strings.main.footerWaitingApproval
                  : strings.main.footerDefaultDeny
              : strings.main.footerDesktopOnly}
            {status && current.runningMode !== effectiveMode && <span role="status">{strings.main.footerModePending}</span>}
            <span className="push">{strings.main.shiftEnterNewline}</span>
          </footer>
        </div>
      </main>
      {native && (
        <FileActions.Provider value={fileActionsValue}>
        <DockPanel
          dockOpen={dock}
          state={dockState}
          setState={setDockState}
          ctx={{ projectId: project.id, chatId: active }}
          noProject={noProj}
          projectPath={project.path}
          projectLabel={projectName(project, strings.main.noProject)}
          chat={current}
          chatTitle={title}
          maximized={dock && dockMax}
          onShowChat={() => setDockMax(false)}
          onLocateActivity={locateActivityInChat}
          onOpenDiff={openDiffPreview}
          activity={status}
          gitDrafts={gitDrafts.current}
          gitStatus={gitStatus}
          gitSync={gitSync}
          gitAutoFetch={settings.gitAutoFetch ?? "upstream"}
          onGitStatus={(pid, next) =>
            setGitStatus((prev) => ({ ...prev, [pid]: next }))
          }
          onGitDraft={(_pid, text) => {
            const key = projectKey(project);
            const nextGit = { ...savedDraftsRef.current.git };
            if (text) nextGit[key] = text;
            else delete nextGit[key];
            savedDraftsRef.current = { ...savedDraftsRef.current, git: nextGit };
            scheduleDraftSave();
          }}
          width={dockWidth}
          onWidthChange={setDockWidth}
          fileTreeWidth={fileTreeWidth}
          onFileTreeWidthChange={setFileTreeWidth}
          onRequestOpenFileSearch={() => {
            if (noProj) return;
            setSearchScope("files");
            setSearchOpen(true);
          }}
          close={() => {
            setDockMax(false);
            setDock(false);
          }}
        />
        </FileActions.Provider>
      )}
      </div>
      </div>
      {(() => {
        const effectiveScope: "chats" | "files" =
          searchScope === "files" && native && !noProj ? "files" : "chats";
        const trimmedSearch = search.trim();
        const recentFiles = dockState.recentFiles[project.id] ?? [];
        const fileList = trimmedSearch ? fileSearchResults : recentFiles;
        const activeListLen =
          effectiveScope === "files" ? fileList.length : searchResults.length;

        function pickFileHit(relPath: string) {
          setSearchOpen(false);
          const ctx = { projectId: project.id, chatId: active };
          const curId = activeTabId(dockState, ctx);
          const curTab = curId
            ? visibleTabs(dockState, ctx).find((t) => t.id === curId)
            : undefined;
          const replaceId =
            curTab?.kind === "file" && !curTab.payload.path
              ? curTab.id
              : undefined;
          setDockState((prev) =>
            openFileTab(prev, ctx, relPath, undefined, false, replaceId),
          );
          setDock(true);
        }

        function switchSearchScope(next: "chats" | "files") {
          setSearchScopeMenuOpen(false);
          if (next === "files" && (!native || noProj)) return;
          setSearchScope(next);
          setSearchIdx(0);
          requestAnimationFrame(() => searchInput.current?.focus());
        }

        return (
          <dialog
            ref={searchDialog}
            className="searchDialog"
            aria-label={
              effectiveScope === "files"
                ? strings.openFile.label
                : strings.main.searchChatsAria
            }
            onCancel={(e) => {
              e.preventDefault();
              if (searchScopeMenuOpen) {
                setSearchScopeMenuOpen(false);
              } else {
                setSearchOpen(false);
              }
            }}
            onClick={(e) => {
              if (e.target === e.currentTarget) setSearchOpen(false);
            }}
          >
            <div className="searchHead">
              <div className="searchScopeWrap">
                <button
                  type="button"
                  className="searchScopeBtn"
                  aria-label={strings.openFile.switchScopeAria}
                  aria-haspopup="menu"
                  aria-expanded={searchScopeMenuOpen}
                  onClick={() => setSearchScopeMenuOpen((v) => !v)}
                >
                  <span>
                    {effectiveScope === "files"
                      ? strings.openFile.scopeFiles
                      : strings.openFile.scopeChats}
                  </span>
                  <Icon name="down" />
                </button>
                {searchScopeMenuOpen && (
                  <div className="searchScopeMenu" role="menu">
                    <button
                      type="button"
                      role="menuitemradio"
                      aria-checked={effectiveScope === "chats"}
                      className={
                        effectiveScope === "chats"
                          ? "searchScopeItem active"
                          : "searchScopeItem"
                      }
                      onClick={() => switchSearchScope("chats")}
                    >
                      <span>{strings.openFile.scopeChats}</span>
                      {effectiveScope === "chats" && <Icon name="check" />}
                    </button>
                    {native && !noProj && (
                      <button
                        type="button"
                        role="menuitemradio"
                        aria-checked={effectiveScope === "files"}
                        className={
                          effectiveScope === "files"
                            ? "searchScopeItem active"
                            : "searchScopeItem"
                        }
                        onClick={() => switchSearchScope("files")}
                      >
                        <span>{strings.openFile.scopeFiles}</span>
                        {effectiveScope === "files" && <Icon name="check" />}
                      </button>
                    )}
                  </div>
                )}
              </div>
              <input
                ref={searchInput}
                type="search"
                placeholder={
                  effectiveScope === "files"
                    ? strings.openFile.placeholder
                    : strings.main.searchPlaceholder
                }
                value={search}
                onChange={(e) => {
                  setSearch(e.target.value);
                  setSearchIdx(0);
                }}
                onKeyDown={(e) => {
                  if (!activeListLen) return;
                  if (e.key === "ArrowDown") {
                    e.preventDefault();
                    setSearchIdx((i) => Math.min(i + 1, activeListLen - 1));
                  } else if (e.key === "ArrowUp") {
                    e.preventDefault();
                    setSearchIdx((i) => Math.max(i - 1, 0));
                  } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    if (effectiveScope === "files") {
                      const picked = fileList[searchIdx];
                      if (picked) pickFileHit(picked);
                    } else {
                      const picked = searchResults[searchIdx];
                      if (picked) openSearchHit(picked);
                    }
                  }
                }}
              />
              {effectiveScope === "files"
                ? fileSearchLoading && (
                    <small className="searchStatus">
                      {strings.openFile.searching}
                    </small>
                  )
                : searching && (
                    <small className="searchStatus">
                      {strings.main.searching}
                    </small>
                  )}
              <kbd>Esc</kbd>
            </div>
            <div className="searchResults">
              {effectiveScope === "files" ? (
                <>
                  {!trimmedSearch && fileList.length > 0 && (
                    <div className={dockCx("openFileGroup")}>
                      {strings.openFile.recentGroup}
                    </div>
                  )}
                  {fileSearchError ? (
                    <div className="searchEmpty">{fileSearchError}</div>
                  ) : fileList.length ? (
                    fileList.map((relPath, i) => {
                      const name = baseName(relPath);
                      const dir = relPath.includes("/")
                        ? relPath.slice(0, relPath.lastIndexOf("/"))
                        : "";
                      return (
                        <button
                          key={relPath}
                          className={
                            i === searchIdx ? "searchItem active" : "searchItem"
                          }
                          onMouseEnter={() => setSearchIdx(i)}
                          onClick={() => pickFileHit(relPath)}
                        >
                          <Icon name="file" />
                          <div className="searchText">
                            <div className="searchRow">
                              <span className="clip">
                                {highlight(name, trimmedSearch)}
                              </span>
                              {dir && (
                                <span className={dockCx("openFileDir clip")}>
                                  {highlight(dir, trimmedSearch)}
                                </span>
                              )}
                            </div>
                          </div>
                        </button>
                      );
                    })
                  ) : (
                    <div className="searchEmpty">
                      {trimmedSearch
                        ? fileSearchLoading
                          ? strings.openFile.searchingFiles
                          : strings.openFile.noMatches
                        : strings.openFile.emptyRecent}
                    </div>
                  )}
                </>
              ) : searchResults.length ? (
                searchResults.map((c, i) => (
                  <button
                    key={c.key}
                    className={
                      i === searchIdx ? "searchItem active" : "searchItem"
                    }
                    onMouseEnter={() => setSearchIdx(i)}
                    onClick={() => openSearchHit(c)}
                  >
                    <Icon name={agentIconOf(c.agent)} />
                    <div className="searchText">
                      <div className="searchRow">
                        <span className="clip">{highlight(c.title, search)}</span>
                        <span className="searchMeta clip">
                          <Icon name={c.project.isNoProject ? "chat" : "folder"} />
                          <span className="clip">
                            {projectName(c.project, strings.main.noProject)}
                          </span>
                        </span>
                        <span className="searchTime">
                          {relativeTime(c.updatedAt, strings.sidebar.justNow)}
                        </span>
                      </div>
                      {c.snippet && (
                        <div className="searchSnippet clip">
                          {highlight(c.snippet, search)}
                        </div>
                      )}
                    </div>
                  </button>
                ))
              ) : (
                <div className="searchEmpty">
                  {searching
                    ? strings.main.searchingContent
                    : strings.main.noMatchingChats}
                </div>
              )}
            </div>
          </dialog>
        );
      })()}
      <SettingsDialog
        tasksRunning={chats.some((chat) => Boolean(chat.status)) ||
          [cliUpdate, cliInstall, cliLogin].some((tasks) => Object.values(tasks).some((item) => item?.phase === "running"))}
        suspended={settingsSuspended}
        open={settingsOpen}
        onClose={() => {
          setSettingsSuspended(false);
          setSettingsOpen(false);
        }}
        settings={settings}
        onChange={updateSettings}
        initialSection={settingsSection}
        cliEnv={cliEnv}
        cliLatestVersions={cliLatestVersions}
        cliChecking={cliChecking}
        cliLogin={cliLogin}
        cliUpdate={cliUpdate}
        cliInstall={cliInstall}
        cliError={cliError}
        proxyConfig={proxyConfigState}
        proxyError={proxyError}
        onSaveProxy={handleSaveProxyConfig}
        onSectionChange={(next) => {
          setSettingsSection(next);
          if (next === "cli" || next === "general") {
            void refreshProxyConfig();
          }
          if (next === "cli" && native && !cliChecking) {
            setCliError("");
            void refreshCliEnv();
          } else if (next === "storage" && native) {
            setStorageNotice("");
            void refreshStorageStats();
          }
        }}
        onRecheckCli={(target) => {
          setCliError("");
          void refreshCliEnv(target, true);
        }}
        onPickCli={(target) => void handlePickCli(target)}
        onClearCli={(target) => void handleClearCli(target)}
        onStartCliLogin={(target) => void handleStartCliLogin(target)}
        onCancelCliLogin={(target) => void handleCancelCliLogin(target)}
        onStartCliUpdate={installingDesktop ? undefined : (target) => void handleStartCliUpdate(target)}
        onCancelCliUpdate={(target) => void handleCancelCliUpdate(target)}
        onStartCliInstall={(target) => void handleStartCliInstall(target)}
        onCancelCliInstall={(target) => void handleCancelCliInstall(target)}
        onOpenOnboarding={openOnboardingPreview}
        storageStats={storageStats}
        storageLoading={storageLoading}
        storageBusy={storageBusy}
        storageNotice={storageNotice}
        storageError={storageError}
        onRefreshStorage={() => void refreshStorageStats()}
        onPickStorageDir={() => void handlePickStorageDir()}
        onResetStorageDir={() => void handleResetStorageDir()}
        onOpenStorageDir={() => void handleOpenStorageDir()}
        onUpdateStoragePolicy={(bytes, days) =>
          void handleUpdateStoragePolicy(bytes, days)
        }
        onCleanupStorage={(mode) => void handleCleanupStorage(mode)}
      />
      <OnboardingDialog
        cliLatestVersions={cliLatestVersions}
        open={onboardingOpen}
        logoSrc={logo}
        cliEnv={cliEnv}
        cliChecking={cliChecking}
        cliLogin={cliLogin}
        cliUpdate={cliUpdate}
        cliInstall={cliInstall}
        cliError={cliError}
        projectCount={projects.filter((p) => !isNoProject(p)).length}
        storageStats={storageStats}
        storageLoading={storageLoading}
        storageBusy={storageBusy}
        storageError={storageError}
        onRecheckCli={(target) => {
          setCliError("");
          void refreshCliEnv(target, true);
        }}
        onPickCli={(target) => void handlePickCli(target)}
        onClearCli={(target) => void handleClearCli(target)}
        onStartCliLogin={(target) => void handleStartCliLogin(target)}
        onCancelCliLogin={(target) => void handleCancelCliLogin(target)}
        onStartCliUpdate={installingDesktop ? undefined : (target) => void handleStartCliUpdate(target)}
        onCancelCliUpdate={(target) => void handleCancelCliUpdate(target)}
        onStartCliInstall={(target) => void handleStartCliInstall(target)}
        onCancelCliInstall={(target) => void handleCancelCliInstall(target)}
        onPickProject={() => void pick()}
        onPickStorageDir={() => void handlePickStorageDir()}
        onComplete={completeOnboarding}
      />
      {(previewImg || previewExternalImg) && (
        <ImageLightbox
          src={previewImg ? imageSrc(previewImg) : previewExternalImg!.src}
          alt={
            (previewImg ?? previewExternalImg!.image).name ||
            strings.main.attachedImageAlt
          }
          menuOpen={Boolean(imageMenu)}
          onClose={() => {
            setPreviewImg(null);
            setPreviewExternalImg(null);
          }}
          onContextMenu={(e) =>
            openImageContextMenu(
              previewImg ?? previewExternalImg!.image,
              e,
              true,
            )
          }
        />
      )}
      {imageMenu && (
        <ImageContextMenu
          state={imageMenu}
          native={native}
          onCopy={handleCopyImage}
          onOpenInTab={(img) => {
            setPreviewExternalImg(null);
            handleOpenImageInTab(img);
          }}
          onReveal={handleRevealImage}
          onSaveAs={handleSaveImageAs}
          onClose={closeImageMenu}
        />
      )}
      {actionToast && (
        <div
          className={actionToast.error ? "actionToast error" : "actionToast"}
          role="status"
          aria-live="polite"
        >
          {actionToast.text}
        </div>
      )}
      </ThemeRoot>
    </I18nProvider>
  );
}

import logo from "./logo.svg";
const root = createRoot(document.getElementById("root")!);
async function start() {
  const native = isTauri();
  // 设置会按已注册助手过滤权限和模型，首次渲染前必须拿到完整描述符。
  if (native) await loadRegisteredAgents();
  const path = native ? await invoke<string>("initial_folder") : getStrings(resolveLocale(loadSettings().locale)).main.browserPreview;
  const noProject = native
    ? await invoke<Project>("no_project_folder").catch(() => null)
    : null;
  const savedWorkspace = loadWorkspace();
  const restoredProjects =
    native && savedWorkspace.folders.length
      ? await invoke<Project[]>("restore_folders", {
          paths: savedWorkspace.folders,
        }).catch(() => [])
      : [];
  root.render(
    <App
      initial={{ id: 0, path }}
      noProject={noProject}
      restoredProjects={restoredProjects}
      initialActiveProject={savedWorkspace.activeProject}
    />,
  );
}
start().catch((e) => root.render(<p>{String(e)}</p>));
