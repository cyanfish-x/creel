import { dockCx, dockStyles } from "./dockStyles";
import { FileTree } from "./FileTree";
import { useFileTreeLayout } from "./useFileTreeLayout";
import { useEffect, useRef, useState } from "react";
import { formatError } from "./errors";
import { useStrings } from "./i18n";
import { Icon } from "./Icon";
import {
  CodeViewer,
  type CodeViewerHandle,
  type SearchStatus,
} from "./CodeViewer";
import {
  baseName,
  formatBytes,
  isImageFile,
  isMarkdownFile,
  isSvgFile,
  pathSegments,
  readFile,
  readImage,
  revealFile,
  type ReadFileResult,
  type ReadImageResult,
} from "./fs";
import { MarkdownPreview } from "./MarkdownPreview";
import { useImagePanZoom } from "./useImagePanZoom";

import type { FileJumpTarget } from "./dock";

type FileImageStageProps = {
  active: boolean;
  img: ReadImageResult;
  alt: string;
  imageDim: { width: number; height: number } | null;
  onImageLoad: (width: number, height: number) => void;
};

function FileImageStage({
  active,
  img,
  alt,
  imageDim,
  onImageLoad,
}: FileImageStageProps) {
  const s = useStrings();
  const stageRef = useRef<HTMLDivElement>(null);
  const {
    scale,
    dragging,
    reset,
    zoomIn,
    zoomOut,
    transform,
    canZoomIn,
    canZoomOut,
    handlePointerDown,
    handlePointerMove,
    handlePointerEnd,
    handleDoubleClick,
  } = useImagePanZoom({
    src: img.dataUrl ?? "",
    stageRef,
    active,
  });

  useEffect(() => {
    if (!active) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "0" && (e.ctrlKey || e.metaKey)) {
        const target = e.target as Element | null;
        if (target?.closest("dialog, input, textarea, [contenteditable='true']")) {
          return;
        }
        e.preventDefault();
        reset();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, reset]);

  return (
    <div className={dockCx("fvImageStage")}>
      <div
        ref={stageRef}
        className={dockCx(dragging ? "fvImageViewport dragging" : "fvImageViewport")}
      >
        <img
          src={img.dataUrl ?? undefined}
          alt={alt}
          draggable={false}
          style={{ transform }}
          onLoad={(e) => {
            const el = e.currentTarget;
            if (el.naturalWidth > 0 && el.naturalHeight > 0) {
              onImageLoad(el.naturalWidth, el.naturalHeight);
            }
          }}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerEnd}
          onPointerCancel={handlePointerEnd}
          onDoubleClick={handleDoubleClick}
        />
      </div>
      <div className={dockCx("fvImageFooter")}>
        <div className={dockCx("fvImageMeta")}>
          {imageDim && (
            <span>
              {imageDim.width} × {imageDim.height}
            </span>
          )}
          <span>{formatBytes(img.size)}</span>
          <span>{img.mime}</span>
        </div>
        <div className={dockCx("fvImageZoomBar")} role="group" aria-label={s.lightbox.label}>
          <button
            type="button"
            title={s.lightbox.zoomOut}
            aria-label={s.lightbox.zoomOut}
            disabled={!canZoomOut}
            onClick={zoomOut}
          >
            −
          </button>
          <button
            type="button"
            className={dockCx("fvImageZoomPct")}
            title={s.lightbox.reset}
            aria-label={s.lightbox.reset}
            onClick={reset}
          >
            {Math.round(scale * 100)}%
          </button>
          <button
            type="button"
            title={s.lightbox.zoomIn}
            aria-label={s.lightbox.zoomIn}
            disabled={!canZoomIn}
            onClick={zoomIn}
          >
            +
          </button>
        </div>
      </div>
    </div>
  );
}

type Props = {
  active: boolean;
  projectId: number;
  projectLabel: string;
  path: string;
  external?: boolean;
  displayName?: string;
  jumpTo?: FileJumpTarget;
  dark: boolean;
  recentFiles?: string[];
  treeWidth?: number | null;
  onTreeWidthChange?: (width: number | null) => void;
  onRequestOpenFileSearch?: () => void;
  onOpenFile: (relPath: string, line?: number) => void;
};

