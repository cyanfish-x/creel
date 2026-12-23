import { useEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "./Icon";
import {
  CodeViewer,
  type CodeViewerHandle,
  type SearchStatus,
} from "./CodeViewer";
import {
  formatBytes,
  isImageFile,
  isMarkdownFile,
  isSvgFile,
  listDir,
  pathSegments,
  readFile,
  readImage,
  revealFile,
  type DirEntry,
  type ReadFileResult,
  type ReadImageResult,
} from "./fs";
import { MarkdownPreview } from "./MarkdownPreview";

import type { FileJumpTarget } from "./dock";

type Props = {
  active: boolean;
  projectId: number;
  projectLabel: string;
  path: string;
  external?: boolean;
  jumpTo?: FileJumpTarget;
  dark: boolean;
  onOpenFile: (relPath: string, line?: number) => void;
};

export function FileTab({
  active,
  projectId,
  projectLabel,
  path,
  external = false,
  jumpTo,
  dark,
  onOpenFile,
}: Props) {
  const isMd = isMarkdownFile(path);
  const isSvg = isSvgFile(path);
  const isBitmap = isImageFile(path);
  const hasPreviewToggle = isMd || isSvg;

  const [data, setData] = useState<ReadFileResult | null>(null);
  const [imageData, setImageData] = useState<ReadImageResult | null>(null);
  const [imageDim, setImageDim] = useState<{ width: number; height: number } | null>(null);
  const [viewMode, setViewMode] = useState<"preview" | "raw">(
    hasPreviewToggle ? "preview" : "raw",
  );
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [menuOpen, setMenuOpen] = useState(false);
  const [treeOpen, setTreeOpen] = useState(false);
  const [notice, setNotice] = useState("");
  const [entriesByDir, setEntriesByDir] = useState<Record<string, DirEntry[]>>(
    {},
  );
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set([""]));
  const [treeLoading, setTreeLoading] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [regexp, setRegexp] = useState(false);
  const [searchStatus, setSearchStatus] = useState<SearchStatus>({
    count: 0,
    index: 0,
  });
  const searchInputRef = useRef<HTMLInputElement>(null);
  const viewerRef = useRef<CodeViewerHandle>(null);
  const seqRef = useRef(0);
  const handledJumpSeqRef = useRef(0);

  function openSearch() {
    setMenuOpen(false);
    if (isBitmap || !data?.content) return;
    if (hasPreviewToggle && viewMode !== "raw") {
      setViewMode("raw");
    }
    setSearchOpen(true);
    requestAnimationFrame(() => {
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    });
  }

  function closeSearch() {
    setSearchOpen(false);
    viewerRef.current?.clearSearch();
    setSearchStatus({ count: 0, index: 0 });
  }

  function switchViewMode(next: "preview" | "raw") {
    if (next === viewMode) return;
    setViewMode(next);
    if (next === "preview" && searchOpen) {
      closeSearch();
    }
  }

  useEffect(() => {
    if (!active) return;
    function onKeyDown(e: KeyboardEvent) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        const target = e.target as Element | null;
        if (target?.closest("dialog")) return;
        if (isBitmap || !data?.content) return;
        e.preventDefault();
        openSearch();
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, isBitmap, data?.content, hasPreviewToggle, viewMode]);

  useEffect(() => {
    if (!searchOpen || viewMode !== "raw") return;
    const status = viewerRef.current?.applySearch(
      { query: searchQuery, caseSensitive, wholeWord, regexp },
      true,
    );
    if (status) setSearchStatus(status);
  }, [searchOpen, viewMode, searchQuery, caseSensitive, wholeWord, regexp, data?.content]);

  async function loadFile() {
    const id = ++seqRef.current;
    setLoading(true);
    setError("");
    setImageDim(null);
    try {
      if (isBitmap) {
        const img = await readImage(projectId, path, external);
        if (seqRef.current === id) {
          setData(null);
          setImageData(img);
        }
      } else if (isSvg) {
        const [res, img] = await Promise.all([
          readFile(projectId, path, external),
          readImage(projectId, path, external).catch(() => null),
        ]);
        if (seqRef.current === id) {
          setData(res);
          setImageData(img);
        }
      } else {
        const res = await readFile(projectId, path, external);
        if (seqRef.current === id) {
          setData(res);
          setImageData(null);
        }
      }
    } catch (e) {
      if (seqRef.current === id) {
        setData(null);
        setImageData(null);
        setError(String(e));
      }
    } finally {
      if (seqRef.current === id) setLoading(false);
    }
  }

  async function loadDir(dirPath: string) {
    setTreeLoading(true);
    try {
      const res = await listDir(projectId, dirPath);
      setEntriesByDir((prev) => ({ ...prev, [dirPath]: res.entries }));
    } catch (e) {
      setNotice(`读取目录失败：${String(e)}`);
    } finally {
      setTreeLoading(false);
    }
  }

  useEffect(() => {
    setViewMode(hasPreviewToggle ? "preview" : "raw");
    if (searchOpen) closeSearch();
    void loadFile();
  }, [projectId, path]);

  useEffect(() => {
    if (!jumpTo || !active || loading || !data?.content) return;
    if (handledJumpSeqRef.current === jumpTo.seq) return;
    if (hasPreviewToggle && viewMode !== "raw") {
      setViewMode("raw");
      return;
    }
    const raf = requestAnimationFrame(() => {
      handledJumpSeqRef.current = jumpTo.seq;
      viewerRef.current?.jumpToLine(jumpTo.line);
    });
    return () => cancelAnimationFrame(raf);
  }, [jumpTo, active, loading, data?.content, hasPreviewToggle, viewMode]);

  useEffect(() => {
    if (treeOpen && !entriesByDir[""]) {
      void loadDir("");
    }
  }, [treeOpen, projectId]);

  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNotice(""), 2400);
    return () => clearTimeout(t);
  }, [notice]);

  useEffect(() => {
    if (!menuOpen) return;
    function onPointerDown(e: PointerEvent) {
      if (!(e.target as Element).closest(".fvMenu,.fvMore")) {
        setMenuOpen(false);
      }
    }
    function onKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") setMenuOpen(false);
    }
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [menuOpen]);

  function toggleDir(dirPath: string) {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(dirPath)) {
        next.delete(dirPath);
      } else {
        next.add(dirPath);
        if (!entriesByDir[dirPath]) void loadDir(dirPath);
      }
      return next;
    });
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
      setNotice(`刷新目录失败：${String(e)}`);
    } finally {
      setTreeLoading(false);
    }
  }

  async function copyContent() {
    setMenuOpen(false);
    if (!data?.content) return;
    try {
      await navigator.clipboard.writeText(data.content);
      setNotice("已复制文件内容");
    } catch {
      setNotice("复制失败");
    }
  }

  async function copyPath() {
    setMenuOpen(false);
    const target = data?.absPath || imageData?.absPath || path;
    try {
      await navigator.clipboard.writeText(target);
      setNotice("已复制文件路径");
    } catch {
      setNotice("复制失败");
    }
  }

  async function reveal() {
    setMenuOpen(false);
    try {
      await revealFile(projectId, path, external);
    } catch (e) {
      setNotice(String(e));
    }
  }

  function renderTree(dirPath: string, depth: number): ReactNode {
    const items = entriesByDir[dirPath];
    if (!items) return null;
    return items.map((entry) => {
      if (entry.isDir) {
        const isOpen = expanded.has(entry.path);
        return (
          <div key={`d:${entry.path}`}>
            <button
              className="fvTreeRow"
              style={{ paddingLeft: 8 + depth * 14 }}
              title={entry.path}
              aria-expanded={isOpen}
              onClick={() => toggleDir(entry.path)}
            >
              <Icon name={isOpen ? "down" : "right"} />
              <Icon name="folder" />
              <span className="clip">{entry.name}</span>
            </button>
            {isOpen && renderTree(entry.path, depth + 1)}
          </div>
        );
      }
      const active = entry.path === path;
      return (
        <button
          key={`f:${entry.path}`}
          className={active ? "fvTreeRow active" : "fvTreeRow"}
          style={{ paddingLeft: 26 + depth * 14 }}
          title={entry.path}
          onClick={() => onOpenFile(entry.path)}
        >
          <Icon name="file" />
          <span className="clip">{entry.name}</span>
        </button>
      );
    });
  }

  const segments = pathSegments(path);
  const absPathTitle = data?.absPath || imageData?.absPath || path;

  function renderImageStage(img: ReadImageResult) {
    if (img.truncated || !img.dataUrl) {
      return (
        <div className="fvState">
          <span>
            图片过大（{formatBytes(img.size)}），已跳过预览（上限 10 MB）
          </span>
          <button onClick={() => void reveal()}>在资源管理器中显示</button>
        </div>
      );
    }
    return (
      <div className="fvImageStage">
        <div className="fvImageWrap">
          <img
            src={img.dataUrl}
            alt={segments.at(-1) ?? path}
            onLoad={(e) => {
              const el = e.currentTarget;
              if (el.naturalWidth > 0 && el.naturalHeight > 0) {
                setImageDim({ width: el.naturalWidth, height: el.naturalHeight });
              }
            }}
          />
        </div>
        <div className="fvImageMeta">
          {imageDim && (
            <span>
              {imageDim.width} × {imageDim.height}
            </span>
          )}
          <span>{formatBytes(img.size)}</span>
          <span>{img.mime}</span>
        </div>
      </div>
    );
  }

  return (
    <div className="fvRoot">
      <div className="fvBar">
        <div className="fvCrumb clip" title={absPathTitle}>
          {!external && <span className="fvSeg muted">{projectLabel}</span>}
          {segments.map((seg, idx) => (
            <span className="fvSeg" key={`${idx}-${seg}`}>
              {(!external || idx > 0) && <span className="fvSep">/</span>}
              <span className={idx === segments.length - 1 ? "fvLeaf" : "muted"}>
                {seg}
              </span>
            </span>
          ))}
        </div>
        <div className="fvActions">
          {hasPreviewToggle && (
            <div className="fvModeSwitch" role="group" aria-label="视图模式">
              <button
                type="button"
                className={viewMode === "preview" ? "active" : ""}
                aria-pressed={viewMode === "preview"}
                onClick={() => switchViewMode("preview")}
              >
                Preview
              </button>
              <button
                type="button"
                className={viewMode === "raw" ? "active" : ""}
                aria-pressed={viewMode === "raw"}
                onClick={() => switchViewMode("raw")}
              >
                Raw
              </button>
            </div>
          )}
          <div className="fvMoreWrap">
            <button
              className="fvIconBtn fvMore"
              title="更多操作"
              aria-label="更多操作"
              aria-expanded={menuOpen}
              onClick={() => setMenuOpen((v) => !v)}
            >
              <Icon name="more" />
            </button>
            {menuOpen && (
              <div className="fvMenu" role="menu">
                <button
                  role="menuitem"
                  disabled={!data?.content}
                  onClick={() => void copyContent()}
                >
                  <Icon name="copy" />
                  复制内容
                </button>
                <button role="menuitem" onClick={() => void copyPath()}>
                  <Icon name="copy" />
                  复制路径
                </button>
                <button
                  role="menuitem"
                  disabled={!data?.content}
                  onClick={openSearch}
                >
                  <Icon name="search" />
                  页内搜索
                </button>
                <button role="menuitem" onClick={() => void reveal()}>
                  <Icon name="external" />
                  在资源管理器中显示
                </button>
              </div>
            )}
          </div>
          <button
            className="fvIconBtn"
            title="刷新文件"
            aria-label="刷新文件"
            onClick={() => void loadFile()}
          >
            <Icon name="refresh" />
          </button>
          {!external && (
            <button
              className={treeOpen ? "fvIconBtn active" : "fvIconBtn"}
              title={treeOpen ? "隐藏文件树" : "显示文件树"}
              aria-label={treeOpen ? "隐藏文件树" : "显示文件树"}
              aria-pressed={treeOpen}
              onClick={() => setTreeOpen((v) => !v)}
            >
              <Icon name="list" />
            </button>
          )}
        </div>
      </div>

      {searchOpen && (
        <div className="fvSearchBar" role="search" aria-label="页内查找">
          <div className="fvSearchInputWrap">
            <input
              ref={searchInputRef}
              type="text"
              placeholder="查找…"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  closeSearch();
                } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  const next = e.shiftKey
                    ? viewerRef.current?.findPrev()
                    : viewerRef.current?.findNext();
                  if (next) setSearchStatus(next);
                }
              }}
            />
            <div className="fvSearchFlags">
              <button
                type="button"
                className={caseSensitive ? "fvSearchFlag active" : "fvSearchFlag"}
                title="区分大小写"
                aria-pressed={caseSensitive}
                onClick={() => setCaseSensitive((v) => !v)}
              >
                Aa
              </button>
              <button
                type="button"
                className={wholeWord ? "fvSearchFlag active" : "fvSearchFlag"}
                title="全字匹配"
                aria-pressed={wholeWord}
                onClick={() => setWholeWord((v) => !v)}
              >
                ab
              </button>
              <button
                type="button"
                className={regexp ? "fvSearchFlag active" : "fvSearchFlag"}
                title="正则表达式"
                aria-pressed={regexp}
                onClick={() => setRegexp((v) => !v)}
              >
                .*
              </button>
            </div>
          </div>
          <span className="fvSearchCount">
            {searchStatus.invalid
              ? "无效正则"
              : searchQuery
                ? searchStatus.count > 0
                  ? `${searchStatus.index || 1}/${searchStatus.count}`
                  : "无结果"
                : ""}
          </span>
          <button
            type="button"
            className="fvIconBtn fvFlip"
            title="上一个 (Shift+Enter)"
            aria-label="上一个"
            disabled={!searchStatus.count}
            onClick={() => {
              const prev = viewerRef.current?.findPrev();
              if (prev) setSearchStatus(prev);
            }}
          >
            <Icon name="down" />
          </button>
          <button
            type="button"
            className="fvIconBtn"
            title="下一个 (Enter)"
            aria-label="下一个"
            disabled={!searchStatus.count}
            onClick={() => {
              const next = viewerRef.current?.findNext();
              if (next) setSearchStatus(next);
            }}
          >
            <Icon name="down" />
          </button>
          <button
            type="button"
            className="fvIconBtn"
            title="关闭查找 (Esc)"
            aria-label="关闭查找"
            onClick={closeSearch}
          >
            <Icon name="x" />
          </button>
        </div>
      )}

      <div className={treeOpen ? "fvBody treeOpen" : "fvBody"}>
        <div className="fvViewer">
          {loading && !data && !imageData ? (
            <div className="fvState">正在读取文件…</div>
          ) : error ? (
            <div className="fvState error">
              <span>{error}</span>
              <button onClick={() => void loadFile()}>重试</button>
            </div>
          ) : isBitmap ? (
            imageData ? (
              renderImageStage(imageData)
            ) : (
              <div className="fvState">正在读取图片…</div>
            )
          ) : isSvg && viewMode === "preview" ? (
            imageData ? (
              renderImageStage(imageData)
            ) : (
              <div className="fvState">
                <span>无法预览 SVG 图片</span>
                <button onClick={() => void reveal()}>在资源管理器中显示</button>
              </div>
            )
          ) : data?.binary ? (
            <div className="fvState">
              <span>二进制文件，暂不支持文本预览（{formatBytes(data.size)}）</span>
              <button onClick={() => void reveal()}>在资源管理器中显示</button>
            </div>
          ) : data?.truncated ? (
            <div className="fvState">
              <span>
                文件过大（{formatBytes(data.size)}），已跳过预览（上限 2 MB）
              </span>
              <button onClick={() => void reveal()}>在资源管理器中显示</button>
            </div>
          ) : isMd && viewMode === "preview" ? (
            <MarkdownPreview
              content={data?.content ?? ""}
              projectId={projectId}
              filePath={path}
              onOpenFile={onOpenFile}
            />
          ) : (
            <CodeViewer
              ref={viewerRef}
              content={data?.content ?? ""}
              filePath={path}
              dark={dark}
              onRequestSearch={openSearch}
            />
          )}
        </div>

        <aside
          className="fvTree"
          aria-label="项目文件树"
          aria-hidden={!treeOpen}
        >
          <div className="fvTreeInner">
            <div className="fvTreeHead">
              <span className="clip">{projectLabel}</span>
              <button
                className={treeLoading ? "fvIconBtn pending" : "fvIconBtn"}
                title="刷新文件树"
                aria-label="刷新文件树"
                tabIndex={treeOpen ? 0 : -1}
                onClick={() => void refreshTree()}
              >
                <Icon name="refresh" />
              </button>
            </div>
            <div className="fvTreeList">{renderTree("", 0)}</div>
          </div>
        </aside>
      </div>

      {notice && (
        <div role="status" className="gToast">
          {notice}
        </div>
      )}
    </div>
  );
}
