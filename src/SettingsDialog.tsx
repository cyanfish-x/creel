import { useAvailableVersion } from "./desktopUpdate";
import { useEffect, useMemo, useRef, useState } from "react";
import type { Agent } from "./chat";
import {
  initialCliEnvMap,
  type CliEnvMap,
  type CliInstallState,
  type CliLoginState,
  type CliUpdateState,
  type ProxyConfigState,
  type ProxyMode,
} from "./cliEnv";
import { AboutSection } from "./AboutSection";
import { Appearance } from "./Appearance";
import { CliEnvSection } from "./CliEnvSection";
import { ProxySection } from "./ProxySection";
import { Icon } from "./Icon";
import {
  LOCALE_LIST,
  localeNativeName,
  useI18n,
  useStrings,
  type LocalePreference,
} from "./i18n";
import type { PermissionModeKey } from "./locales/en";
import { Select } from "./Select";
import {
  AGY_PERMISSION_MODES,
  CODEX_PERMISSION_MODES,
  type Settings,
} from "./settings";
import {
  getMaxAgeDaysOptions,
  getMaxTotalBytesOptions,
  formatStorageSummary,
  limitToSelectValue,
  parseOptionalLimit,
  type CleanupMode,
  type StorageStats,
} from "./storage";
import { TokenStatsPanel, TokenStatsSession } from "./TokenStatsPanel";
import "./settings.css";

export type SectionId =
  | "general"
  | "appearance"
  | "permissions"
  | "cli"
  | "storage"
  | "tokenStats"
  | "about";

type SettingNavItem = {
  id: SectionId;
  group: string;
  label: string;
  icon: string;
  keywords: string[];
};

function buildNavItems(s: ReturnType<typeof useI18n>["strings"]): SettingNavItem[] {
  return [
    {
      id: "general",
      group: s.settings.groups.general,
      label: s.settings.nav.general,
      icon: "sliders",
      keywords: [
        "general",
        "language",
        "locale",
        "english",
        "chinese",
        "i18n",
        "通用",
        "语言",
        "界面语言",
        "中文",
        "英语",
        "英文",
        "跟随系统",
        "proxy",
        "network",
        "http",
        "代理",
        "网络",
        "网络代理",
      ],
    },
    {
      id: "appearance",
      group: s.settings.groups.general,
      label: s.settings.nav.appearance,
      icon: "sun",
      keywords: ["appearance", "theme", "color", "dark", "light", "主题", "颜色", "配色", "深色", "浅色", "强调色"],
    },
    {
      id: "permissions",
      group: s.settings.groups.agents,
      label: s.settings.nav.permissions,
      icon: "shield",
      keywords: [
        "权限",
        "默认权限",
        "审批",
        "只读",
        "请求批准",
        "帮我批准",
        "完全访问",
        "codex",
        "antigravity",
        "agy",
        "turbo",
        "permission",
        "permissions",
        "approval",
        "read-only",
        "readonly",
        "auto-approve",
        "full access",
      ],
    },
    {
      id: "cli",
      group: s.settings.groups.agents,
      label: s.settings.nav.cli,
      icon: "term",
      keywords: [
        "cli",
        "环境",
        "路径",
        "定位",
        "可执行文件",
        "检测",
        "版本",
        "登录",
        "login",
        "sign in",
        "oauth",
        "environment",
        "path",
        "executable",
        "version",
        "codex",
        "antigravity",
        "agy",
        "exe",
        "cmd",
      ],
    },
    {
      id: "storage",
      group: s.settings.groups.data,
      label: s.settings.nav.storage,
      icon: "folder",
      keywords: [
        "存储",
        "附件",
        "图片",
        "空间",
        "清理",
        "目录",
        "位置",
        "c盘",
        "d盘",
        "配额",
        "过期",
        "storage",
        "attachment",
        "attachments",
        "image",
        "cleanup",
        "quota",
        "retention",
        "folder",
      ],
    },
    {
      id: "tokenStats",
      group: s.settings.groups.data,
      label: s.settings.nav.tokenStats,
      icon: "chart",
      keywords: [
        "token",
        "统计",
        "用量",
        "消耗",
        "费用",
        "成本",
        "热力图",
        "趋势",
        "缓存",
        "命中率",
        "codex",
        "antigravity",
        "agy",
        "usage",
        "stats",
        "cost",
        "heatmap",
        "trend",
        "cache",
      ],
    },
    {
      id: "about",
      group: s.settings.groups.about,
      label: s.settings.nav.about,
      icon: "info",
      keywords: [
        "关于",
        "更新",
        "升级",
        "检查更新",
        "版本",
        "软件更新",
        "about",
        "update",
        "updates",
        "upgrade",
        "version",
        "release",
      ],
    },
  ];
}

