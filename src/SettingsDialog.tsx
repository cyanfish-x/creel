import { useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "./Icon";
import { Select } from "./Select";
import {
  AGY_PERMISSION_MODES,
  CODEX_PERMISSION_MODES,
  type Settings,
} from "./settings";
import "./settings.css";

type SectionId = "permissions";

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
];

export function SettingsDialog({
  open,
  onClose,
  settings,
  onChange,
}: {
  open: boolean;
  onClose: () => void;
  settings: Settings;
  onChange: (next: Settings) => void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [section, setSection] = useState<SectionId>("permissions");

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open) {
      if (!dialog.open) dialog.showModal();
      setQuery("");
      setSection("permissions");
      setTimeout(() => searchRef.current?.focus(), 0);
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open]);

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

  function updatePermission(agent: "codex" | "agy", value: string) {
    onChange({
      ...settings,
      defaultPermissions: {
        ...settings.defaultPermissions,
        [agent]: value,
      },
    });
  }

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
                      onClick={() => setSection(item.id)}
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
              <h2>{activeSection === "permissions" ? "权限" : "设置"}</h2>
              <p>
                配置新建对话和草稿的默认权限策略。修改仅影响之后新建的对话，重启后保留。
              </p>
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
                        <span
                          className={
                            codexMode.tone === "danger"
                              ? "settings-risky-note"
                              : undefined
                          }
                        >
                          {codexMode.description}
                        </span>
                      </div>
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
                  )}

                  {showAgy && (
                    <div className="settings-row">
                      <div className="settings-row-info">
                        <strong>Antigravity 默认权限</strong>
                        <span
                          className={
                            agyMode.tone === "danger"
                              ? "settings-risky-note"
                              : undefined
                          }
                        >
                          {agyMode.description}
                        </span>
                      </div>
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
                  )}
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
