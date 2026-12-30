import { settingsCx } from "./settingsStyles";
import { isTauri } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import {
  deleteCustomAgent,
  formatArgsLine,
  listCustomAgents,
  parseArgsLine,
  pickCustomAgentExecutable,
  saveCustomAgent,
  slugifyAgentId,
  type CustomAgentConfig,
} from "./agents";
import { useStrings } from "./i18n";
import { Icon } from "./Icon";

type FormState = {
  editingId: string | null;
  id: string;
  idTouched: boolean;
  name: string;
  command: string;
  argsLine: string;
  env: Record<string, string>;
  enabled: boolean;
};

function emptyForm(): FormState {
  return {
    editingId: null,
    id: "",
    idTouched: false,
    name: "",
    command: "",
    argsLine: "",
    env: {},
    enabled: true,
  };
}

export function CustomAgentsSection({ open }: { open: boolean }) {
  const strings = useStrings();
  const s = strings.customAgents;
  const native = isTauri();
  const [items, setItems] = useState<CustomAgentConfig[]>([]);
  const [form, setForm] = useState<FormState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!open) {
      setForm(null);
      setError("");
      return;
    }
    if (!native) return;
    let alive = true;
    void listCustomAgents()
      .then((list) => {
        if (alive) setItems(list);
      })
      .catch((err) => {
        if (alive) setError(String(err));
      });
    return () => {
      alive = false;
    };
  }, [open, native]);

  async function refreshList() {
    if (!native) return;
    const list = await listCustomAgents();
    setItems(list);
  }

  async function handleBrowse() {
    if (!form || !native) return;
    setError("");
    try {
      const picked = await pickCustomAgentExecutable(strings, form.command);
      if (picked) {
        setForm((prev) => (prev ? { ...prev, command: picked } : prev));
      }
    } catch (err) {
      setError(String(err));
    }
  }

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!form || busy) return;
    setBusy(true);
    setError("");
    try {
      await saveCustomAgent({
        id: form.id.trim(),
        name: form.name.trim(),
        command: form.command.trim(),
        args: parseArgsLine(form.argsLine),
        env: form.env,
        enabled: form.enabled,
      });
      await refreshList();
      setForm(null);
    } catch (err) {
      setError(s.saveFailed(String(err)));
    } finally {
      setBusy(false);
    }
  }

  async function handleToggle(item: CustomAgentConfig) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await saveCustomAgent({ ...item, enabled: !item.enabled });
      await refreshList();
    } catch (err) {
      setError(s.saveFailed(String(err)));
    } finally {
      setBusy(false);
    }
  }

  async function handleDelete(id: string) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await deleteCustomAgent(id);
      await refreshList();
      if (form?.editingId === id) setForm(null);
    } catch (err) {
      setError(s.deleteFailed(String(err)));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className={settingsCx("settings-section custom-agent-section")}>
      <div className={settingsCx("cli-section-bar")}>
        <h3>{s.sectionTitle}</h3>
        {native && !form && (
          <button
            type="button"
            className={settingsCx("cli-btn cli-btn-sm")}
            onClick={() => {
              setError("");
              setForm(emptyForm());
            }}
          >
            <Icon name="plus" />
            <span>{s.addBtn}</span>
          </button>
        )}
      </div>
      <p className={settingsCx("custom-agent-desc")}>{s.description}</p>

      {error && (
        <div className={settingsCx("cli-inline-alert")} role="alert">
          {error}
        </div>
      )}

      {!native ? (
        <div className={settingsCx("custom-agent-empty")}>{s.desktopOnly}</div>
      ) : (
        <>
          {form && (
            <form className={settingsCx("settings-card custom-agent-form")} onSubmit={handleSubmit}>
              <div className={settingsCx("custom-agent-grid")}>
                <label className={settingsCx("custom-agent-field")}>
                  <span>{s.nameLabel}</span>
                  <input
                    type="text"
                    value={form.name}
                    placeholder={s.namePlaceholder}
                    required
                    onChange={(e) => {
                      const name = e.target.value;
                      setForm((prev) =>
                        prev
                          ? {
                              ...prev,
                              name,
                              id:
                                !prev.editingId && !prev.idTouched
                                  ? slugifyAgentId(name)
                                  : prev.id,
                            }
                          : prev,
                      );
                    }}
                  />
                </label>
                <label className={settingsCx("custom-agent-field")}>
                  <span>{s.idLabel}</span>
                  <input
                    type="text"
                    value={form.id}
                    placeholder={s.idPlaceholder}
                    disabled={Boolean(form.editingId)}
                    required
                    onChange={(e) =>
                      setForm((prev) =>
                        prev
                          ? { ...prev, id: e.target.value, idTouched: true }
                          : prev,
                      )
                    }
                  />
                </label>
              </div>
              <label className={settingsCx("custom-agent-field")}>
                <span>{s.commandLabel}</span>
                <div className={settingsCx("custom-agent-cmd-row")}>
                  <input
                    type="text"
                    value={form.command}
                    placeholder={s.commandPlaceholder}
                    required
                    onChange={(e) =>
                      setForm((prev) =>
                        prev ? { ...prev, command: e.target.value } : prev,
                      )
                    }
                  />
                  <button
                    type="button"
                    className={settingsCx("cli-btn")}
                    onClick={handleBrowse}
                  >
                    {s.browseBtn}
                  </button>
                </div>
              </label>
              <label className={settingsCx("custom-agent-field")}>
                <span>{s.argsLabel}</span>
                <input
                  type="text"
                  value={form.argsLine}
                  placeholder={s.argsPlaceholder}
                  onChange={(e) =>
                    setForm((prev) =>
                      prev ? { ...prev, argsLine: e.target.value } : prev,
                    )
                  }
                />
              </label>
              <div className={settingsCx("cli-actions")}>
                <button
                  type="submit"
                  className={settingsCx("cli-btn cli-btn-primary")}
                  disabled={busy}
                >
                  {s.saveBtn}
                </button>
                <button
                  type="button"
                  className={settingsCx("cli-btn")}
                  disabled={busy}
                  onClick={() => {
                    setForm(null);
                    setError("");
                  }}
                >
                  {strings.common.cancel}
                </button>
              </div>
            </form>
          )}

          {items.length === 0 ? (
            !form && <div className={settingsCx("custom-agent-empty")}>{s.empty}</div>
          ) : (
            <div className={settingsCx("settings-card agent-list")}>
              {items.map((item) => {
                const cmdText = [item.command, ...item.args].join(" ");
                return (
                  <div key={item.id} className={settingsCx("agent-row")}>
                    <div className={settingsCx("agent-row-main")}>
                      <div className={settingsCx("agent-avatar")}>
                        <Icon name="spark" />
                      </div>
                      <div className={settingsCx("agent-row-body")}>
                        <div className={settingsCx("agent-row-top")}>
                          <div className={settingsCx("agent-identity")}>
                            <strong>{item.name}</strong>
                            <span className={settingsCx("custom-agent-id")}>{item.id}</span>
                          </div>
                          <div className={settingsCx("agent-row-actions")}>
                            <button
                              type="button"
                              className={settingsCx("cli-btn cli-btn-sm")}
                              disabled={busy}
                              onClick={() => void handleToggle(item)}
                            >
                              {item.enabled ? s.disabled : s.enabled}
                            </button>
                            <button
                              type="button"
                              className={settingsCx("cli-btn cli-btn-sm")}
                              disabled={busy}
                              onClick={() => {
                                setError("");
                                setForm({
                                  editingId: item.id,
                                  id: item.id,
                                  idTouched: true,
                                  name: item.name,
                                  command: item.command,
                                  argsLine: formatArgsLine(item.args),
                                  env: item.env ?? {},
                                  enabled: item.enabled,
                                });
                              }}
                            >
                              {s.editBtn}
                            </button>
                            <button
                              type="button"
                              className={settingsCx("cli-btn cli-btn-sm btn-danger-outline")}
                              disabled={busy}
                              onClick={() => void handleDelete(item.id)}
                            >
                              {s.deleteBtn}
                            </button>
                          </div>
                        </div>
                        <div className={settingsCx("agent-row-sub")}>
                          <div className={settingsCx("agent-summary")}>
                            <span
                              className={
                                settingsCx(item.enabled
                                  ? "agent-status ok"
                                  : "agent-status checking")
                              }
                            >
                              {item.enabled ? s.enabled : s.disabled}
                            </span>
                            <span
                              className={settingsCx("agent-summary-sep")}
                              aria-hidden="true"
                            >
                              ·
                            </span>
                            <code className={settingsCx("custom-agent-cmd")} title={cmdText}>
                              {cmdText}
                            </code>
                          </div>
                        </div>
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </>
      )}
    </div>
  );
}