export function FileTab({
  active,
  projectId,
  projectLabel,
  path,
  external = false,
  displayName,
  jumpTo,
  dark,
  recentFiles = [],
  treeWidth = null,
  onTreeWidthChange,
  onRequestOpenFileSearch,
  onOpenFile,
}: Props) {
  const s = useStrings();
  const isEmpty = !path;
  const isMd = !isEmpty && isMarkdownFile(path);
  const isSvg = !isEmpty && isSvgFile(path);
  const isBitmap = !isEmpty && isImageFile(path);
  const hasPreviewToggle = isMd || isSvg;

  const [data, setData] = useState<ReadFileResult | null>(null);
  const [imageData, setImageData] = useState<ReadImageResult | null>(null);
  const [imageDim, setImageDim] = useState<{ width: number; height: number } | null>(null);
  const [viewMode, setViewMode] = useState<"preview" | "raw">(
    hasPreviewToggle ? "preview" : "raw",
  );
  const [loading, setLoading] = useState(!isEmpty);
  const [error, setError] = useState("");
  const [menuOpen, setMenuOpen] = useState(false);
  const layout = useFileTreeLayout(path, active, external, treeWidth, onTreeWidthChange);
  const { treeOpen, treeButton, overlay, bodyRef, emptyButton, visibleWidth, treeResizing } = layout;
  const [notice, setNotice] = useState("");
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
    if (!path) {
      setData(null);
      setImageData(null);
      setError("");
      setLoading(false);
      return;
    }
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
        setError(formatError(e, s.errors));
      }
    } finally {
      if (seqRef.current === id) setLoading(false);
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
    if (!notice) return;
    const t = setTimeout(() => setNotice(""), 2400);
    return () => clearTimeout(t);
  }, [notice]);

  useEffect(() => {
    if (!menuOpen) return;
    function onPointerDown(e: PointerEvent) {
      if (!(e.target as Element).closest(`.${dockStyles.fvMenu},.${dockStyles.fvMoreWrap},.fvMore`)) {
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

  async function copyContent() {
    setMenuOpen(false);
    if (!data?.content) return;
    try {
      await navigator.clipboard.writeText(data.content);
      setNotice(s.fileTab.copiedContent);
    } catch {
      setNotice(s.common.copyFailed);
    }
  }

  async function copyPath() {
    setMenuOpen(false);
    const target = data?.absPath || imageData?.absPath || path;
    try {
      await navigator.clipboard.writeText(target);
      setNotice(s.fileTab.copiedPath);
    } catch {
      setNotice(s.common.copyFailed);
    }
  }

  async function reveal(file = path, outside = external) {
    setMenuOpen(false);
    try {
      await revealFile(projectId, file, outside);
    } catch (e) {
      setNotice(formatError(e, s.errors));
    }
  }

  const segments = isEmpty ? [] : pathSegments(path);
  const absPathTitle = isEmpty ? projectLabel : (data?.absPath || imageData?.absPath || path);
  const visibleRecent = recentFiles.slice(0, 6);

  function renderImageStage(img: ReadImageResult) {
    if (img.truncated || !img.dataUrl) {
      return (
        <div className={dockCx("fvState")}>
          <span>
            {s.fileTab.imageTooLarge(formatBytes(img.size))}
          </span>
          <button onClick={() => void reveal()}>
            {s.fileTab.revealInExplorer}
          </button>
        </div>
      );
    }
    return (
      <FileImageStage
        key={path}
        active={active}
        img={img}
        alt={displayName || segments.at(-1) || path}
        imageDim={imageDim}
        onImageLoad={(width, height) => setImageDim({ width, height })}
      />
    );
  }

  return (
    <div className={dockCx("fvRoot")}>
        <div className={dockCx("fvBar")}>
          <div className={dockCx("fvCrumb clip")} title={absPathTitle}>
            {!external && <span className={dockCx("fvSeg muted")}>{projectLabel}</span>}
            {isEmpty ? (
              <span className={dockCx("fvSeg")}>
                <span className={dockCx("fvSep")}>/</span>
                <span className={dockCx("fvLeaf")}>{s.openFile.label}</span>
              </span>
            ) : (
              segments.map((seg, idx) => (
                <span className={dockCx("fvSeg")} key={`${idx}-${seg}`}>
                  {(!external || idx > 0) && <span className={dockCx("fvSep")}>/</span>}
                  <span className={dockCx(idx === segments.length - 1 ? "fvLeaf" : "muted")}>
                    {idx === segments.length - 1 && displayName ? displayName : seg}
                  </span>
                </span>
              ))
            )}
          </div>
          <div className={dockCx("fvActions")}>
            {!isEmpty && hasPreviewToggle && (
              <div className={dockCx("fvModeSwitch")} role="group" aria-label={s.fileTab.viewMode}>
                <button
                  type="button"
                  className={dockCx(viewMode === "preview" ? "active" : "")}
                  aria-pressed={viewMode === "preview"}
                  onClick={() => switchViewMode("preview")}
                >
                  Preview
                </button>
                <button
                  type="button"
                  className={dockCx(viewMode === "raw" ? "active" : "")}
                  aria-pressed={viewMode === "raw"}
                  onClick={() => switchViewMode("raw")}
                >
                  Raw
                </button>
              </div>
            )}
            {!isEmpty && (
              <div className={dockCx("fvMoreWrap")}>
                <button
                  className={dockCx("fvIconBtn fvMore")}
                  title={s.fileTab.moreActions}
                  aria-label={s.fileTab.moreActions}
                  aria-expanded={menuOpen}
                  onClick={() => setMenuOpen((v) => !v)}
                >
                  <Icon name="more" />
                </button>
                {menuOpen && (
                  <div className={dockCx("fvMenu")} role="menu">
                    <button
                      role="menuitem"
                      disabled={!data?.content}
                      onClick={() => void copyContent()}
                    >
                      <Icon name="copy" />
                      {s.fileTab.copyContent}
                    </button>
                    <button role="menuitem" onClick={() => void copyPath()}>
                      <Icon name="copy" />
                      {s.fileTab.copyPath}
                    </button>
                    <button
                      role="menuitem"
                      disabled={!data?.content}
                      onClick={openSearch}
                    >
                      <Icon name="search" />
                      {s.fileTab.findInFile}
                    </button>
                    <button role="menuitem" onClick={() => void reveal()}>
                      <Icon name="external" />
                      {s.fileTab.revealInExplorer}
                    </button>
                  </div>
                )}
              </div>
            )}
            {!isEmpty && (
              <button
                className={dockCx("fvIconBtn")}
                title={s.fileTab.refreshFile}
                aria-label={s.fileTab.refreshFile}
                onClick={() => void loadFile()}
              >
                <Icon name="refresh" />
              </button>
            )}
            {!external && (
              <button
                ref={treeButton}
                className={dockCx(treeOpen ? "fvIconBtn fvTreeToggle active" : "fvIconBtn fvTreeToggle")}
                title={treeOpen ? s.fileTab.hideTree : s.fileTab.showTree}
                aria-label={treeOpen ? s.fileTab.hideTree : s.fileTab.showTree}
                aria-pressed={treeOpen}
                onClick={() => {
                  if (overlay && !treeOpen) closeSearch();
                  layout.toggleTree();
                }}
              >
                <Icon name="list" />
              </button>
            )}
          </div>
        </div>
      {searchOpen && (
        <div className={dockCx("fvSearchBar")} role="search" aria-label={s.fileTab.searchAria}>
          <div className={dockCx("fvSearchInputWrap")}>
            <input
              ref={searchInputRef}
              type="text"
              placeholder={s.fileTab.findPlaceholder}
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
            <div className={dockCx("fvSearchFlags")}>
              <button
                type="button"
                className={dockCx(caseSensitive ? "fvSearchFlag active" : "fvSearchFlag")}
                title={s.fileTab.caseSensitive}
                aria-pressed={caseSensitive}
                onClick={() => setCaseSensitive((v) => !v)}
              >
                Aa
              </button>
              <button
                type="button"
                className={dockCx(wholeWord ? "fvSearchFlag active" : "fvSearchFlag")}
                title={s.fileTab.wholeWord}
                aria-pressed={wholeWord}
                onClick={() => setWholeWord((v) => !v)}
              >
                ab
              </button>
              <button
                type="button"
                className={dockCx(regexp ? "fvSearchFlag active" : "fvSearchFlag")}
                title={s.fileTab.regex}
                aria-pressed={regexp}
                onClick={() => setRegexp((v) => !v)}
              >
                .*
              </button>
            </div>
          </div>
          <span className={dockCx("fvSearchCount")}>
            {searchStatus.invalid
              ? s.fileTab.invalidRegex
              : searchQuery
                ? searchStatus.count > 0
                  ? `${searchStatus.index || 1}/${searchStatus.count}`
                  : s.fileTab.noResults
                : ""}
          </span>
          <button
            type="button"
            className={dockCx("fvIconBtn fvFlip")}
            title={s.fileTab.prevMatch}
            aria-label={s.fileTab.prevAria}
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
            className={dockCx("fvIconBtn")}
            title={s.fileTab.nextMatch}
            aria-label={s.fileTab.nextAria}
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
            className={dockCx("fvIconBtn")}
            title={s.fileTab.closeFind}
            aria-label={s.fileTab.closeFindAria}
            onClick={closeSearch}
          >
            <Icon name="x" />
          </button>
        </div>
      )}

      <div
        ref={bodyRef}
        className={dockCx(`fvBody${overlay ? " treeOverlay" : ""}${treeOpen ? " treeOpen" : ""}${treeResizing ? " treeResizing" : ""}`)}
        style={{ "--fv-tree-w": `${visibleWidth}px` } as React.CSSProperties}
      >
        <div className={dockCx("fvViewer")}>
          {isEmpty ? (
            <div className={dockCx("fvEmptyState")}>
              <button
                type="button"
                ref={emptyButton}
                className={dockCx("fvEmptyOpenBtn")}
                onClick={() => onRequestOpenFileSearch?.()}
              >
                <span>{s.fileTab.openFileAction}</span>
                <kbd>Ctrl+P</kbd>
              </button>
              {visibleRecent.length > 0 && (
                <div className={dockCx("fvRecent")}>
                  <div className={dockCx("fvRecentTitle")}>{s.fileTab.recentFilesTitle}</div>
                  <div className={dockCx("fvRecentList")}>
                    {visibleRecent.map((relPath) => {
                      const name = baseName(relPath);
                      const dir = relPath.includes("/")
                        ? relPath.slice(0, relPath.lastIndexOf("/"))
                        : "";
                      return (
                        <button
                          key={relPath}
                          type="button"
                          className={dockCx("fvRecentItem")}
                          title={relPath}
                          onClick={() => onOpenFile(relPath)}
                        >
                          <Icon name="file" />
                          <span className={dockCx("fvRecentName clip")}>{name}</span>
                          {dir && <span className={dockCx("fvRecentDir clip")}>{dir}</span>}
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}
            </div>
          ) : loading && !data && !imageData ? (
            <div className={dockCx("fvState")}>{s.fileTab.loadingFile}</div>
          ) : error ? (
            <div className={dockCx("fvState error")}>
              <span>{error}</span>
              <button onClick={() => void loadFile()}>{s.fileTab.retry}</button>
            </div>
          ) : isBitmap ? (
            imageData ? (
              renderImageStage(imageData)
            ) : (
              <div className={dockCx("fvState")}>{s.fileTab.loadingImage}</div>
            )
          ) : isSvg && viewMode === "preview" ? (
            imageData ? (
              renderImageStage(imageData)
            ) : (
              <div className={dockCx("fvState")}>
                <span>{s.fileTab.svgError}</span>
                <button onClick={() => void reveal()}>
                  {s.fileTab.revealInExplorer}
                </button>
              </div>
            )
          ) : data?.binary ? (
            <div className={dockCx("fvState")}>
              <span>{s.fileTab.binaryFile(formatBytes(data.size))}</span>
              <button onClick={() => void reveal()}>
                {s.fileTab.revealInExplorer}
              </button>
            </div>
          ) : data?.truncated ? (
            <div className={dockCx("fvState")}>
              <span>{s.fileTab.fileTooLarge(formatBytes(data.size))}</span>
              <button onClick={() => void reveal()}>
                {s.fileTab.revealInExplorer}
              </button>
            </div>
          ) : isMd && viewMode === "preview" ? (
            <MarkdownPreview
              content={data?.content ?? ""}
              projectId={projectId}
              filePath={path}
              external={external}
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

        <FileTree projectId={projectId} projectLabel={projectLabel} path={path} layout={layout}
          onOpenFile={onOpenFile} setNotice={setNotice} reveal={reveal} />
      </div>

      {notice && (
        <div role="status" className="gToast">
          {notice}
        </div>
      )}
    </div>
  );
}
