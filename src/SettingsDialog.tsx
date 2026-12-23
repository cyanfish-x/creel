import { useEffect, useMemo, useRef, useState } from "react";
import type { Agent } from "./chat";
import {
  CLI_AGENTS,
  agentDisplayName,
  initialCliEnvMap,
  loginCommand,
  sourceLabel,
  statusLabel,
  statusTone,
  type CliEnvMap,
  type CliLoginState,
} from "./cliEnv";
import { Icon } from "./Icon";
import { Select } from "./Select";
import {
  AGY_PERMISSION_MODES,
  CODEX_PERMISSION_MODES,
  type Settings,
} from "./settings";
import {
  MAX_AGE_DAYS_OPTIONS,
  MAX_TOTAL_BYTES_OPTIONS,
  formatStorageSummary,
  limitToSelectValue,
  parseOptionalLimit,
  type CleanupMode,
  type StorageStats,
} from "./storage";
import "./settings.css";

export type SectionId = "permissions" | "cli" | "storage";

type SettingNavItem = {
  id: SectionId;
  group: string;
  label: string;
  icon: string;
  keywords: string[];
};

const NAV_ITEMS: SettingNavItem[] = [
  {
    id: "permissions",
    group: "助手与权限",
    label: "权限",
    icon: "shield",
    keywords: [
      "权限",
      "默认权限",
      "审批",
      "只读",
      "完全访问",
      "codex",
      "antigravity",
      "agy",
      "turbo",
      "permission",
    ],
  },
  {
    id: "cli",
    group: "助手与权限",
    label: "CLI 环境",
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
      "oauth",
      "codex",
      "antigravity",
      "agy",
      "exe",
      "cmd",
    ],
  },
  {
    id: "storage",
    group: "数据与存储",
    label: "存储管理",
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
    ],
  },
];

