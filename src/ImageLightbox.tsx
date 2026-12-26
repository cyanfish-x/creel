import { useEffect, useRef } from "react";
import { useStrings } from "./i18n";
import { useImagePanZoom } from "./useImagePanZoom";

type Props = {
  src: string;
  alt?: string;
  menuOpen?: boolean;
  onClose: () => void;
  onContextMenu?: (e: React.MouseEvent<HTMLImageElement>) => void;
};

export function classifyLightboxKey(
  e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "defaultPrevented">,
  menuOpen: boolean,
): "close" | "reset" | null {
  if (e.defaultPrevented || menuOpen) return null;
  if (e.key === "Escape") return "close";
  if (e.key === "0" && (e.ctrlKey || e.metaKey)) return "reset";
  return null;
}

export function ImageLightbox({
  src,
  alt,
  menuOpen = false,
  onClose,
  onContextMenu,
}: Props) {
  const s = useStrings();
  const displayAlt = alt ?? s.lightbox.label;
  const stageRef = useRef<HTMLDivElement>(null);
  const {
    scale,
    dragging,
    reset,
    zoomIn,
    zoomOut,
    transform,
    handlePointerDown,
    handlePointerMove,
    handlePointerEnd,
    handleDoubleClick,
  } = useImagePanZoom({ src, stageRef });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const action = classifyLightboxKey(e, menuOpen);
      if (action === "close") onClose();
      else if (action === "reset") {
        e.preventDefault();
        reset();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [menuOpen, onClose, reset]);

  return (
    <div
      ref={stageRef}
      className={dragging ? "imgLightbox dragging" : "imgLightbox"}
      role="dialog"
      aria-label={s.lightbox.label}
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <img
        src={src}
        alt={displayAlt}
        draggable={false}
        style={{ transform }}
        onClick={(e) => e.stopPropagation()}
        onContextMenu={onContextMenu}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerEnd}
        onPointerCancel={handlePointerEnd}
        onDoubleClick={handleDoubleClick}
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
}
