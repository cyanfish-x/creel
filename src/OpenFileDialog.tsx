import { useEffect, useRef, useState } from "react";
import { Icon } from "./Icon";
import { formatError } from "./errors";
import { useStrings } from "./i18n";
import { baseName, searchFiles } from "./fs";

type Props = {
  open: boolean;
  projectId: number;
  recentFiles: string[];
  onPick: (path: string) => void;
  onClose: () => void;
};

function highlightMatch(text: string, query: string) {
  const q = query.trim();
  if (!q) return text;
  const lower = text.toLowerCase();
  const qLower = q.toLowerCase();
  const idx = lower.indexOf(qLower);
  if (idx < 0) return text;
  return (
    <>
      {text.slice(0, idx)}
      <mark>{text.slice(idx, idx + q.length)}</mark>
      {text.slice(idx + q.length)}
    </>
  );
}

export function OpenFileDialog({
  open,
  projectId,
  recentFiles,
  onPick,
  onClose,
}: Props) {
  const s = useStrings();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [activeIdx, setActiveIdx] = useState(0);
  const seqRef = useRef(0);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open) {
      setQuery("");
      setResults([]);
      setError("");
      setActiveIdx(0);
      if (!dialog.open) dialog.showModal();
      requestAnimationFrame(() => inputRef.current?.focus());
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const trimmed = query.trim();
    if (!trimmed) {
      setLoading(false);
      setError("");
      setResults([]);
      return;
    }
    const id = ++seqRef.current;
    setLoading(true);
    const timer = setTimeout(() => {
      searchFiles(projectId, trimmed, 50)
        .then((res) => {
          if (seqRef.current !== id) return;
          setResults(res.files);
          setActiveIdx(0);
          setError("");
        })
        .catch((err) => {
          if (seqRef.current !== id) return;
          setError(formatError(err, s.errors));
          setResults([]);
        })
        .finally(() => {
          if (seqRef.current === id) setLoading(false);
        });
    }, 90);
    return () => clearTimeout(timer);
  }, [open, projectId, query]);

  const trimmed = query.trim();
  const list = trimmed ? results : recentFiles;

  function choose(path: string) {
    onPick(path);
    onClose();
  }

  return (
    <dialog
      ref={dialogRef}
      className="searchDialog openFileDialog"
      aria-label={s.openFile.label}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="searchHead">
        <span className="openFileBadge">
          <Icon name="file" />
          {s.openFile.badge}
        </span>
        <input
          ref={inputRef}
          type="search"
          placeholder={s.openFile.placeholder}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setActiveIdx(0);
          }}
          onKeyDown={(e) => {
            if (!list.length) return;
            if (e.key === "ArrowDown") {
              e.preventDefault();
              setActiveIdx((i) => Math.min(i + 1, list.length - 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setActiveIdx((i) => Math.max(i - 1, 0));
            } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
              e.preventDefault();
              const picked = list[activeIdx];
              if (picked) choose(picked);
            }
          }}
        />
        {loading && <small className="searchStatus">{s.openFile.searching}</small>}
        <kbd>Esc</kbd>
      </div>
      <div className="searchResults">
        {!trimmed && list.length > 0 && (
          <div className="openFileGroup">{s.openFile.recentGroup}</div>
        )}
        {error ? (
          <div className="searchEmpty">{error}</div>
        ) : list.length ? (
          list.map((relPath, i) => {
            const name = baseName(relPath);
            const dir = relPath.includes("/")
              ? relPath.slice(0, relPath.lastIndexOf("/"))
              : "";
            return (
              <button
                key={relPath}
                className={i === activeIdx ? "searchItem active" : "searchItem"}
                onMouseEnter={() => setActiveIdx(i)}
                onClick={() => choose(relPath)}
              >
                <Icon name="file" />
                <div className="searchText">
                  <div className="searchRow">
                    <span className="clip">{highlightMatch(name, trimmed)}</span>
                    {dir && (
                      <span className="openFileDir clip">
                        {highlightMatch(dir, trimmed)}
                      </span>
                    )}
                  </div>
                </div>
              </button>
            );
          })
        ) : (
          <div className="searchEmpty">
            {trimmed
              ? loading
                ? s.openFile.searchingFiles
                : s.openFile.noMatches
              : s.openFile.emptyRecent}
          </div>
        )}
      </div>
    </dialog>
  );
}