function PermissionHint({
  id,
  label,
  description,
  risky,
}: {
  id: string;
  label: string;
  description?: string;
  risky: boolean;
}) {
  const s = useStrings();
  if (!description) return null;
  return (
    <span className={risky ? "settings-hint risky" : "settings-hint"}>
      <button
        type="button"
        className="settings-hint-trigger"
        aria-label={s.cli.hintLabel(label)}
        aria-describedby={id}
      >
        <Icon name={risky ? "alert" : "info"} />
      </button>
      <span id={id} role="tooltip" className="settings-tooltip">
        {description}
      </span>
    </span>
  );
}

const CODEX_SPECIFIC_KEYWORDS = [
  "codex",
  "只读",
  "read-only",
  "readonly",
  "帮我批准",
  "auto-approve",
];
const AGY_SPECIFIC_KEYWORDS = ["antigravity", "agy", "turbo"];
const ASCII_KEYWORD_RE = /^[a-z0-9-]+$/;

function matchesPermissionKeyword(query: string, keyword: string): boolean {
  if (ASCII_KEYWORD_RE.test(keyword)) {
    if (query.length >= 3 && keyword.includes(query)) return true;
    const tokens = query.split(/[^a-z0-9-]+/).filter(Boolean);
    return tokens.includes(keyword);
  }
  return (query.length >= 2 && keyword.includes(query)) || query.includes(keyword);
}

export function matchPermissionVisibility(
  query: string,
  permissionsMatched: boolean,
): { showCodex: boolean; showAgy: boolean } {
  const q = query.trim().toLowerCase();
  if (!q) return { showCodex: true, showAgy: true };
  const codexSpecific = CODEX_SPECIFIC_KEYWORDS.some((k) =>
    matchesPermissionKeyword(q, k),
  );
  const agySpecific = AGY_SPECIFIC_KEYWORDS.some((k) =>
    matchesPermissionKeyword(q, k),
  );
  const permissionGeneral = permissionsMatched && !codexSpecific && !agySpecific;
  return {
    showCodex: permissionGeneral || codexSpecific,
    showAgy: permissionGeneral || agySpecific,
  };
}

