import { useEffect, useState } from "react";
import { Icon } from "./Icon";
import { formatError } from "./errors";
import { useStrings } from "./i18n";
import { git, type Branches, type Status } from "./git";

type Props = {
  project: number;
  projectLabel: string;
  status: Status | null | undefined;
  busy: boolean;
  open: boolean;
  toggle: () => void;
  close: () => void;
  onStatus: (next: Status | null) => void;
  onChanged: () => void;
};

export function BranchPicker({
  project,
  projectLabel,
  status,
  busy,
  open,
  toggle,
  close,
  onStatus,
  onChanged,
}: Props) {
  const s = useStrings();
  const [branches, setBranches] = useState<Branches>();
  const [loading, setLoading] = useState(false);
  const [switching, setSwitching] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    if (!open) return;
    let alive = true;
    setLoading(true);
    setError("");
    git<Branches>(project, "branches")
      .then((data) => {
        if (alive) setBranches(data);
      })
      .catch((e) => {
        if (alive) setError(formatError(e, s.errors));
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [open, project]);

  if (!status) return null;

  const current = status.branch;
  const label = current || (status.oid ? `HEAD · ${status.oid.slice(0, 7)}` : "HEAD");

  async function choose(name: string) {
    if (switching || busy) return;
    if (name === current) {
      close();
      return;
    }
    setSwitching(name);
    setError("");
    try {
      await git(project, "switch", { name, version: status?.version });
      const next = await git<Status>(project, "status");
      onStatus(next);
      onChanged();
      close();
    } catch (e) {
      setError(formatError(e, s.errors) || s.branchPicker.switchFailed);
    } finally {
      setSwitching("");
    }
  }

  return (
    <>
      <button
        type="button"
        className="branchBtn"
        disabled={busy}
        aria-expanded={open}
        title={busy ? s.branchPicker.busyDisabled : `${projectLabel} · ${label}`}
        onClick={(e) => {
          e.stopPropagation();
          toggle();
        }}
      >
        <Icon name="git" />
        <span className="clip">{label}</span>
        <Icon name="down" />
      </button>
      {open && (
        <div
          className="menu branch"
          onClick={(e) => e.stopPropagation()}
        >
          <small className="branchHead">
            <Icon name="folder" />
            <span className="clip">{projectLabel}</span>
          </small>
          {error && <div className="branchError">{error}</div>}
          {loading && !branches && <small>{s.branchPicker.loadingBranches}</small>}
          {branches?.local.map((b) => {
            const active = b.name === current;
            return (
              <button
                key={b.name}
                type="button"
                className={active ? "active" : undefined}
                disabled={!!switching || busy}
                title={b.name}
                onClick={() => void choose(b.name)}
              >
                <Icon name="git" />
                <span className="clip">{b.name}</span>
                {active && (
                  <span className="push">
                    <Icon name="check" />
                  </span>
                )}
              </button>
            );
          })}
          {branches && !branches.local.length && (
            <small>{s.branchPicker.noLocalBranches}</small>
          )}
        </div>
      )}
    </>
  );
}