function copyText(text: string, onDone: () => void) {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    void navigator.clipboard.writeText(text).then(onDone).catch(() => {});
  }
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
  if (!description) return null;
  return (
    <span className={risky ? "settings-hint risky" : "settings-hint"}>
      <button
        type="button"
        className="settings-hint-trigger"
        aria-label={`${label}说明`}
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

export function SettingsDialog({
  open,
  onClose,
  settings,
  onChange,
  initialSection = "permissions",
  cliEnv,
  cliChecking = false,
  cliLogin = {},
  cliError = "",
  onSectionChange,
  onRecheckCli,
  onPickCli,
  onClearCli,
  onStartCliLogin,
  onCancelCliLogin,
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
  cliError?: string;
  onSectionChange?: (section: SectionId) => void;
  onRecheckCli?: (agent?: Agent) => void;
  onPickCli?: (agent: Agent) => void;
  onClearCli?: (agent: Agent) => void;
  onStartCliLogin?: (agent: Agent) => void;
  onCancelCliLogin?: (agent: Agent) => void;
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
  const dialogRef = useRef<HTMLDialogElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const wasOpenRef = useRef(false);
  const [query, setQuery] = useState("");
  const [section, setSection] = useState<SectionId>(initialSection);
  const [copiedKey, setCopiedKey] = useState<string>("");
  const [confirmClearAll, setConfirmClearAll] = useState(false);
  const envMap = cliEnv ?? initialCliEnvMap();

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open) {
      if (!dialog.open) dialog.showModal();
      if (!wasOpenRef.current) {
        setQuery("");
        setSection(initialSection);
        setCopiedKey("");
        setConfirmClearAll(false);
        setTimeout(() => searchRef.current?.focus(), 0);
      } else {
        setSection(initialSection);
        setConfirmClearAll(false);
      }
      wasOpenRef.current = true;
    } else {
      wasOpenRef.current = false;
      if (dialog.open) dialog.close();
    }
  }, [open, initialSection]);

  const filteredNav = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return NAV_ITEMS;
    return NAV_ITEMS.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.group.toLowerCase().includes(q) ||
        item.keywords.some((k) => k.toLowerCase().includes(q)),
    );
  }, [query]);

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

  function flashCopied(key: string) {
    setCopiedKey(key);
    window.setTimeout(() => {
      setCopiedKey((prev) => (prev === key ? "" : prev));
    }, 1600);
  }

  const q = query.trim().toLowerCase();
  const showCodex =
    !q ||
    ["codex", "默认权限", "权限", "只读", "请求批准", "帮我批准", "完全访问"].some(
      (k) => k.includes(q) || q.includes(k),
    );
  const showAgy =
    !q ||
    ["antigravity", "agy", "默认权限", "权限", "请求批准", "turbo", "完全访问"].some(
      (k) => k.includes(q) || q.includes(k),
    );

  const codexMode =
    CODEX_PERMISSION_MODES.find(
      (m) => m.value === settings.defaultPermissions.codex,
    ) ?? CODEX_PERMISSION_MODES[0];
  const agyMode =
    AGY_PERMISSION_MODES.find(
      (m) => m.value === settings.defaultPermissions.agy,
    ) ?? AGY_PERMISSION_MODES[0];

  function updatePermission(agent: Agent, value: string) {
    onChange({
      ...settings,
      defaultPermissions: {
        ...settings.defaultPermissions,
        [agent]: value,
      },
    });
  }

  const headerTitle =
    activeSection === "permissions"
      ? "权限"
      : activeSection === "cli"
        ? "CLI 环境"
        : activeSection === "storage"
          ? "存储管理"
          : "设置";
  const headerDesc =
    activeSection === "cli"
      ? "查看 Codex 与 Antigravity 的安装路径、版本和登录状态。登录由官方 CLI 完成，Creel 不保存账号密码或 API Key。"
      : activeSection === "storage"
        ? "管理本地图片附件的存储位置、空间配额与自动清理策略。清理图片不会删除对话文字记录。"
        : "配置新建对话和草稿的默认权限策略。修改仅影响之后新建的对话，重启后保留。";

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
              placeholder="搜索设置…"
              aria-label="搜索设置"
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
                    </button>
                  ))}
                </div>
              ))
            ) : (
              <div className="settings-empty-nav">未找到匹配设置</div>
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
              title="关闭设置"
              aria-label="关闭设置"
              onClick={onClose}
            >
              <Icon name="x" />
            </button>
          </div>

          <div className="settings-body">
            {activeSection === "permissions" && (showCodex || showAgy) ? (
              <div className="settings-section">
                <h3>默认权限</h3>
                <div className="settings-card">
                  {showCodex && (
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>Codex 默认权限</strong>
                      </div>
                      <div className="settings-row-control">
                        <PermissionHint
                          id="settings-perm-tip-codex"
                          label="Codex 默认权限"
                          description={codexMode.description}
                          risky={codexMode.tone === "danger"}
                        />
                        <Select
                          label="Codex 默认权限"
                          value={settings.defaultPermissions.codex}
                          options={CODEX_PERMISSION_MODES.map((m) => ({
                            value: m.value,
                            label: m.name ?? m.value,
                            description: m.description,
                            tone: m.tone,
                          }))}
                          onChange={(v) => updatePermission("codex", v)}
                        />
                      </div>
                    </div>
                  )}

                  {showAgy && (
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>Antigravity 默认权限</strong>
                      </div>
                      <div className="settings-row-control">
                        <PermissionHint
                          id="settings-perm-tip-agy"
                          label="Antigravity 默认权限"
                          description={agyMode.description}
                          risky={agyMode.tone === "danger"}
                        />
                        <Select
                          label="Antigravity 默认权限"
                          value={settings.defaultPermissions.agy}
                          options={AGY_PERMISSION_MODES.map((m) => ({
                            value: m.value,
                            label: m.name ?? m.value,
                            description: m.description,
                            tone: m.tone,
                          }))}
                          onChange={(v) => updatePermission("agy", v)}
                        />
                      </div>
                    </div>
                  )}
                </div>
              </div>
            ) : activeSection === "cli" ? (
              <div className="settings-section">
                <div className="cli-section-bar">
                  <h3>助手运行环境</h3>
                  <button
                    type="button"
                    className="cli-btn"
                    disabled={cliChecking || !onRecheckCli}
                    onClick={() => onRecheckCli?.()}
                  >
                    <Icon name="refresh" />
                    <span>{cliChecking ? "检测中…" : "全部重新检测"}</span>
                  </button>
                </div>

                {cliError && (
                  <div className="cli-inline-alert" role="alert">
                    {cliError}
                  </div>
                )}

                <div className="cli-card-list">
                  {CLI_AGENTS.map((a) => {
                    const env = envMap[a];
                    const name = agentDisplayName(a);
                    const tone = statusTone(env.status);
                    const label = statusLabel(env.status);
                    const isChecking = env.status === "checking";
                    const loginState = cliLogin[a];
                    const isLoggingIn = loginState?.phase === "running";
                    const cmd = loginCommand(a);
                    const isManual = !isChecking && env.source === "manual";
                    const showFallbackDetails =
                      env.status === "not_logged_in" ||
                      env.status === "error" ||
                      loginState?.phase === "failed";

                    return (
                      <div key={a} className="cli-card" data-cli-agent={a}>
                        <div className="cli-card-head">
                          <div className="cli-card-title">
                            <Icon name={a} />
                            <strong>{name}</strong>
                          </div>
                          <span className={`cli-badge cli-badge-${tone}`}>
                            {label}
                          </span>
                        </div>

                        <dl className="cli-meta">
                          <div className="cli-meta-row">
                            <dt>版本</dt>
                            <dd>
                              {isChecking
                                ? "检测中…"
                                : env.version || "—"}
                            </dd>
                          </div>
                          <div className="cli-meta-row">
                            <dt>路径</dt>
                            <dd className="cli-path-cell">
                              {!isChecking && env.source && (
                                <span
                                  className={
                                    isManual
                                      ? "cli-source-tag manual"
                                      : "cli-source-tag"
                                  }
                                >
                                  {sourceLabel(env.source)}
                                </span>
                              )}
                              <span
                                className="cli-path-text"
                                title={!isChecking ? env.path : undefined}
                              >
                                {isChecking
                                  ? "检测中…"
                                  : env.path || "未检测到"}
                              </span>
                            </dd>
                          </div>
                          {!isChecking && env.authSummary && (
                            <div className="cli-meta-row">
                              <dt>登录</dt>
                              <dd>{env.authSummary}</dd>
                            </div>
                          )}
                          {!isChecking && env.detail && (
                            <div className="cli-meta-row">
                              <dt>说明</dt>
                              <dd className="cli-detail-text">{env.detail}</dd>
                            </div>
                          )}
                        </dl>

                        {loginState?.phase === "running" && loginState.authUrl && (
                          <div className="cli-auth-fallback">
                            <span className="cli-auth-fallback-label">
                              浏览器未自动打开？
                            </span>
                            <span
                              className="cli-auth-url"
                              title={loginState.authUrl}
                            >
                              {loginState.authUrl}
                            </span>
                            <button
                              type="button"
                              className="cli-btn cli-btn-sm"
                              onClick={() =>
                                copyText(loginState.authUrl!, () =>
                                  flashCopied(`url:${a}`),
                                )
                              }
                            >
                              <Icon
                                name={copiedKey === `url:${a}` ? "check" : "copy"}
                              />
                              <span>
                                {copiedKey === `url:${a}` ? "已复制" : "复制链接"}
                              </span>
                            </button>
                          </div>
                        )}

                        {loginState?.phase === "failed" && loginState.message && (
                          <div className="cli-login-error" role="alert">
                            {loginState.message}
                          </div>
                        )}

                        <div className="cli-actions">
                          {isLoggingIn ? (
                            <>
                              <button
                                type="button"
                                className="cli-btn cli-btn-primary"
                                disabled
                              >
                                等待浏览器确认…
                              </button>
                              <button
                                type="button"
                                className="cli-btn"
                                onClick={() => onCancelCliLogin?.(a)}
                              >
                                取消
                              </button>
                            </>
                          ) : env.status === "not_logged_in" ? (
                            <>
                              <button
                                type="button"
                                className="cli-btn cli-btn-primary"
                                disabled={!onStartCliLogin}
                                onClick={() => onStartCliLogin?.(a)}
                              >
                                {loginState?.phase === "failed" ? "重试登录" : "登录"}
                              </button>
                              <button
                                type="button"
                                className="cli-btn"
                                disabled={!onPickCli}
                                onClick={() => onPickCli?.(a)}
                              >
                                定位文件…
                              </button>
                              {isManual && (
                                <button
                                  type="button"
                                  className="cli-btn"
                                  disabled={!onClearCli}
                                  onClick={() => onClearCli?.(a)}
                                >
                                  恢复自动检测
                                </button>
                              )}
                              <button
                                type="button"
                                className="cli-btn"
                                disabled={isChecking || !onRecheckCli}
                                onClick={() => onRecheckCli?.(a)}
                              >
                                重新检测
                              </button>
                            </>
                          ) : env.status === "not_found" ||
                            env.status === "invalid_path" ? (
                            <>
                              <button
                                type="button"
                                className="cli-btn cli-btn-primary"
                                disabled={!onPickCli}
                                onClick={() => onPickCli?.(a)}
                              >
                                定位可执行文件…
                              </button>
                              {isManual && (
                                <button
                                  type="button"
                                  className="cli-btn"
                                  disabled={!onClearCli}
                                  onClick={() => onClearCli?.(a)}
                                >
                                  恢复自动检测
                                </button>
                              )}
                              <button
                                type="button"
                                className="cli-btn"
                                disabled={isChecking || !onRecheckCli}
                                onClick={() => onRecheckCli?.(a)}
                              >
                                重新检测
                              </button>
                            </>
                          ) : (
                            <>
                              <button
                                type="button"
                                className="cli-btn"
                                disabled={isChecking || !onRecheckCli}
                                onClick={() => onRecheckCli?.(a)}
                              >
                                重新检测
                              </button>
                              <button
                                type="button"
                                className="cli-btn"
                                disabled={!onPickCli}
                                onClick={() => onPickCli?.(a)}
                              >
                                更换路径…
                              </button>
                              {isManual && (
                                <button
                                  type="button"
                                  className="cli-btn"
                                  disabled={!onClearCli}
                                  onClick={() => onClearCli?.(a)}
                                >
                                  恢复自动检测
                                </button>
                              )}
                            </>
                          )}
                        </div>

                        {showFallbackDetails && (
                          <details className="cli-fallback-details">
                            <summary>手动命令兜底</summary>
                            <div className="cli-fallback-cmd">
                              <code>{cmd}</code>
                              <button
                                type="button"
                                className="cli-btn cli-btn-sm"
                                onClick={() =>
                                  copyText(cmd, () => flashCopied(`cmd:${a}`))
                                }
                              >
                                <Icon
                                  name={copiedKey === `cmd:${a}` ? "check" : "copy"}
                                />
                                <span>
                                  {copiedKey === `cmd:${a}` ? "已复制" : "复制命令"}
                                </span>
                              </button>
                            </div>
                          </details>
                        )}
                      </div>
                    );
                  })}
                </div>
              </div>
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
                    <h3>占用概览</h3>
                    {onRefreshStorage && (
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={storageLoading || storageBusy}
                        onClick={onRefreshStorage}
                      >
                        <Icon name="refresh" />
                        <span>{storageLoading ? "统计中…" : "刷新统计"}</span>
                      </button>
                    )}
                  </div>
                  <div className="settings-card storage-card">
                    <div className="storage-summary-line">
                      <strong>
                        {storageLoading && !storageStats
                          ? "正在统计附件占用…"
                          : storageStats
                            ? formatStorageSummary(storageStats)
                            : "暂无统计信息"}
                      </strong>
                    </div>
                    <div className="cli-meta-row storage-path-row">
                      <dt>位置</dt>
                      <dd className="cli-path-cell">
                        {storageStats && (
                          <span
                            className={
                              storageStats.isDefault
                                ? "cli-source-tag"
                                : "cli-source-tag manual"
                            }
                          >
                            {storageStats.isDefault ? "默认" : "自定义"}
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
                        更改位置…
                      </button>
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={!onOpenStorageDir}
                        onClick={() => onOpenStorageDir?.()}
                      >
                        打开文件夹
                      </button>
                      {storageStats && !storageStats.isDefault && (
                        <button
                          type="button"
                          className="cli-btn"
                          disabled={storageBusy || !onResetStorageDir}
                          onClick={() => onResetStorageDir?.()}
                        >
                          恢复默认
                        </button>
                      )}
                    </div>
                  </div>
                </div>

                <div>
                  <h3>自动清理策略</h3>
                  <div className="settings-card">
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>空间上限</strong>
                        <span>
                          超出上限时优先清理未引用临时文件，再按最久未用淘汰旧图片，文字历史保留。
                        </span>
                      </div>
                      <Select
                        label="空间上限"
                        value={limitToSelectValue(storageStats?.maxTotalBytes)}
                        options={MAX_TOTAL_BYTES_OPTIONS.map((o) => ({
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
                        <strong>保留时长</strong>
                        <span>超过保留天数的本地图片文件会自动淘汰。</span>
                      </div>
                      <Select
                        label="保留时长"
                        value={limitToSelectValue(storageStats?.maxAgeDays)}
                        options={MAX_AGE_DAYS_OPTIONS.map((o) => ({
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
                  <h3>手动释放空间</h3>
                  <div className="settings-card">
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>清理过期与临时图片</strong>
                        <span>
                          删除残留临时文件、超过 24 小时的未发送孤儿图片，以及超出配额或保留天数的旧图片。
                        </span>
                      </div>
                      <button
                        type="button"
                        className="cli-btn"
                        disabled={storageBusy || !onCleanupStorage}
                        onClick={() => onCleanupStorage?.("expired")}
                      >
                        清理过期与临时图片
                      </button>
                    </div>
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>清空全部图片附件</strong>
                        <span className="settings-risky-note">
                          仅删除本地图片缓存文件，不影响对话文字记录；历史图片将显示为“图片已缺失”。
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
                            确认清空
                          </button>
                          <button
                            type="button"
                            className="cli-btn"
                            disabled={storageBusy}
                            onClick={() => setConfirmClearAll(false)}
                          >
                            取消
                          </button>
                        </div>
                      ) : (
                        <button
                          type="button"
                          className="cli-btn storage-btn-danger-outline"
                          disabled={storageBusy || !onCleanupStorage}
                          onClick={() => setConfirmClearAll(true)}
                        >
                          清空全部图片附件
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              </div>
            ) : (
              <div className="settings-empty-pane">没有匹配的设置项</div>
            )}
          </div>
        </section>
      </div>
    </dialog>
  );
}