export function SettingsDialog({
  open,
  onClose,
  settings,
  onChange,
  initialSection = "general",
  cliEnv,
  cliChecking = false,
  cliLogin = {},
  cliUpdate = {},
  cliInstall = {},
  cliError = "",
  proxyConfig,
  proxyError = "",
  onSaveProxy,
  onSectionChange,
  onRecheckCli,
  onPickCli,
  onClearCli,
  onStartCliLogin,
  onCancelCliLogin,
  onStartCliUpdate,
  onCancelCliUpdate,
  onStartCliInstall,
  onCancelCliInstall,
  onOpenOnboarding,
  storageStats,
  storageLoading = false,
  storageBusy = false,
  storageNotice = "",
  storageError = "",
  onRefreshStorage,
  onPickStorageDir,
  onResetStorageDir,
  onOpenStorageDir,
  onUpdateStoragePolicy,
  onCleanupStorage,
}: {
  open: boolean;
  onClose: () => void;
  settings: Settings;
  onChange: (next: Settings) => void;
  initialSection?: SectionId;
  cliEnv?: CliEnvMap;
  cliChecking?: boolean;
  cliLogin?: Partial<Record<Agent, CliLoginState>>;
  cliUpdate?: Partial<Record<Agent, CliUpdateState>>;
  cliInstall?: Partial<Record<Agent, CliInstallState>>;
  cliError?: string;
  proxyConfig?: ProxyConfigState | null;
  proxyError?: string;
  onSaveProxy?: (mode: ProxyMode, url?: string) => Promise<boolean> | void;
  onSectionChange?: (section: SectionId) => void;
  onRecheckCli?: (agent?: Agent) => void;
  onPickCli?: (agent: Agent) => void;
  onClearCli?: (agent: Agent) => void;
  onStartCliLogin?: (agent: Agent) => void;
  onCancelCliLogin?: (agent: Agent) => void;
  onStartCliUpdate?: (agent: Agent) => void;
  onCancelCliUpdate?: (agent: Agent) => void;
  onStartCliInstall?: (agent: Agent) => void;
  onCancelCliInstall?: (agent: Agent) => void;
  onOpenOnboarding?: () => void;
  storageStats?: StorageStats | null;
  storageLoading?: boolean;
  storageBusy?: boolean;
  storageNotice?: string;
  storageError?: string;
  onRefreshStorage?: () => void;
  onPickStorageDir?: () => void;
  onResetStorageDir?: () => void;
  onOpenStorageDir?: () => void;
  onUpdateStoragePolicy?: (
    maxTotalBytes: number | null,
    maxAgeDays: number | null,
  ) => void;
  onCleanupStorage?: (mode: CleanupMode) => void;
}) {
  const { systemLocale, strings } = useI18n();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const wasOpenRef = useRef(false);
  const [statsSession] = useState(() => new TokenStatsSession());
  const [query, setQuery] = useState("");
  const availableVersion = useAvailableVersion();
  const [section, setSection] = useState<SectionId>(initialSection);
  const [confirmClearAll, setConfirmClearAll] = useState(false);
  const envMap = cliEnv ?? initialCliEnvMap();
  const navItems = useMemo(() => buildNavItems(strings), [strings]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open) {
      if (!dialog.open) dialog.showModal();
      if (!wasOpenRef.current) {
        setQuery("");
        setSection(initialSection);
        setConfirmClearAll(false);
        setTimeout(() => searchRef.current?.focus(), 0);
      } else {
        setSection(initialSection);
        setConfirmClearAll(false);
      }
      wasOpenRef.current = true;
    } else {
      statsSession.resetFilters();
      wasOpenRef.current = false;
      if (dialog.open) dialog.close();
    }
  }, [open, initialSection, statsSession]);

  const filteredNav = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return navItems;
    return navItems.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.group.toLowerCase().includes(q) ||
        item.keywords.some((k) => k.toLowerCase().includes(q)),
    );
  }, [navItems, query]);

  const groups = useMemo(() => {
    const map = new Map<string, SettingNavItem[]>();
    for (const item of filteredNav) {
      const list = map.get(item.group) ?? [];
      list.push(item);
      map.set(item.group, list);
    }
    return [...map.entries()];
  }, [filteredNav]);

  const activeSection = filteredNav.some((i) => i.id === section)
    ? section
    : filteredNav[0]?.id;

  function switchSection(next: SectionId) {
    setSection(next);
    setConfirmClearAll(false);
    onSectionChange?.(next);
  }

  const { showCodex, showAgy } = matchPermissionVisibility(
    query,
    filteredNav.some((item) => item.id === "permissions"),
  );

  const codexMode =
    CODEX_PERMISSION_MODES.find(
      (m) => m.value === settings.defaultPermissions.codex,
    ) ?? CODEX_PERMISSION_MODES[0];
  const agyMode =
    AGY_PERMISSION_MODES.find(
      (m) => m.value === settings.defaultPermissions.agy,
    ) ?? AGY_PERMISSION_MODES[0];
  const codexModeLoc =
    strings.permissionModes[codexMode.value as PermissionModeKey];
  const agyModeLoc =
    strings.permissionModes[agyMode.value as PermissionModeKey];

  function updatePermission(agent: Agent, value: string) {
    onChange({
      ...settings,
      defaultPermissions: {
        ...settings.defaultPermissions,
        [agent]: value,
      },
    });
  }

  function updateLocale(value: string) {
    onChange({
      ...settings,
      locale: value as LocalePreference,
    });
  }

  const headerInfo =
    strings.settings.headers[activeSection] ?? {
      title: strings.settings.title,
      description: "",
    };
  const headerTitle = headerInfo.title;
  const headerDesc = headerInfo.description;

  const languageOptions = useMemo(
    () => [
      {
        value: "auto",
        label: strings.settings.general.languageAuto(
          localeNativeName(systemLocale),
        ),
      },
      ...LOCALE_LIST.map((entry) => ({
        value: entry.id,
        label: entry.nativeName,
      })),
    ],
    [strings, systemLocale],
  );

  return (
    <dialog
      ref={dialogRef}
      className="settings-dialog"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <div className="settings-shell">
        <aside className="settings-nav">
          <div className="settings-search">
            <Icon name="search" />
            <input
              ref={searchRef}
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={strings.settings.searchPlaceholder}
              aria-label={strings.settings.searchAria}
            />
          </div>
          <nav className="settings-nav-list">
            {groups.length ? (
              groups.map(([group, items]) => (
                <div key={group} className="settings-group">
                  <div className="settings-group-label">{group}</div>
                  {items.map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      className={
                        activeSection === item.id
                          ? "settings-nav-item active"
                          : "settings-nav-item"
                      }
                      onClick={() => switchSection(item.id)}
                    >
                      <Icon name={item.icon} />
                      <span>{item.label}</span>
                      {item.id === "about" && availableVersion && <i className="update-dot" />}
                    </button>
                  ))}
                </div>
              ))
            ) : (
              <div className="settings-empty-nav">
                {strings.settings.emptyNav}
              </div>
            )}
          </nav>
        </aside>

        <section className="settings-pane">
          <div className="settings-pane-head">
            <div>
              <h2>{headerTitle}</h2>
              <p>{headerDesc}</p>
            </div>
            <button
              type="button"
              className="settings-close"
              title={strings.settings.close}
              aria-label={strings.settings.close}
              onClick={onClose}
            >
              <Icon name="x" />
            </button>
          </div>

          <div className="settings-body" key={activeSection}>
            {activeSection === "appearance" ? (
              <Appearance />
            ) : activeSection === "general" ? (
              <>
                <div className="settings-section">
                  <h3>{strings.settings.general.appearanceTitle}</h3>
                  <div className="settings-card">
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>{strings.settings.general.languageLabel}</strong>
                        <span>{strings.settings.general.languageDesc}</span>
                      </div>
                      <div className="settings-row-control">
                        <Select
                          label={strings.settings.general.languageLabel}
                          value={settings.locale}
                          options={languageOptions}
                          onChange={updateLocale}
                        />
                      </div>
                    </div>
                  </div>
                </div>

                {onSaveProxy && (
                  <ProxySection
                    open={open}
                    proxyConfig={proxyConfig}
                    proxyError={proxyError}
                    onSaveProxy={onSaveProxy}
                  />
                )}
              </>
            ) : activeSection === "permissions" && (showCodex || showAgy) ? (
              <div className="settings-section">
                <h3>{strings.permissionsUi.sectionTitle}</h3>
                <div className="settings-card">
                  {showCodex && (
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>{strings.permissionsUi.codexDefault}</strong>
                      </div>
                      <div className="settings-row-control">
                        <PermissionHint
                          id="settings-perm-tip-codex"
                          label={strings.permissionsUi.codexDefault}
                          description={codexModeLoc?.description ?? codexMode.description}
                          risky={codexMode.tone === "danger"}
                        />
                        <Select
                          label={strings.permissionsUi.codexDefault}
                          value={settings.defaultPermissions.codex}
                          options={CODEX_PERMISSION_MODES.map((m) => {
                            const loc =
                              strings.permissionModes[m.value as PermissionModeKey];
                            return {
                              value: m.value,
                              label: loc?.name ?? m.name ?? m.value,
                              description: loc?.description ?? m.description,
                              tone: m.tone,
                            };
                          })}
                          onChange={(v) => updatePermission("codex", v)}
                        />
                      </div>
                    </div>
                  )}

                  {showAgy && (
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>{strings.permissionsUi.agyDefault}</strong>
                      </div>
                      <div className="settings-row-control">
                        <PermissionHint
                          id="settings-perm-tip-agy"
                          label={strings.permissionsUi.agyDefault}
                          description={agyModeLoc?.description ?? agyMode.description}
                          risky={agyMode.tone === "danger"}
                        />
                        <Select
                          label={strings.permissionsUi.agyDefault}
                          value={settings.defaultPermissions.agy}
                          options={AGY_PERMISSION_MODES.map((m) => {
                            const loc =
                              strings.permissionModes[m.value as PermissionModeKey];
                            return {
                              value: m.value,
                              label: loc?.name ?? m.name ?? m.value,
                              description: loc?.description ?? m.description,
                              tone: m.tone,
                            };
                          })}
                          onChange={(v) => updatePermission("agy", v)}
                        />
                      </div>
                    </div>
                  )}
                </div>
              </div>
            ) : activeSection === "cli" ? (
              <CliEnvSection
                open={open}
                envMap={envMap}
                cliChecking={cliChecking}
                cliLogin={cliLogin}
                cliUpdate={cliUpdate}
                cliInstall={cliInstall}
                cliError={cliError}
                onRecheckCli={onRecheckCli}
                onPickCli={onPickCli}
                onClearCli={onClearCli}
                onStartCliLogin={onStartCliLogin}
                onCancelCliLogin={onCancelCliLogin}
                onStartCliUpdate={onStartCliUpdate}
                onCancelCliUpdate={onCancelCliUpdate}
                onStartCliInstall={onStartCliInstall}
                onCancelCliInstall={onCancelCliInstall}
                onOpenOnboarding={onOpenOnboarding}
              />
            ) : activeSection === "storage" ? (
              <div className="settings-section storage-sections">
                {storageError && (
                  <div className="cli-inline-alert" role="alert">
                    {storageError}
                  </div>
                )}
                {storageNotice && (
                  <div className="storage-notice" role="status">
                    {storageNotice}
                  </div>
                )}

                <div>
                  <div className="cli-section-bar">
                    <h3>{strings.storageUi.overviewTitle}</h3>
                    {onRefreshStorage && (
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={storageLoading || storageBusy}
                        onClick={onRefreshStorage}
                      >
                        <Icon name="refresh" />
                        <span>
                          {storageLoading
                            ? strings.storageUi.counting
                            : strings.storageUi.refreshStats}
                        </span>
                      </button>
                    )}
                  </div>
                  <div className="settings-card storage-card">
                    <div className="storage-summary-line">
                      <strong>
                        {storageLoading && !storageStats
                          ? strings.storageUi.countingDetail
                          : storageStats
                            ? formatStorageSummary(storageStats, strings)
                            : strings.storageUi.noStats}
                      </strong>
                    </div>
                    <div className="cli-meta-row storage-path-row">
                      <dt>{strings.storageUi.locationLabel}</dt>
                      <dd className="cli-path-cell">
                        {storageStats && (
                          <span
                            className={
                              storageStats.isDefault
                                ? "cli-source-tag"
                                : "cli-source-tag manual"
                            }
                          >
                            {storageStats.isDefault
                              ? strings.storageUi.tagDefault
                              : strings.storageUi.tagCustom}
                          </span>
                        )}
                        <span
                          className="cli-path-text"
                          title={storageStats?.dir}
                        >
                          {storageStats?.dir || "—"}
                        </span>
                      </dd>
                    </div>
                    <div className="cli-actions">
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={storageBusy || !onPickStorageDir}
                        onClick={() => onPickStorageDir?.()}
                      >
                        {strings.storageUi.changeLocation}
                      </button>
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={!onOpenStorageDir}
                        onClick={() => onOpenStorageDir?.()}
                      >
                        {strings.storageUi.openFolder}
                      </button>
                      {storageStats && !storageStats.isDefault && (
                        <button
                          type="button"
                          className="cli-btn"
                          disabled={storageBusy || !onResetStorageDir}
                          onClick={() => onResetStorageDir?.()}
                        >
                          {strings.storageUi.restoreDefault}
                        </button>
                      )}
                    </div>
                  </div>
                </div>

                <div>
                  <h3>{strings.storageUi.policyTitle}</h3>
                  <div className="settings-card">
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>{strings.storageUi.quotaLabel}</strong>
                        <span>{strings.storageUi.quotaDesc}</span>
                      </div>
                      <Select
                        label={strings.storageUi.quotaLabel}
                        value={limitToSelectValue(storageStats?.maxTotalBytes)}
                        options={getMaxTotalBytesOptions(strings).map((o) => ({
                          value: o.value,
                          label: o.label,
                        }))}
                        onChange={(v) => {
                          if (!onUpdateStoragePolicy) return;
                          onUpdateStoragePolicy(
                            parseOptionalLimit(v),
                            storageStats ? storageStats.maxAgeDays : 30,
                          );
                        }}
                      />
                    </div>
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>{strings.storageUi.retentionLabel}</strong>
                        <span>{strings.storageUi.retentionDesc}</span>
                      </div>
                      <Select
                        label={strings.storageUi.retentionLabel}
                        value={limitToSelectValue(storageStats?.maxAgeDays)}
                        options={getMaxAgeDaysOptions(strings).map((o) => ({
                          value: o.value,
                          label: o.label,
                        }))}
                        onChange={(v) => {
                          if (!onUpdateStoragePolicy) return;
                          onUpdateStoragePolicy(
                            storageStats
                              ? storageStats.maxTotalBytes
                              : 500 * 1024 * 1024,
                            parseOptionalLimit(v),
                          );
                        }}
                      />
                    </div>
                  </div>
                </div>

                <div>
                  <h3>{strings.storageUi.manualTitle}</h3>
                  <div className="settings-card">
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>{strings.storageUi.cleanupExpiredTitle}</strong>
                        <span>{strings.storageUi.cleanupExpiredDesc}</span>
                      </div>
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={storageBusy || !onCleanupStorage}
                        onClick={() => onCleanupStorage?.("expired")}
                      >
                        {strings.storageUi.cleanupExpiredTitle}
                      </button>
                    </div>
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>{strings.storageUi.clearAllTitle}</strong>
                        <span className="settings-risky-note">
                          {strings.storageUi.clearAllDesc}
                        </span>
                      </div>
                      {confirmClearAll ? (
                        <div className="storage-confirm-actions">
                          <button
                            type="button"
                            className="cli-btn storage-btn-danger"
                            disabled={storageBusy || !onCleanupStorage}
                            onClick={() => {
                              setConfirmClearAll(false);
                              onCleanupStorage?.("all");
                            }}
                          >
                            {strings.storageUi.confirmClear}
                          </button>
                          <button
                            type="button"
                            className="cli-btn"
                            disabled={storageBusy}
                            onClick={() => setConfirmClearAll(false)}
                          >
                            {strings.common.cancel}
                          </button>
                        </div>
                      ) : (
                        <button
                          type="button"
                          className="cli-btn storage-btn-danger-outline"
                          disabled={storageBusy || !onCleanupStorage}
                          onClick={() => setConfirmClearAll(true)}
                        >
                          {strings.storageUi.clearAllTitle}
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              </div>
            ) : activeSection === "tokenStats" ? (
              <div className="settings-section">
                {open && <TokenStatsPanel active session={statsSession} />}
              </div>
            ) : activeSection === "about" ? (
              <AboutSection />
            ) : (
              <div className="settings-empty-pane">
                {strings.settings.emptyBody}
              </div>
            )}
          </div>
        </section>
      </div>
    </dialog>
  );
}
