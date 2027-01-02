/**
 * Creel UI strings — English (source of truth).
 *
 * Localization guide (for humans & coding agents):
 * 1. All user-facing UI strings live in this single file. Do NOT add `as const` at the top level.
 * 2. To add a new language:
 *    a) Copy this file to `src/locales/<locale>.ts` and export an object typed as `Strings`.
 *    b) Translate the values while keeping function signatures and placeholder arguments intact.
 *    c) Register the locale in `src/i18n.tsx` (`LOCALE_LIST` and `LOCALES`).
 * 3. Do NOT translate product/protocol literals: `Codex`, `Antigravity`, `Git`, `CodeMirror`,
 *    CLI commands (`codex login`, `agy login`), model IDs, or `/` slash command names.
 * 4. Verify with `bun run verify` (TypeScript enforces key & parameter parity across all locales).
 */

import type { ErrorCode, ErrorFormatterMap } from "../errors";
import { agentLabel } from "./shared";

export type ChatPhaseKey =
  | ""
  | "connecting"
  | "thinking"
  | "generating"
  | "running"
  | "waiting_approval"
  | "replying"
  | "stopping"
  | "retrying"
  | "error";

export type TurnOutcomeKey = "completed" | "stopped" | "failed";

export type ActivityKindKey =
  | "commandExecution"
  | "fileChange"
  | "webSearch"
  | "approval_denied"
  | "toolCall"
  | "subAgent"
  | "collabAgentToolCall"
  | "sleep"
  | "execute"
  | "reasoning"
  | "imageGeneration";

export type ActivityStatusKey =
  | "pending"
  | "pendingInit"
  | "in_progress"
  | "running"
  | "dispatched"
  | "completed"
  | "failed"
  | "errored"
  | "declined"
  | "stopped"
  | "interrupted"
  | "shutdown"
  | "notFound"
  | "unknown"
  | "allowed"
  | "denied"
  | "cancelled"
  | "expired";

export type ApprovalOptionKind =
  | "allow_once"
  | "allow_session"
  | "allow_always"
  | "reject_once"
  | "reject_always";

export type ApprovalOutcomeKey = "allowed" | "denied" | "cancelled" | "expired";

export type ApprovalTitleKey = "command" | "file_change" | "operation";

export type AuthMethodKey = "unverified" | "chatgpt" | "api_key" | "google_oauth" | "unknown";

export type CliStatusKey =
  | "checking"
  | "ready"
  | "not_found"
  | "not_logged_in"
  | "invalid_path"
  | "error";

export type CliDetailCode =
  | "version_check_failed"
  | "auth_check_failed"
  | "manual_path_missing"
  | "script_unsupported"
  | "agy_desktop_only"
  | "cli_not_found"
  | "login_unsupported";

export type CliLoginMessageCode =
  | "login_cancelled"
  | "login_timeout"
  | "login_exited"
  | "login_failed"
  | "login_unsupported";

export type CliInstallMessageCode =
  | "install_cancelled"
  | "install_timeout"
  | "install_exited"
  | "install_unverified"
  | "install_failed";

export type CliUpdateMessageCode =
  | "update_cancelled"
  | "update_timeout"
  | "update_exited"
  | "update_path_changed"
  | "update_version_mismatch"
  | "update_unverified"
  | "update_failed";

export type PermissionModeKey =
  | "build"
  | "guarded"
  | "yolo"
  | "read-only"
  | "on-request"
  | "auto"
  | "full"
  | "ask"
  | "turbo";

export type EffortLevelKey =
  | "none"
  | "minimal"
  | "low"
  | "medium"
  | "high"
  | "xhigh"
  | "max"
  | "ultra"
  | "persistent";

