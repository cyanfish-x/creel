import { dockCx, dockStyles } from "./dockStyles";
import { useEffect, useState, type ReactNode } from "react";
import { FileContextMenu, type FileTarget } from "./FileContextMenu";
import { TreeIcon } from "./TreeIcon";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import { formatError } from "./errors";
import { listDir, type DirEntry } from "./fs";
import type { useFileTreeLayout } from "./useFileTreeLayout";

type Props = {
  projectId: number;
  projectLabel: string;
  path: string;
  layout: ReturnType<typeof useFileTreeLayout>;
  onOpenFile: (path: string) => void;
  setNotice: (text: string) => void;
  reveal: (path: string, external: boolean) => Promise<void>;
};

export function FileTree({ projectId, projectLabel, path, layout, onOpenFile, setNotice, reveal }: Props) {
  const s = useStrings();
  const { treeRef, treeOpen, overlay, treeResizing, grip, closeOverlay } = layout;
  const [entriesByDir, setEntriesByDir] = useState<Record<string, DirEntry[]>>(
    {},
  );
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set([""]));
  const [treeLoading, setTreeLoading] = useState(false);
  const [target, setTarget] = useState<FileTarget | null>(null);

  async function loadDir(dirPath: string) {
    setTreeLoading(true);
    try {
      const res = await listDir(projectId, dirPath);
      setEntriesByDir((prev) => ({ ...prev, [dirPath]: res.entries }));
    } catch (e) {
      setNotice(s.fileTab.readDirFailed(formatError(e, s.errors)));
    } finally {
      setTreeLoading(false);
    }
  }

  useEffect(() => {
    if (treeOpen && !entriesByDir[""]) {
      void loadDir("");
    }
  }, [treeOpen, projectId]);

  function toggleDir(dirPath: string) {
    const next = new Set(expanded);
    if (!next.delete(dirPath)) {
      next.add(dirPath);
      if (!Object.hasOwn(entriesByDir, dirPath)) void loadDir(dirPath);
    }
    setExpanded(next);
  }

  async function refreshTree() {
    const dirs = [...expanded];
    setTreeLoading(true);
    try {
      const results = await Promise.all(
        dirs.map(async (d) => [d, (await listDir(projectId, d)).entries] as const),
      );
      setEntriesByDir((prev) => {
        const next = { ...prev };
        for (const [d, items] of results) next[d] = items;
        return next;
      });
    } catch (e) {
      setNotice(s.fileTab.refreshDirFailed(formatError(e, s.errors)));
    } finally {
      setTreeLoading(false);
    }
  }

  function renderTree(dirPath: string, depth: number): ReactNode {
    const items = entriesByDir[dirPath];
    if (!items) return null;
    return items.map((entry) => {
      function openMenu(e: React.MouseEvent) {
        e.preventDefault();
        e.stopPropagation();
        setTarget({ left: e.clientX, top: e.clientY, path: entry.path, isDir: entry.isDir });
      }
      if (entry.isDir) {
        const isOpen = expanded.has(entry.path);
        return (
          <div key={`d:${entry.path}`}>
            <button
              className={dockCx("fvTreeRow")}
              style={{ paddingLeft: 8 + depth * 14 }}
              title={entry.path}
              onContextMenu={openMenu}
              aria-expanded={isOpen}
              onClick={() => toggleDir(entry.path)}
            >
              <Icon name={isOpen ? "down" : "right"} />
              <TreeIcon name={entry.name} directory open={isOpen} />
              <span className={dockCx("clip")}>{entry.name}</span>
            </button>
            {isOpen && renderTree(entry.path, depth + 1)}
          </div>
        );
      }
      const active = entry.path === path;
      return (
        <button
          key={`f:${entry.path}`}
          onContextMenu={openMenu}
          className={dockCx(active ? "fvTreeRow active" : "fvTreeRow")}
          style={{ paddingLeft: 26 + depth * 14 }}
          title={entry.path}
          onClick={() => {
            closeOverlay();
            onOpenFile(entry.path);
          }}
        >
          <TreeIcon name={entry.name} />
          <span className={dockCx("clip")}>{entry.name}</span>
        </button>
      );
    });
  }

  return (
    <>
        <aside
          ref={treeRef}
          className={dockCx("fvTree")}
          aria-label={s.fileTab.fileTreeAria}
          aria-hidden={!treeOpen}
        >
          {treeOpen && !overlay && (
            <div
              className={dockCx(treeResizing ? "fvTreeGrip active" : "fvTreeGrip")}
              role="separator"
              aria-orientation="vertical"
              aria-label={s.fileTab.resizeTreeAria}
              {...grip}
            />
          )}
          <div className={dockCx("fvTreeInner")}>
            <div className={dockCx("fvTreeHead")}>
              <span className={dockCx("clip")}>{projectLabel}</span>
              <button
                className={dockCx(treeLoading ? "fvIconBtn pending" : "fvIconBtn")}
                title={s.fileTab.refreshTree}
                aria-label={s.fileTab.refreshTree}
                tabIndex={treeOpen ? 0 : -1}
                onClick={() => void refreshTree()}
              >
                <Icon name="refresh" />
              </button>
            </div>
            <div className={dockCx("fvTreeList")}>{renderTree("", 0)}</div>
          </div>
        </aside>
      {target && <FileContextMenu target={target} onClose={() => setTarget(null)}
        onReveal={file => void reveal(file, false)} onOpened={closeOverlay} notify={setNotice} />}
    </>
  );
}
