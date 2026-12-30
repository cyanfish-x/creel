import {
  memo,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import { classifyLightboxKey } from "./ImageLightbox";
import { MessageActions } from "./MessageActions";
import { useOptionalTheme } from "./ThemeRoot";
import { useImagePanZoom } from "./useImagePanZoom";
import {
  defaultMermaidTheme,
  getCachedMermaid,
  renderMermaid,
  scopeMermaidSvgIds,
  type MermaidRenderFailure,
  type MermaidRenderSuccess,
  type MermaidThemeInput,
} from "./mermaid";
import styles from "./mermaid.module.css";

export function fitMermaidLightboxSize(
  naturalWidth: number,
  naturalHeight: number,
  viewportWidth: number,
  viewportHeight: number,
): { width: number; height: number } {
  if (naturalWidth <= 0 || naturalHeight <= 0) {
    return { width: 0, height: 0 };
  }
  const maxW = Math.max(240, Math.min(viewportWidth * 0.86, 1280));
  const maxH = Math.max(180, viewportHeight * 0.78);
  const fit = Math.min(maxW / naturalWidth, maxH / naturalHeight, 2);
  return {
    width: Math.max(1, Math.round((naturalWidth * fit) / 2) * 2),
    height: Math.max(1, Math.round((naturalHeight * fit) / 2) * 2),
  };
}

function MermaidLightbox({
  svg,
  naturalWidth,
  naturalHeight,
  theme,
  onClose,
}: {
  svg: string;
  naturalWidth: number;
  naturalHeight: number;
  theme: MermaidThemeInput;
  onClose: () => void;
}) {
  const s = useStrings();
  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLDivElement>(null);
  const [viewport, setViewport] = useState(() => ({
    width: typeof window !== "undefined" ? window.innerWidth : 1280,
    height: typeof window !== "undefined" ? window.innerHeight : 800,
  }));

  useEffect(() => {
    const onResize = () => {
      setViewport({ width: window.innerWidth, height: window.innerHeight });
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const baseSize = useMemo(
    () =>
      fitMermaidLightboxSize(
        naturalWidth,
        naturalHeight,
        viewport.width,
        viewport.height,
      ),
    [naturalWidth, naturalHeight, viewport.width, viewport.height],
  );

  const {
    scale,
    offset,
    dragging,
    reset,
    zoomIn,
    zoomOut,
    handlePointerDown,
    handlePointerMove,
    handlePointerEnd,
    handleDoubleClick,
  } = useImagePanZoom({ src: svg, stageRef });

  const targetWidth = Math.max(1, Math.round((baseSize.width * scale) / 2) * 2);
  const targetHeight = Math.max(
    1,
    Math.round((baseSize.height * scale) / 2) * 2,
  );

  useLayoutEffect(() => {
    const svgEl = canvasRef.current?.querySelector("svg");
    if (!svgEl) return;
    svgEl.style.width = `${targetWidth}px`;
    svgEl.style.height = `${targetHeight}px`;
    svgEl.style.maxWidth = "none";
    svgEl.style.maxHeight = "none";
  }, [svg, targetWidth, targetHeight]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const action = classifyLightboxKey(e, false);
      if (action === "close") onClose();
      else if (action === "reset") {
        e.preventDefault();
        reset();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, reset]);

  const dialog = (
    <div
      ref={stageRef}
      className={
        dragging
          ? `imgLightbox ${styles.mermaidLightboxStage} dragging`
          : `imgLightbox ${styles.mermaidLightboxStage}`
      }
      role="dialog"
      aria-label={s.markdown.mermaidZoom}
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={canvasRef}
        className={styles.mermaidLightboxCanvas}
        style={{
          transform: `translate(${Math.round(offset.x)}px, ${Math.round(offset.y)}px)`,
          background: theme.colors["--bg"],
          borderColor: theme.colors["--line"],
        }}
        onClick={(e) => e.stopPropagation()}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerEnd}
        onPointerCancel={handlePointerEnd}
        onDoubleClick={handleDoubleClick}
        dangerouslySetInnerHTML={{ __html: svg }}
      />
      <div className="imgLightboxBar" onClick={(e) => e.stopPropagation()}>
        <button
          type="button"
          title={s.lightbox.zoomOut}
          aria-label={s.lightbox.zoomOut}
          onClick={zoomOut}
        >
          −
        </button>
        <button
          type="button"
          className="imgLightboxPct"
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
          onClick={zoomIn}
        >
          +
        </button>
        <span className="imgLightboxSep" aria-hidden="true" />
        <button
          type="button"
          title={s.lightbox.close}
          aria-label={s.lightbox.closeLabel}
          onClick={onClose}
        >
          ×
        </button>
      </div>
    </div>
  );

  if (typeof document === "undefined") return null;
  const portalTarget = document.querySelector(".app") ?? document.body;
  return createPortal(dialog, portalTarget);
}

export const MermaidBlock = memo(function MermaidBlock({
  code,
}: {
  code: string;
}) {
  const s = useStrings();
  const themeCtx = useOptionalTheme();
  const rawId = useId();
  const containerRef = useRef<HTMLDivElement>(null);

  const theme = useMemo<MermaidThemeInput>(() => {
    if (!themeCtx) return defaultMermaidTheme("light");
    const fontFamily =
      themeCtx.fonts.family === "system"
        ? undefined
        : `"${themeCtx.fonts.family}", "Microsoft YaHei UI", sans-serif`;
    return {
      mode: themeCtx.mode,
      colors: themeCtx.colors,
      fontFamily,
    };
  }, [themeCtx]);

  const initialCached = getCachedMermaid(code, theme);
  const [rendered, setRendered] = useState<MermaidRenderSuccess | null>(
    initialCached,
  );
  const [failure, setFailure] = useState<MermaidRenderFailure | null>(null);
  const [loading, setLoading] = useState(false);
  const [view, setView] = useState<"diagram" | "source">("diagram");
  const [visible, setVisible] = useState(() => initialCached !== null);
  const [lightboxOpen, setLightboxOpen] = useState(false);

  useEffect(() => {
    if (visible) return;
    const el = containerRef.current;
    if (!el || typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          setVisible(true);
          observer.disconnect();
        }
      },
      { rootMargin: "320px 0px" },
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, [visible]);

  useEffect(() => {
    const cached = getCachedMermaid(code, theme);
    if (cached) {
      setRendered(cached);
      setFailure(null);
      setLoading(false);
      return;
    }
    if (!visible) return;

    let cancelled = false;
    setLoading(true);
    setFailure(null);

    void renderMermaid(code, theme).then((res) => {
      if (cancelled) return;
      setLoading(false);
      if (res.ok) {
        setRendered(res);
        setFailure(null);
      } else {
        setRendered(null);
        setFailure(res);
      }
    });

    return () => {
      cancelled = true;
    };
  }, [code, theme, visible]);

  const inlineSvg = useMemo(
    () => (rendered ? scopeMermaidSvgIds(rendered.svg, rawId) : null),
    [rendered, rawId],
  );

  const lightboxSvg = useMemo(
    () => (rendered ? scopeMermaidSvgIds(rendered.svg, `${rawId}-lb`) : null),
    [rendered, rawId],
  );

  const showDiagram = view === "diagram" && inlineSvg !== null;

  const failureText = failure
    ? failure.kind === "unsupported"
      ? s.markdown.mermaidUnsupported(failure.diagramType)
      : s.markdown.mermaidRenderFailed
    : null;

  return (
    <div ref={containerRef} className={`messageCode ${styles.mermaidBlock}`}>
      <div className="messageCodeHeader">
        <div className={styles.mermaidHeaderLeft}>
          <span>mermaid</span>
          <div className={styles.mermaidTabs} role="tablist" aria-label="mermaid">
            <button
              type="button"
              role="tab"
              aria-selected={showDiagram}
              className={showDiagram ? `${styles.mermaidTabBtn} ${styles.active}` : styles.mermaidTabBtn}
              disabled={!inlineSvg}
              onClick={() => setView("diagram")}
            >
              {s.markdown.mermaidDiagram}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={!showDiagram}
              className={!showDiagram ? `${styles.mermaidTabBtn} ${styles.active}` : styles.mermaidTabBtn}
              onClick={() => setView("source")}
            >
              {s.markdown.mermaidSource}
            </button>
          </div>
        </div>
        <div className={styles.mermaidHeaderRight}>
          {inlineSvg && (
            <button
              type="button"
              className={styles.mermaidIconBtn}
              title={s.markdown.mermaidZoom}
              aria-label={s.markdown.mermaidZoom}
              onClick={() => setLightboxOpen(true)}
            >
              <Icon name="maximize" />
            </button>
          )}
          <MessageActions text={code} label={s.markdown.copyCode} />
        </div>
      </div>

      {failureText && (
        <div className={styles.mermaidNotice} title={failure?.message || undefined}>
          <Icon name="alert" />
          <span>{failureText}</span>
        </div>
      )}

      {showDiagram ? (
        <div
          className={styles.mermaidCanvas}
          title={s.markdown.mermaidZoom}
          onClick={() => {
            const sel = window.getSelection?.()?.toString();
            if (!sel) setLightboxOpen(true);
          }}
          dangerouslySetInnerHTML={{ __html: inlineSvg }}
        />
      ) : (
        <>
          {loading && !failure && view === "diagram" && (
            <div className={styles.mermaidStatus}>{s.markdown.mermaidRendering}</div>
          )}
          <pre>
            <code>{code}</code>
          </pre>
        </>
      )}

      {lightboxOpen && lightboxSvg && rendered && (
        <MermaidLightbox
          svg={lightboxSvg}
          naturalWidth={rendered.width}
          naturalHeight={rendered.height}
          theme={theme}
          onClose={() => setLightboxOpen(false)}
        />
      )}
    </div>
  );
});