export const en = {
  common: {
    close: "Close",
    cancel: "Cancel",
    confirm: "Confirm",
    refresh: "Refresh",
    copy: "Copy",
    copied: "Copied",
    copyFailed: "Copy failed",
    loading: "Loading…",
    unknown: "Unknown",
  },
  settings: {
    title: "Settings",
    close: "Close settings",
    searchPlaceholder: "Search settings…",
    searchAria: "Search settings",
    emptyNav: "No matching settings found",
    emptyBody: "No matching settings found. Try another keyword.",
    groups: {
      general: "General",
      agents: "Agents & Permissions",
      data: "Data & Storage",
      about: "About",
    },
    nav: {
      appearance: "Appearance",
      general: "General",
      permissions: "Permissions",
      cli: "AI Agents",
      storage: "Storage",
      tokenStats: "Token Usage",
      about: "Version & Updates",
    },
    headers: {
      appearance: { title: "Appearance", description: "Light and dark themes are saved separately. Changes apply immediately." },
      general: {
        title: "General",
        description:
          "Configure interface language and general application preferences. Changes take effect immediately.",
      },
      permissions: {
        title: "Permissions",
        description:
          "Configure default permission policies for new conversations and drafts. Changes apply to future conversations and persist across restarts.",
      },
      cli: {
        title: "AI Agents",
        description:
          "Manage agent connections, sign-in and updates.",
      },
      storage: {
        title: "Storage",
        description:
          "Manage local storage location, space quota, and automatic cleanup for image attachments. Cleaning images never deletes chat text.",
      },
      tokenStats: {
        title: "Token Usage",
        description: "View local token usage and estimated costs by AI assistant.",
      },
      about: {
        title: "Version & Updates",
        description:
          "View your Creel version and check for signed updates.",
      },
    },
    appearance: {
      font: "Font", fontSize: "Font size", systemFont: "System default",
      light: "Light theme", dark: "Dark theme", preset: "Preset", reset: "Reset",
      custom: "Custom", background: "Background", foreground: "Foreground", accent: "Accent",
      preview: "Preview", selection: "Selected", action: "Primary", input: "Sample input",
      adjusted: "Some colors were adjusted for the current mode and text contrast. Your values are preserved.",
      names: { creel: "Creel default", paper: "Paper", mist: "Mist", midnight: "Midnight", forest: "Forest", graphite: "Graphite" },
    },
    general: {
      appearanceTitle: "Language",
      languageLabel: "Language",
      closeLabel: "When closing the window",
      closeDesc: "Tasks keep running in the system tray.",
      busy: "Keep running only during tasks",
      always: "Always minimize to tray",
      exit: "Quit Creel",
      languageDesc:
        "Switch display language immediately without restarting or clearing drafts.",
      languageAuto: (resolvedNativeName: string) =>
        `Auto (System — ${resolvedNativeName})`,
      gitTitle: "Git",
      autoFetchLabel: "Auto-fetch remote changes",
      autoFetchDesc:
        "Updates remote refs and ahead/behind counts without pulling or merging.",
      autoFetchUpstream: "Current upstream only (recommended)",
      autoFetchAll: "All remotes",
      autoFetchOff: "Off",
    },
    about: {
      updateIdle: "Check for newer signed releases.",
      updateDesktopOnly: "Automatic updates are only available in the desktop app.",
      updateCheck: "Check for updates",
      updateChecking: "Checking…",
      updateUpToDate: "You are up to date.",
      updateAvailable: (version: string) => `New version v${version} is available.`,
      updateNewerAvailable: (version: string) =>
        `A newer version v${version} is available. Click Update & restart again to confirm.`,
      updateInstall: "Update & restart",
      updateDownloading: (percent?: number) =>
        percent !== undefined ? `Downloading… ${percent}%` : "Downloading…",
      updateInstalling: "Installing & restarting…",
      updateError: (detail: string) => `Update failed: ${detail}`,
      updateNotConfigured: "Auto-update signing key is not configured in this build.",
      updateSocks5Unsupported:
        "App updater does not support SOCKS5 proxies. Please configure an http:// mixed port.",
      linksTitle: "Links",
      openLinkError: "Could not open the link. Copy it into your browser.",
      releaseNotesLabel: "Release notes",
      releaseNotesDesc: "GitHub Releases and changelogs",
      repoLabel: "Repository",
      repoDesc: "Source code",
      feedbackLabel: "Report an issue",
      feedbackDesc: "Submit bugs or feature requests on GitHub",
    },
    tokenStats: {
      desktopOnly: "Token statistics require the Creel desktop app to read local CLI logs.",
      periodAria: "Time range",
      sourceAria: "Source filter",
      refresh: "Refresh",
      scanningShort: "Scanning…",
      scanningInitial: "Scanning local session logs in the background…",
      scanningProgress: (scanned: number, total: number) =>
        `Indexing local logs in background (${scanned} / ${total} files)…`,
      noDataInRange: "No token activity in this period",
      periods: {
        today: "Today",
        d7: "7d",
        d30: "30d",
        all: "All",
      },
      sources: {
        all: "All sources",
        codex: "Codex",
        agyAll: "Antigravity",
        agyCli: "Agy CLI",
        agyApp: "Agy App",
      },
      kpi: {
        totalTokens: "Total Tokens",
        inOut: (input: string, output: string) => `In ${input} · Out ${output}`,
        cacheHitRate: "Cache Hit Rate",
        cachedTokens: (n: string) => `${n} cache read`,
        calls: "Model Calls",
        reasoningTokens: (n: string) => `${n} reasoning`,
        filesIndexed: (n: number) => `${n} logs indexed`,
        estimatedCost: "Est. API Cost",
        costReference: "Reference rate (USD)",
        costDisclaimer:
          "Estimated from public per-token API rates for reference only; subscription quotas are not billed directly at these rates.",
      },
      composition: {
        title: "Token Breakdown",
        input: "Uncached Input",
        cacheRead: "Cache Read",
        cacheWrite: "Cache Write",
        output: "Output",
        reasoningIncluded: "incl. Reasoning",
      },
      trend: {
        title: "Usage Trend",
        peak: (n: string) => `Peak ${n}`,
        pointDetail: (label: string, tokens: string, calls: string, usd: string) =>
          `${label} · ${tokens} tokens · ${calls} calls · ${usd}`,
      },
      heatmap: {
        title: "Daily Activity (Last 36 Weeks)",
        subtitle: "Hover a cell for daily details",
        cellDetail: (date: string, tokens: string, calls: string, usd: string) =>
          `${date} · ${tokens} tokens · ${calls} calls · ${usd}`,
        mon: "Mon",
        wed: "Wed",
        fri: "Fri",
        month: (m: string) => `M${m}`,
        less: "Less",
        more: "More",
      },
      breakdown: {
        title: "Breakdown",
        byModel: "By Model",
        byProject: "By Project",
        bySource: "By Source",
        columnsHint: "Tokens · Est. USD",
        cacheShort: "Cache",
        unassignedProject: "Unassigned Project",
      },
      footnote:
        "Estimated costs use public API pricing for reference only; subscription plans (ChatGPT Plus / Google AI) are billed by plan quotas rather than per token.",
      unpricedNote: (n: number) => `(${n} calls used models without reference pricing.)`,
    },
  },
  phases: {
    "": "",
    connecting: "Connecting",
    thinking: "Thinking",
    generating: "Generating",
    running: "Running",
    waiting_approval: "Waiting for approval",
    replying: "Replying",
    stopping: "Stopping",
    retrying: "Retrying",
    error: "Error",
  } satisfies Record<ChatPhaseKey, string>,
  outcomes: {
    completed: "Completed",
    stopped: "Stopped",
    failed: "Failed",
  } satisfies Record<TurnOutcomeKey, string>,
  activityKinds: {
    commandExecution: "Command",
    fileChange: "File changes",
    webSearch: "Web search",
    approval_denied: "Permission denied",
    toolCall: "Tool call",
    subAgent: "Sub-agent",
    collabAgentToolCall: "Agent coordination",
    sleep: "Waiting",
    execute: "Command",
    reasoning: "Thinking",
    imageGeneration: "Image generation",
  } satisfies Record<ActivityKindKey, string>,
  subAgentTools: {
    spawnAgent: "Spawn sub-agent",
    sendInput: "Send input to sub-agent",
    resumeAgent: "Resume sub-agent",
    wait: "Waiting for sub-agent",
    closeAgent: "Close sub-agent",
    sendMessage: "Message sub-agent",
    followupTask: "Follow-up sub-agent task",
    interruptAgent: "Interrupt sub-agent",
    listAgents: "List sub-agents",
  },
  activityStatuses: {
    pending: "Pending",
    pendingInit: "Initializing",
    in_progress: "Running",
    running: "Running",
    dispatched: "Dispatched (awaiting reply)",
    completed: "Completed",
    failed: "Failed",
    errored: "Error",
    declined: "Declined",
    stopped: "Stopped",
    interrupted: "Interrupted",
    shutdown: "Shut down",
    notFound: "Not found",
    unknown: "Unconfirmed",
    allowed: "Allowed",
    denied: "Denied",
    cancelled: "Cancelled",
    expired: "Expired",
  } satisfies Record<ActivityStatusKey, string>,
  overview: {
    title: "Overview",
    triggerActiveAria: (count: number) => `Overview (${count} active)`,
    moreActions: "More actions",
    review: "Review",
    files: "Files",
    terminal: "Terminal",
    gitChanges: (count: number) => `${count} changed`,
    gitConflicts: "Conflicts",
    steps: "Steps",
    tasks: "Background tasks",
    activeOnlyBadge: "Active",
    onlyActiveTasks: "Show active only",
    showAllTasks: "Show all tasks",
    clearFinished: "Clear finished",
    restoreHidden: "Restore hidden",
    emptyTasks: "No sub-agents or background commands in this session",
    noActiveTasks: "No active tasks right now",
    locateInChat: "Locate in chat",
    viewProcess: "View process",
    copyOutput: "Copy output",
    stopTurn: "Stop turn",
  },
  approvalOptions: {
    allow_once: "Allow once",
    allow_session: "Allow for session",
    allow_always: "Always allow",
    reject_once: "Decline",
    reject_always: "Always decline",
  } satisfies Record<ApprovalOptionKind, string>,
  approvalOutcomes: {
    allowed: "Allowed",
    denied: "Denied",
    cancelled: "Cancelled",
    expired: "Expired",
  } satisfies Record<ApprovalOutcomeKey, string>,
  approvalTitles: {
    command: "Allow command execution",
    file_change: "Allow file changes",
    operation: "Permission requested",
  } satisfies Record<ApprovalTitleKey, string>,
  approval: {
    grantRoot: (dir: string) => `Requested write access to: ${dir}`,
    submitFailed: (err: string) => `Failed to submit approval: ${err}`,
  },
  authMethods: {
    unverified: "Runtime detected · Sign-in not verified",
    chatgpt: "Signed in (ChatGPT)",
    api_key: "Signed in (API Key)",
    google_oauth: "Signed in (Google OAuth)",
    unknown: "Signed in",
  } satisfies Record<AuthMethodKey, string>,
  customAgents: {
    sectionTitle: "Custom ACP Agents",
    description:
      "Connect any local agent or bridge implementing the Agent Client Protocol (ACP) over stdio.",
    addBtn: "Add ACP agent",
    empty: "No custom ACP agents configured.",
    desktopOnly: "Custom ACP agents can be configured in the desktop app.",
    nameLabel: "Name",
    namePlaceholder: "e.g. Zcode",
    idLabel: "ID",
    idPlaceholder: "e.g. zcode",
    commandLabel: "Executable",
    commandPlaceholder: "Path to executable or command in PATH",
    browseBtn: "Browse…",
    argsLabel: "Arguments",
    argsPlaceholder: "Optional args, e.g. acp",
    saveBtn: "Save",
    editBtn: "Edit",
    deleteBtn: "Delete",
    enabled: "Enabled",
    disabled: "Disabled",
    pickTitle: "Select ACP agent executable",
    saveFailed: (err: string) => `Failed to save agent: ${err}`,
    deleteFailed: (err: string) => `Failed to delete agent: ${err}`,
  },
  cliStatus: {
    checking: "Checking",
    ready: "Ready",
    not_found: "Not installed",
    not_logged_in: "Sign-in required",
    invalid_path: "Invalid path",
    error: "Error",
  } satisfies Record<CliStatusKey, string>,
  cliSource: {
    auto: "Auto",
    manual: "Manual",
  },
  cliAuth: {
    notLoggedIn: "Not signed in",
  },
  cliDetailCodes: {
    version_check_failed: "Version check failed",
    auth_check_failed: "Sign-in status check failed",
    manual_path_missing: "Manually configured executable not found",
    script_unsupported:
      "Script files cannot be launched directly; choose a real .exe executable",
    agy_desktop_only: "Desktop detected. Install Antigravity CLI to chat in Creel.",
    cli_not_found: "CLI executable not found in PATH",
    login_unsupported:
      "This CLI version does not support one-click sign-in; please update",
  } satisfies Record<CliDetailCode, string>,
  cliLoginMessages: {
    login_cancelled: "Sign-in cancelled",
    login_timeout: "Sign-in timed out. Retry or run the command manually.",
    login_exited: "Sign-in process exited before completion",
    login_failed:
      "Sign-in failed. Retry or copy the command to sign in manually.",
    login_unsupported:
      "This CLI version does not support one-click sign-in; please update",
  } satisfies Record<CliLoginMessageCode, string>,
  cliUpdateMessages: {
    update_path_changed: "CLI path changed. Check the previous and current paths in runtime settings",
    update_version_mismatch: "Check the CLI path in runtime settings. Current / target version",
    update_unverified: "Could not verify the target version at the selected path. Recheck the CLI path.",
    update_cancelled: "Update cancelled",
    update_timeout: "Update timed out. Retry or run the command manually.",
    update_exited: "Update process exited before completion",
    update_failed:
      "Update failed. Retry or copy the command to update manually.",
  } satisfies Record<CliUpdateMessageCode, string>,
  cliInstallMessages: {
    install_cancelled: "Installation cancelled",
    install_timeout:
      "Installation timed out. Retry or run the command manually.",
    install_exited: "Installation process exited before completion",
    install_unverified: "Could not detect the installed CLI version. Recheck or select the executable in settings.",
    install_failed:
      "Installation failed. Retry or copy the command to install manually.",
  } satisfies Record<CliInstallMessageCode, string>,
  permissionModes: {
    build: { name: "Ask before changes", description: "Ask before each file change" },
    guarded: { name: "Autonomous mode", description: "Ask when there’s risk" },
    yolo: { name: "Full access", description: "Edit and run commands with fewer confirmations" },
    "read-only": {
      name: "Read-only",
      description: "Read-only access; asks before running commands or editing files",
    },
    "on-request": {
      name: "Ask for approval",
      description:
        "Writable inside workspace; asks before out-of-bounds actions or network access",
    },
    auto: {
      name: "Auto-approve",
      description: "Only asks for approval on detected risky operations",
    },
    full: {
      name: "Full access",
      description: "Unrestricted access to network and local files",
    },
    ask: {
      name: "Ask for approval",
      description: "Requires your approval before executing commands",
    },
    turbo: {
      name: "Full access",
      description: "Automatically approves all commands and tools without restriction",
    },
  } satisfies Record<PermissionModeKey, { name: string; description: string }>,
  effortLevels: {
    none: "None",
    minimal: "Minimal",
    low: "Low",
    medium: "Medium",
    high: "High",
    xhigh: "Extra High",
    max: "Max",
    ultra: "Ultra",
    persistent: "Persistent",
  } satisfies Record<EffortLevelKey, string>,
  chat: {
    untitled: "Untitled chat",
    newChat: "New chat",
    imageChat: "Image chat",
    approvalDeniedNotice: "Permission request denied",
    truncatedTail: "… (tail preserved)",
  },
  dialogs: {
    desktopPrompt: "Follow Codex Desktop updates? Select Yes to find the bundled executable automatically or No to keep this exact path.",
    pickCodexExe: "Select Codex executable",
    pickAgyExe: "Select Antigravity (agy) executable",
    executableFilter: "Executable files",
    pickAttachmentsDir: "Select image attachment storage folder",
    pickProjectFolder: "Select project folder",
  },
  usage: {
    window5h: "5h limit",
    windowMcpMonthly: "MCP monthly limit",
    windowWeekly: "Weekly limit",
    windowDays: (d: number) => `${d}d limit`,
    windowHours: (h: number) => `${h}h limit`,
    windowMinutes: (m: number) => `${m}m limit`,
    resetsSoon: "Resets soon",
    resetsInMins: (mins: number) =>
      `Resets in ${mins} min${mins === 1 ? "" : "s"}`,
    resetsInHours: (hours: number, remMins: number) =>
      remMins > 0
        ? `Resets in ${hours}h ${remMins}m`
        : `Resets in ${hours}h`,
    resetsInDays: (days: number, remHours: number) =>
      remHours > 0
        ? `Resets in ${days}d ${remHours}h`
        : `Resets in ${days}d`,
  },
  cli: {
    sectionTitle: "Built-in agents",
    runtime: "Runtime settings",
    moreActions: "More actions",
    channel: "Installation channel",
    onboardingBtn: "Setup guide",
    recheckAll: "Recheck all",
    checking: "Checking…",
    versionLabel: "Version",
    locationLabel: "Location",
    authLabel: "Sign-in",
    detailLabel: "Details",
    notDetected: "Not detected",
    browserFallback: "Browser did not open automatically?",
    copyLink: "Copy link",
    waitingBrowser: "Waiting for browser…",
    signIn: "Sign in",
    retrySignIn: "Retry sign-in",
    install: "Install",
    installing: "Installing…",
    installingElapsed: (seconds: number) => `Installing… ${seconds}s`,
    retryInstall: "Retry install",
    npmAlternative: "Or install via npm",
    update: "Update",
    updateToVersion: (version: string) => `Update to ${version}`,
    updateAvailableBadge: (version: string) => `→ ${version} available`,
    agentUpdates: "CLI updates available",
    busyUpdate: "Wait for running tasks to finish before updating.",
    releaseNotes: "Release notes",
    checkFailed: "Update check failed. Check again.",
    lastCheck: "Last successful check",
    upToDate: "Up to date",
    profilesLabel: "Session sources",
    profileCli: "CLI",
    profileDesktop: "Desktop",
    channels: {
      desktop: "Bundled CLI · Managed by the desktop app",
      fixedDesktop: "Bundled CLI · Fixed file path",
      npm: "npm · Update via npm in Creel",
      standalone: "Standalone CLI · Update through the official installer",
      selfManaged: "Standalone CLI · Update in Creel",
      external: "Other · Update through the original installer",
    },
    updating: "Updating…",
    updatingElapsed: (seconds: number) => `Updating… ${seconds}s`,
    retryUpdate: "Retry update",
    waitingOutput: "Waiting for output…",
    locateFile: "Locate file…",
    locateExe: "Locate executable…",
    changePath: "Change path…",
    restoreAuto: "Restore auto-detect",
    recheck: "Recheck",
    manualFallback: "Manual command",
    copyCommand: "Copy command",
    hintLabel: (label: string) => `${label} details`,
    noticeNotLoggedIn: (name: string) =>
      `${name} is not signed in. Sign in to start chatting.`,
    noticeNotFound: (name: string) =>
      `${name} CLI not detected. Install it or locate the executable manually.`,
    noticeInvalidPath: (name: string) =>
      `The configured ${name} path is invalid. Relocate it or restore auto-detection.`,
    noticeError: (name: string, detail?: string) =>
      `${name} CLI environment error${detail ? `: ${detail}` : ""}`,
    proxyTitle: "Network Proxy",
    proxyDesc:
      "Applies to CLI, Git operations, and app update requests. Does not modify system environment variables.",
    proxyModeInherit: "Follow environment",
    proxyModeSystem: "System proxy",
    proxyModeManual: "Manual",
    proxySystemDetected: (url: string) => `Detected system proxy: ${url}`,
    proxySystemMissing: "No enabled Windows system proxy detected.",
    proxyUrlPlaceholder: "http://127.0.0.1:7890",
    proxyHint:
      "Prefer an http:// mixed port (PowerShell installers and app updater do not support socks5://).",
    proxySave: "Save",
    proxySaved: "Proxy settings saved",
  },
  permissionsUi: {
    sectionTitle: "Default Permissions",
    defaultLabel: (name: string) => `${name} default permission`,
  },
  storageUi: {
    overviewTitle: "Storage Overview",
    refreshStats: "Refresh stats",
    counting: "Calculating…",
    countingDetail: "Calculating attachment usage…",
    noStats: "No statistics available",
    locationLabel: "Location",
    tagDefault: "Default",
    tagCustom: "Custom",
    changeLocation: "Change location…",
    openFolder: "Open folder",
    restoreDefault: "Restore default",
    policyTitle: "Automatic Cleanup",
    quotaLabel: "Space limit",
    quotaDesc:
      "When exceeded, unreferenced temporary files are removed first, then least-recently-used images. Chat text is preserved.",
    retentionLabel: "Retention period",
    retentionDesc: "Local image files older than this are automatically removed.",
    manualTitle: "Manual Cleanup",
    cleanupExpiredTitle: "Clean expired & temporary images",
    cleanupExpiredDesc:
      "Removes leftover temp files, unsent orphan images older than 24h, and images exceeding quota or retention.",
    clearAllTitle: "Clear all image attachments",
    clearAllDesc:
      "Deletes only cached local image files. Chat text is preserved; past images will show as missing.",
    confirmClear: "Confirm clear",
    mb500Default: "500 MB (default)",
    days30Default: "30 days (default)",
    daysOption: (days: number) => `${days} days`,
    unlimited: "Unlimited",
    summary: (total: string, count: number, orphanCount: number, orphanSize: string) => {
      const base = `${total} · ${count} image${count === 1 ? "" : "s"}`;
      return orphanCount > 0
        ? `${base} (${orphanCount} cleanable temp/expired, ${orphanSize})`
        : base;
    },
    cleanupEmptyAll: "No image files to clear.",
    cleanupEmptyExpired: "No expired or temporary images found.",
    cleanupDone: (mode: "all" | "expired", count: number, freed: string) =>
      `${mode === "all" ? "Cleared" : "Cleaned"} ${count} file${count === 1 ? "" : "s"}, freed ${freed}.`,
    migratedNotice: "Image attachments migrated to the new folder.",
    resetDirNotice: "Restored default attachment storage folder.",
    policyUpdatedNotice: "Automatic cleanup policy updated.",
  },
  onboarding: {
    title: "Welcome to Creel",
    subtitle:
      "Verify your local CLI setup to get started. Unavailable agents can be configured later.",
    skipGuide: "Skip setup",
    agentsLabel: "Agents",
    recheckTitle: "Recheck environment",
    checkingEnv: "Checking local environment…",
    notLoggedIn: "Not signed in",
    notFound: "Not installed or not found in PATH",
    invalidPath: "Manually configured path is invalid",
    envError: "Environment check error",
    restoreAutoShort: "Use auto",
    retry: "Retry",
    copyAuthUrl: "Copy browser auth URL",
    copiedAuthUrl: "Auth URL copied",
    copyLoginCmd: (cmd: string) => `Copy ${cmd}`,
    copiedLoginCmd: "Login command copied",
    projectsLabel: "Projects",
    localProjectTitle: "Local code project",
    projectsLoaded: (n: number) =>
      `${n} project${n === 1 ? "" : "s"} loaded. You can also add another folder.`,
    projectsEmpty:
      "Choose a local project folder to begin (or chat without a project).",
    addProject: "Add project…",
    selectFolder: "Select folder…",
    storageLabel: "Storage",
    attachmentDirTitle: "Image attachment folder",
    readingDir: "Reading storage folder…",
    defaultDirDesc: "Stored in app data by default; can be moved to another drive.",
    migrating: "Migrating…",
    tipReady: "Adjust environment and storage anytime in Settings.",
    tipSkip: "You can skip for now and configure later in Settings → AI Agents.",
    startUsing: "Get started",
    skipEnter: "Skip for now",
  },
  usagePopover: {
    title: "Context & Usage",
    triggerTitlePct: (pct: number) => `Context ${pct}% used (click for usage)`,
    triggerTitle: "View context & usage",
    contextTitle: "Context Window",
    compacted: "Compacted",
    usedPct: (pct: number) => `${pct}% used`,
    usedLabel: "Used",
    input: "Input",
    cached: "Cached",
    output: "Output",
    reasoning: "Reasoning",
    remaining: "Remaining",
    emptyHistory: "No history yet. Updates after the next reply.",
    emptyNew: "Shown after sending a message.",
    usageTitle: "Usage",
    refreshTitle: "Refresh usage",
    refreshFailed: (err: string) => `Refresh failed: ${err}`,
    remainingPct: (pct: number) => `${pct}% left`,
    loading: "Loading usage…",
    noData: "No usage data available.",
  },
  modelPicker: {
    loading: "Loading models…",
    selectModel: "Select model",
    retry: "Retry",
    reasoningEffort: "Reasoning effort",
  },
  dock: {
    newTab: "New tab",
    openTabTitle: "Open a tab",
    closeTab: (title: string) => `Close ${title}`,
    resizeAria: "Resize panel",
    returnToChat: (title: string) => `${title} (back to chat)`,
    returnToChatAria: (title: string) => `Back to chat: ${title}`,
    tabsAria: "Side panel tabs",
    diffTitleSuffix: (path: string) => `${path} (diff)`,
    diffBadge: "Diff",
    subagent: {
      refresh: "Refresh sub-agent view",
      readOnly: "Read-only",
      loading: "Loading sub-agent session…",
      waitingOutput: "Waiting for sub-agent output…",
      empty: "No recorded turns for this sub-agent yet.",
      loadFailed: "Failed to load sub-agent session",
      desktopOnly: "Sub-agent view is only available in the desktop app.",
      approvalPending: "This sub-agent is waiting for permission approval.",
      goToApproval: "Handle in chat",
    },
    browser: {
      back: "Back", forward: "Forward", refresh: "Refresh", dev: "Open developer tools",
      address: "Address bar", placeholder: "Search or enter URL", open: "Open a page", hint: "Enter a URL or search terms",
      loading: "Loading…", failed: "Cannot connect to server", retry: "Retry",
      check: "Check the address and your network connection.", invalid: "Enter a valid URL",
      blocked: "This address is blocked", crashed: "Page process exited",
      profile: "Cannot verify browser storage isolation", unavailable: "Cannot open browser",
    },
    terminalTitle: (seq: number) => `Terminal ${seq}`,
    tabs: {
      git: {
        label: "Git",
        description: "View changes, branches, and commit history",
      },
      file: {
        label: "Open file",
        description: "Search and preview project files (read-only)",
      },
      browser: { label: "Browser", description: "Preview local pages alongside chat" },
      terminal: {
        label: "Terminal",
        description: "Run commands in an interactive shell for this project",
      },
    },
  },
  terminal: {
    running: "Running",
    starting: "Starting…",
    exited: (code: number | null) =>
      code === null ? "Exited" : `Exited (${code})`,
    exitedNotice: (code: number | null) =>
      code === null
        ? "\r\n[Process exited]\r\n"
        : `\r\n[Process exited with code ${code}]\r\n`,
    desktopOnly: "Interactive terminal is only available in the desktop app.",
    clear: "Clear terminal",
    restart: "Restart terminal",
    retry: "Retry",
  },
  diffTab: {
    statsLabel: "Diff line counts",
    openLatest: "Open latest file",
    openFileBtn: "Open file",
    copiedDiff: "Diff copied",
    copyDiff: "Copy diff",
    emptyDiff: "No text diff to display",
    binaryDiff: "Binary file changed; cannot diff as text",
    previewFile: "Preview file",
    regionLabel: "File diff",
    jumpLine: (line: number) => `Jump to line ${line} in latest file`,
    truncatedHint: "Diff is too long; showing the beginning only",
    openFull: "Open file to view full content",
  },
  lightbox: {
    label: "Image preview",
    zoomOut: "Zoom out",
    reset: "Reset zoom & position",
    zoomIn: "Zoom in",
    close: "Close (Esc)",
    closeLabel: "Close image preview",
  },
  imageMenu: {
    ariaLabel: "Image actions",
    copyImage: "Copy image",
    openInTab: "Open image in new tab",
    revealInExplorer: "Reveal in File Explorer",
    saveAs: "Save copy as…",
    copied: "Image copied",
    copyFailed: (err: string) => `Failed to copy image: ${err}`,
    saved: "Copy saved",
    saveFailed: (err: string) => `Failed to save copy: ${err}`,
    revealFailed: (err: string) => `Failed to reveal file: ${err}`,
  },
  openFile: {
    label: "Open file",
    badge: "File",
    placeholder: "Search files in project…",
    searching: "Searching…",
    recentGroup: "Recent",
    searchingFiles: "Searching files…",
    noMatches: "No matching files found",
    emptyRecent: "No recent files. Type a keyword to search project files.",
    scopeChats: "Chats",
    scopeFiles: "Files",
    switchScopeAria: "Switch search type",
  },
  markdown: {
    copyCode: "Copy code",
    copyFormula: "Copy formula",
    clickToPreview: (path: string) => `${path} (click to preview)`,
    mathRenderFailed: "Unable to render formula, showing source",
    mermaidDiagram: "Diagram",
    mermaidSource: "Source",
    mermaidZoom: "Zoom diagram",
    mermaidRendering: "Rendering diagram…",
    mermaidUnsupported: (diagramType?: string) =>
      diagramType
        ? `Diagram type "${diagramType}" is not supported yet, showing source`
        : "Unsupported diagram type, showing source",
    mermaidRenderFailed: "Unable to render diagram, showing source",
  },
  sidebar: {
    justNow: "now",
  },
  composer: {
    desktopSearchOnly: "Search files in the desktop app",
    slashAria: "Commands & skills",
    slashTitle: "Commands & skills",
    slashNoMatches: "No matching commands or skills",
    slashEmpty: "No commands or skills available in this session",
    slashDesktopOnly: "Commands & skills are only available in the desktop app",
    mentionAria: "Reference project file",
    mentionFiles: "Files",
    mentionRecent: "Recent",
    searching: "Searching…",
    searchingFiles: "Searching files…",
    noMatchingFiles: "No matching files found",
    keepTyping: "Type a keyword to search project files",
  },
  reply: {
    underOneSec: "< 1s",
    durationHour: (hours: number) => `${hours}h`,
    durationMin: (mins: number) => `${mins}m`,
    durationMinSec: (mins: number, secs: number) => `${mins}m ${secs}s`,
    durationSec: (secs: number) => `${secs}s`,
    automation: "Scheduled task",
    quietAutomation: "Scheduled task · Silent run",
    processHistory: "Activity history",
    missingReply: "No final reply in the conversation history.",
    tookDuration: (duration: string) => `Took ${duration}`,
    reasoningActive: "Thinking",
    reasoningDone: "Thought",
    fileVerbs: {
      readActive: "Reading",
      readDone: "Read",
      editActive: "Editing",
      editDone: "Edited",
      deleteActive: "Deleting",
      deleteDone: "Deleted",
      moveActive: "Moving",
      moveDone: "Moved",
      otherActive: "Processing",
      otherDone: "Edited",
    },
    clickOpenLatest: (path: string) => `${path} (click to open latest file)`,
    viewDiff: "View diff",
    viewDiffAria: (name: string, add: number, del: number) =>
      `View ${name} diff (+${add} -${del})`,
    lineCountsAria: "Line changes",
    viewErrorDetails: "View error details",
    generatedImageLoading: "Loading image…",
    generatedImageLoadFailed: "Could not load generated image",
    generatedImageOpenTab: "Open in tab",
    exitCode: (code: number) => `Exit ${code}`,
    subAgentResult: "Result",
    viewSubAgent: "View process",
    groupCount: (count: number, noun: string) => `${count} ${noun}`,
    groupNouns: {
      commandExecution: "commands",
      read: "reads",
      search: "searches",
      edit: "edits",
      other: "actions",
    },
    groupRunning: (count: number) => `${count} running`,
    groupFailed: (count: number) => `${count} failed or denied`,
    fork: "Fork conversation",
    copyReply: "Copy reply",
    browserEnded: "Browser session ended",
    memoryCount: (n: number) => n === 1 ? "1 memory referenced" : `${n} memories referenced`,
    copyMessage: "Copy message",
  },
  main: {
    noProject: "No project",
    browserPreview: "Browser preview",
    minimize: "Minimize",
    maximize: "Maximize",
    restore: "Restore",
    close: "Close",
    pasteDesktopOnly: "Paste images in the desktop app",
    maxImagesPerTurn: (max: number) =>
      `At most ${max} images can be attached per message`,
    maxImagesSkipped: (max: number) =>
      `At most ${max} images per message; extra images skipped`,
    queueSend: "Queue",
    steer: "Steer",
    steerQueuedHint: "Steer the current turn with this message",
    sendNow: "Send now",
    interruptSend: "Stop and send",
    interruptSendTitle: "Stop the current turn and send now",
    resumeQueue: "Resume queue",
    removeQueued: "Remove",
    sendOptions: "Send options",
    steerTextOnly: "Queue images separately. Steering supports text only.",
    waitTurn: "Waiting for turn to start",
    stopFailed: (err: string) => `Failed to stop: ${err}`,
    sendUndelivered: (err: string) => `Message not sent · ${err}`,
    collapseSidebar: "Collapse sidebar",
    openSidebar: "Open sidebar",
    searchChatsTitle: "Search chats (Ctrl P)",
    searchChatsAria: "Search chats",
    newChatTitle: "New chat (Ctrl K)",
    newChatAria: "New chat",
    toggleTheme: "Toggle theme",
    restoreDockTitle: "Restore panel (Ctrl+Shift+M)",
    maxDockTitle: "Maximize panel (Ctrl+Shift+M)",
    restoreDockAria: "Restore panel",
    maxDockAria: "Maximize panel",
    collapseDock: "Collapse panel",
    openDock: "Open panel",
    refreshSessions: "Refresh chats",
    sortAndFilter: "Sort & filter",
    groupLabel: "Group",
    groupByProject: "By project",
    groupNone: "Flat",
    sortLabel: "Sort",
    sortNewest: "Newest",
    sortOldest: "Oldest",
    filterAll: "All",
    sourceLabel: "Source",
    channelAll: "All",
    channelCli: "CLI",
    channelDesktop: "Desktop",
    sourceNames: {
      codex_cli: "Codex CLI",
      codex_desktop: "Codex Desktop",
      agy_cli: "Antigravity CLI",
      agy_desktop: "Antigravity Desktop",
    },
    timeLabel: "Time",
    timeToday: "Today",
    time7d: "7d",
    time30d: "30d",
    markAllRead: (count: number) => `Mark all read (${count})`,
    allRead: "All read",
    showArchived: (count: number) => `Archived (${count})`,
    viewingArchived: "Archived",
    resetFilters: "Reset",
    hasUnread: "Unread chats",
    pinnedLabel: "Pinned",
    projectsSectionLabel: "Projects",
    chatsSectionLabel: "Chats",
    newStandaloneChat: "New standalone chat",
    newChatInProject: (name: string) => `New chat in ${name}`,
    moreHistory: (count: number) => "Show more (" + count + ")",
    lessHistory: "Show less",
    projectActions: "Project actions",
    pinProject: "Pin project",
    unpinProject: "Unpin project",
    revealProject: "Reveal in File Explorer",
    revealProjectFailed: (err: string) => `Failed to open project folder: ${err}`,
    removeProject: "Remove project",
    chatActions: "Chat actions",
    pinChat: "Pin",
    unpinChat: "Unpin",
    archiveChat: "Archive",
    unarchiveChat: "Unarchive",
    markUnread: "Mark as unread",
    markRead: "Mark as read",
    noMatchingChats: "No matching chats",
    updatedAt: (t: string) => `Updated ${t}`,
    resizeSidebarAria: "Resize sidebar",
    resizeSidebarTitle: "Drag to resize; double-click to reset",
    loadingHistory: "Loading native session history…",
    historyFailed: (err: string) => `Failed to load history · ${err}`,
    moreAgents: "More agents",
    chooseAgent: "Choose an agent",
    noCliBanner:
      "No available CLI detected. Install, sign in, or locate the executable manually.",
    openCliSettings: "Open AI agent settings",
    imageMissing: "Image missing",
    clickZoom: "Click to view full image",
    attachedImageAlt: "Attached image",
    scrollBottom: "Scroll to bottom",
    cliSettingsShort: "AI agent settings",
    goLocate: "Locate",
    noProjectTitle: "Not linked to a project folder (global skills only)",
    switchCreatesNewChat: "Switching starts a new independent chat",
    selectProject: "Select project",
    openLocalFolder: "Open local folder",
    newProject: "New project",
    pendingImagesAria: "Attached images",
    pendingImageAlt: "Pending image",
    removeImage: "Remove image",
    composerPlaceholderNoProj: (name: string) =>
      `Message ${name}… (type / for skills)`,
    composerPlaceholder: (name: string) =>
      `Message ${name}… (@ files, / skills)`,
    referenceFile: "Reference file",
    invokeSkill: "Invoke skill",
    switchAgent: "Switch agent",
    switchNewChatHint: "Starts a new chat",
    moreActionsTitle: "More actions (files, skills, agent)",
    moreActionsAria: "More actions",
    permissionMode: "Permission mode",
    permissionHeader: (name: string) => `How should ${name} ask for approval?`,
    stop: "Stop",
    send: "Send",
    footerSwitchFailed: "Switch failed; keeping previous model",
    footerModelsFailed: "Failed to load models; using CLI default",
    footerWaitingApproval: "Waiting for permission decision",
    footerModePending: "Permission changes apply next turn",
    footerDefaultDeny: "Unknown permission requests are denied by default",
    footerDesktopOnly: "Send messages in the desktop app",
    shiftEnterNewline: "Shift + Enter for new line",
    searchPlaceholder: "Search chats…",
    searching: "Searching…",
    searchingContent: "Searching conversation content…",
  },
  branchPicker: {
    switchFailed: "Failed to switch branch",
    busyDisabled: "Cannot switch branches while generating",
    loadingBranches: "Loading branches…",
    noLocalBranches: "No local branches",
  },
  gitHistory: {
    emptyDiff: "No text diff to display",
    diffTooManyLines: "Diff exceeds 4,000 lines; open in an editor to view",
    binaryFile: "Binary file",
    loadingPatch: "Loading…",
    loadingHistory: "Loading commit history…",
    untitled: "Untitled",
    unpushed: "Unpushed",
    localOnly: "Local",
    copyHash: "Copy full commit hash",
    copiedHash: "Commit hash copied",
    clipboardDenied: "Cannot access clipboard",
    loadMore: "Load more",
    sectionTitle: "Commit History",
    noCommits: "No commits yet",
    searchPlaceholder: "Search commits…",
    searchAria: "Search commit messages or hashes",
    clearSearch: "Clear search",
    authorFilter: "Author",
    authorFilterAria: "Filter commits by author",
    allAuthors: "All authors",
    loadingAuthors: "Loading authors…",
    noMatchingCommits: "No matching commits",
    clearFilters: "Clear filters",
  },
  gitStash: {
    sectionTitle: "Stashes",
    loadingFiles: "Loading stashed files…",
    emptyFiles: "No file changes in this stash",
    untracked: "Untracked",
    apply: "Apply stash (keep entry)",
    pop: "Pop stash (apply and drop)",
    drop: "Drop stash",
    dropTitle: (ref: string) => `Drop ${ref}?`,
    dropBody: (message: string) => `This stash entry will be removed: ${message}`,
    dropBtn: "Drop stash",
    resizeStashes: "Resize stashes section",
    resizeHistory: "Resize commit history section",
  },
  git: {
    editCommitMsg: "Edit commit message",
    conflict: "Conflict",
    moveToTrash: "Move to Trash",
    discardChanges: "Discard changes",
    handleManually: "Handle separately in repository",
    unstage: "Unstage",
    stage: "Stage",
    staged: "Staged",
    changes: "Changes",
    mergeChanges: "Merge Changes",
    markResolved: "Mark as resolved",
    discardAll: "Discard all unstaged changes",
    unstageAll: "Unstage all",
    stageAll: "Stage all",
    newBranchPlaceholder: (branch: string) => `New branch from ${branch}`,
    newBranchAria: "New branch name",
    createAndSwitch: "Create & switch",
    localBranches: "Local branches",
    deleteMergedBranch: "Delete merged branch",
    remoteBranches: "Remote branches",
    switchLocal: "Switch local",
    checkout: "Checkout",
    opFailed: "Git operation failed",
    committedBranchChanged: "Committed, but branch changed; not pushed.",
    committedRemoteFailed: (err: string) => `Committed, remote operation failed. ${err}`,
    busy: {
      sync: "Syncing…",
      fetch: "Fetching…",
      push: "Pushing…",
      pull: "Pulling…",
      commit: "Committing…",
      amend: "Amending…",
      undo: "Undoing…",
      stash: "Stashing…",
      stashPop: "Popping stash…",
      stashApply: "Applying stash…",
      stashDrop: "Dropping stash…",
      check: "Checking files…",
      branches: "Loading branches…",
      commitRead: "Reading commit…",
      other: "Processing…",
    },
    done: {
      commit: "Committed",
      amend: "Commit amended",
      undo: "Undid last commit; changes kept staged",
      stash: "Changes stashed",
      stashPop: "Stash popped",
      stashApply: "Stash applied",
      stashDrop: "Stash dropped",
      fetch: "Fetched remote updates",
      pull: "Pulled",
      push: "Pushed",
      sync: "Synced",
      publish: "Branch published",
      discard: "Changes discarded",
      resolve: "Conflict updated",
      continue: "Operation continued",
      abort: "Operation aborted",
    },
    discardTitle: (count: number) => `Discard changes in ${count} file${count === 1 ? "" : "s"}?`,
    discardBtn: "Discard",
    discardTrashNote: "Moves file to Recycle Bin",
    discardRestoreNote: "Restores staged version; unstaged changes will be lost",
    branchesTitle: "Branches",
    deleteBranchTitle: "Delete local branch?",
    deleteBranchBody: (name: string) =>
      `${name} can only be deleted if already merged. Remote branches are preserved.`,
    deleteBtn: "Delete",
    publishTitle: "Publish branch",
    noRemotes: "Configure a remote URL in the repository first.",
    pushAndTrack: (remote: string, branch: string) => `Push & track ${remote}/${branch}`,
    remotesTitle: "Remotes",
    currentUpstream: "Upstream",
    copyRemoteUrl: "Copy remote URL",
    copiedRemoteUrl: "Remote URL copied",
    pushLabel: "Push",
    tracking: "Tracking",
    noRemoteBranches: "No remote branches",
    amendTitle: (branch: string) => `Amend last commit · ${branch}`,
    amendBtn: "Amend commit",
    amendBody: (hash: string) =>
      `Replaces ${hash}. Already-pushed commits may diverge.`,
    undoTitle: (branch: string) => `Undo last commit · ${branch}`,
    undoBtn: "Undo commit",
    undoBody: (hash: string) => `Will undo commit `,
    undoBodyTail: `. Changes remain staged.`,
    undoPushedWarn: "This commit may already be pushed; undoing will diverge from remote.",
    syncChanges: (diff: string) => `Sync changes${diff ? ` (${diff})` : ""}`,
    autoFetchOff: "Auto-fetch is off",
    autoFetchChecked: (when: string) => `Last checked: ${when}`,
    autoFetchFailed: (reason: string) => `Auto-fetch failed: ${reason}`,
    justNow: "just now",
    publishAndTrack: "Publish branch and track upstream",
    switchLocalFirst: "Switch to a local branch first",
    unpublished: "Unpublished",
    hideHistory: "Hide commit history",
    showHistory: "Show commit history",
    moreActions: "More Git actions",
    viewAsList: "View as list",
    viewAsTree: "View as tree",
    pull: "Pull",
    pullRebase: "Pull (Rebase)",
    push: "Push",
    publishBranch: "Publish branch",
    fetch: "Fetch",
    commitAndPush: "Commit & push",
    commitAndSync: "Commit & sync",
    amendLast: "Amend last commit",
    undoLast: "Undo last commit",
    stash: "Stash changes",
    stashPop: "Pop stash",
    commitPlaceholder: "Commit message",
    commit: "Commit",
    completeMerge: "Complete Merge",
    conflictsHint: "Conflicts detected. Expand a file to resolve hunks, or right-click to reveal in File Explorer.",
    op: {
      merge: "Merging",
      rebase: "Rebasing",
      "cherry-pick": "Cherry-picking",
      revert: "Reverting",
    },
    mergeConflicts: (count: number) => `Merge has ${count} unresolved conflict${count === 1 ? "" : "s"}`,
    mergeReady: "Conflicts resolved — ready to commit merge",
    opReady: (label: string) => `${label} · Conflicts resolved, ready to continue`,
    continueOp: "Continue",
    abortOp: "Abort",
    abortTitle: (label: string) => `${label} — Abort operation?`,
    abortBody: "This aborts the current operation and restores the repository state.",
    abortBtn: "Abort",
    conflictBlock: {
      loading: "Loading conflict…",
      blockLabel: (idx: number, total: number) => `Conflict ${idx}/${total}`,
      acceptCurrent: "Accept Current",
      acceptIncoming: "Accept Incoming",
      acceptBoth: "Accept Both",
      currentTag: "Current",
      incomingTag: "Incoming",
      baseTag: "Base",
      noMarkers: "No conflict markers left. Mark the file as resolved when ready.",
      missing: "File is missing in the working tree (delete/modify conflict). Choose which side to keep.",
      binary: "Binary or non-UTF-8 file cannot be resolved inline. Choose a side or reveal in Explorer.",
      tooLarge: "File is too large for inline resolution. Choose a side or reveal in Explorer.",
      malformed: "Conflict markers are nested or malformed. Right-click to open in Explorer and edit manually.",
      unsupported: "This file type cannot be resolved inline. Right-click to reveal in Explorer.",
      submodule: "Resolve submodule or nested repository conflicts manually.",
      useOurs: "Use current version",
      useTheirs: "Use incoming version",
      deleteFile: "Delete file",
      oursDeleted: "Delete (current)",
      theirsDeleted: "Delete (incoming)",
      rebaseOurs: "Use target branch",
      rebaseTheirs: "Use current commit",
      rebaseOursDeleted: "Delete (target)",
      rebaseTheirsDeleted: "Delete (commit)",
      rebaseHint: "During rebase, top/ours is the target branch and bottom/theirs is the commit being replayed.",
    },
    contextMenu: {
      openInNewTab: "Open in New Tab",
      addToChat: "Add to Chat",
      copyRelativePath: "Copy Relative Path",
      copyAbsolutePath: "Copy Absolute Path",
      revealInExplorer: "Reveal in File Explorer",
      copiedPath: "Path copied",
    },
    closeAlert: "Dismiss",
    reloadRepo: "Reload repository",
    loadingRepo: "Loading repository…",
  },
  fileTab: {
    readDirFailed: (err: string) => `Failed to read folder: ${err}`,
    refreshDirFailed: (err: string) => `Failed to refresh folder: ${err}`,
    copiedContent: "File content copied",
    copiedPath: "File path copied",
    imageTooLarge: (size: string) =>
      `Image too large (${size}); preview skipped (10 MB limit).`,
    revealInExplorer: "Reveal in File Explorer",
    viewMode: "View mode",
    moreActions: "More actions",
    copyContent: "Copy content",
    copyPath: "Copy path",
    findInFile: "Find in file",
    refreshFile: "Refresh file",
    hideTree: "Hide file tree",
    showTree: "Show file tree",
    searchAria: "Find in file",
    findPlaceholder: "Find…",
    caseSensitive: "Match case",
    wholeWord: "Whole word",
    regex: "Regular expression",
    invalidRegex: "Invalid regex",
    noResults: "No results",
    prevMatch: "Previous (Shift+Enter)",
    prevAria: "Previous",
    nextMatch: "Next (Enter)",
    nextAria: "Next",
    closeFind: "Close find (Esc)",
    closeFindAria: "Close find",
    loadingFile: "Loading file…",
    loadingImage: "Loading image…",
    retry: "Retry",
    svgError: "Cannot preview SVG image",
    binaryFile: (size: string) =>
      `Binary file; text preview unavailable (${size}).`,
    fileTooLarge: (size: string) =>
      `File too large (${size}); preview skipped (2 MB limit).`,
    fileTreeAria: "Project file tree",
    refreshTree: "Refresh file tree",
    resizeTreeAria: "Resize file tree",
    openFileAction: "Open file",
    recentFilesTitle: "Recent files",
  },
  turnIndicator: {
    navAria: "Conversation turns",
    emptyQuestion: "Message",
    jumpAria: (index: number, total: number, title: string) =>
      `Jump to turn ${index} of ${total}: ${title}`,
  },
  errors: {
    CLI_NOT_FOUND: (arg?: string) =>
      `${agentLabel(arg)} CLI not found. Check your CLI installation or locate it manually.`,
    CLI_MANUAL_PATH_INVALID: () =>
      "The selected executable does not exist or is unavailable.",
    CLI_SCRIPT_UNSUPPORTED: (ext?: string) =>
      `Cannot execute script file (${ext ? `.${ext}` : "script"}) directly. Please select a real .exe executable.`,
    CLI_STOP_UNCONFIRMED: () =>
      "Stop was not confirmed. Check the native CLI session.",
    CLI_TIMEOUT: () =>
      "Connection timed out. Check your CLI sign-in status.",
    CLI_DISCONNECTED: (arg?: string) =>
      `${agentLabel(arg)} disconnected. Check your CLI version and sign-in status.`,
    CLI_MODEL_CONFIG_UNAVAILABLE: (arg?: string) =>
      `${agentLabel(arg)} failed to load model configuration. Check your network or proxy settings and retry.`,
    PERMISSION_MISMATCH: () => "Could not confirm the selected Codex permissions. This turn was not sent. Check the CLI version and permission settings.",
    SESSION_IN_USE: () =>
      "This session is active in another window or process (read-only here). Start a new chat to continue.",
    SESSION_BUSY: () =>
      "This session is currently running. Wait for it to finish before reloading history.",
    MODEL_NONE_AVAILABLE: () => "No models available.",
    MODEL_UNAVAILABLE: (id?: string) =>
      id ? `Model unavailable: ${id}` : "Selected model is unavailable.",
    ATTACHMENT_EMPTY: () => "Image content is empty.",
    ATTACHMENT_TOO_LARGE: () => "Single image exceeds the 10 MB limit.",
    ATTACHMENT_UNSUPPORTED_FORMAT: () =>
      "Only PNG, JPEG, WebP, or GIF images are supported.",
    ATTACHMENT_COUNT_LIMIT: (max?: string) =>
      `At most ${max ?? "10"} images can be sent in a single message.`,
    ATTACHMENT_TOTAL_TOO_LARGE: () =>
      "Total image size in a single message exceeds the 20 MB limit.",
    STORAGE_ROOT_FORBIDDEN: () =>
      "Cannot use a drive root directly as the attachment storage folder.",
    STORAGE_DIR_CONFLICT: () =>
      "The new folder cannot be the same as, or inside/containing, the current attachment folder.",
    STORAGE_NOT_DIR: () => "Target path is not a folder.",
    GIT_STALE: () =>
      "Repository changed. Refresh and review again before committing.",
    GIT_DIFF_TOO_LARGE: () =>
      "Diff exceeds 512 KiB. Open the file in an editor to inspect.",
    GIT_TIMEOUT: () =>
      "Git operation timed out. Check repository status and authentication.",
    GIT_UNSUPPORTED_PREVIEW: () => "Cannot preview this file type.",
    GIT_CONFLICT: () => "Operation resulted in conflicts. Resolve them in Merge Changes.",
    FS_UNSUPPORTED_IMAGE: () => "Unsupported image format.",
    TERMINAL_LIMIT: (max?: string) =>
      `Reached the limit of ${max ?? "20"} active terminals. Close an unused terminal first.`,
    TERMINAL_SPAWN_FAILED: () =>
      "Failed to start terminal session. Check that the project directory and shell are accessible.",
    DESKTOP_ONLY: () => "This action is only available in the desktop app.",
  } satisfies ErrorFormatterMap,
};

export type Strings = typeof en;
