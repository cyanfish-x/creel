import { useEffect, useRef, useState } from "react";
import { useStrings } from "./i18n";

type Props = {
  src: string;
  alt?: string;
  onClose: () => void;
};

const MIN_SCALE = 0.25;
const MAX_SCALE = 8;

function clampScale(s: number) {
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, s));
}

export function ImageLightbox({ src, alt, onClose }: Props) {
  const s = useStrings();
  const displayAlt = alt ?? s.lightbox.label;
  const stageRef = useRef<HTMLDivElement>(null);
  const [scale, setScale] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [dragging, setDragging] = useState(false);

  const dragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    origX: number;
    origY: number;
    moved: boolean;
  } | null>(null);
  const stateRef = useRef({ scale, offset });
  stateRef.current = { scale, offset };

  useEffect(() => {
    setScale(1);
    setOffset({ x: 0, y: 0 });
  }, [src]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
      else if (e.key === "0" && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        reset();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const rect = el.getBoundingClientRect();
      const cx = rect.left + rect.width / 2;
      const cy = rect.top + rect.height / 2;
      const mx = e.clientX - cx;
      const my = e.clientY - cy;

      const { scale: curScale, offset: curOffset } = stateRef.current;
      const factor = Math.exp(-e.deltaY * 0.0018);
      const nextScale = clampScale(curScale * factor);
      if (nextScale === curScale) return;
      const ratio = nextScale / curScale;
      setScale(nextScale);
      setOffset({
        x: mx - (mx - curOffset.x) * ratio,
        y: my - (my - curOffset.y) * ratio,
      });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  function reset() {
    setScale(1);
    setOffset({ x: 0, y: 0 });
  }

  function zoomBy(factor: number) {
    const { scale: curScale, offset: curOffset } = stateRef.current;
    const nextScale = clampScale(curScale * factor);
    const ratio = nextScale / curScale;
    setScale(nextScale);
    setOffset({ x: curOffset.x * ratio, y: curOffset.y * ratio });
  }

  function handlePointerDown(e: React.PointerEvent<HTMLImageElement>) {
    if (e.button !== 0) return;
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    dragRef.current = {
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      origX: stateRef.current.offset.x,
      origY: stateRef.current.offset.y,
      moved: false,
    };
    setDragging(true);
  }

  function handlePointerMove(e: React.PointerEvent<HTMLImageElement>) {
    const d = dragRef.current;
    if (!d || d.pointerId !== e.pointerId) return;
    const dx = e.clientX - d.startX;
    const dy = e.clientY - d.startY;
    if (Math.abs(dx) > 2 || Math.abs(dy) > 2) d.moved = true;
    setOffset({ x: d.origX + dx, y: d.origY + dy });
  }

  function handlePointerEnd(e: React.PointerEvent<HTMLImageElement>) {
    const d = dragRef.current;
    if (!d || d.pointerId !== e.pointerId) return;
    dragRef.current = null;
    setDragging(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  }

  function handleDoubleClick(e: React.MouseEvent<HTMLImageElement>) {
    e.stopPropagation();
    if (Math.abs(scale - 1) > 0.05) {
      reset();
      return;
    }
    const el = stageRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const mx = e.clientX - (rect.left + rect.width / 2);
    const my = e.clientY - (rect.top + rect.height / 2);
    const nextScale = 2;
    const ratio = nextScale / scale;
    setScale(nextScale);
    setOffset({
      x: mx - (mx - offset.x) * ratio,
      y: my - (my - offset.y) * ratio,
    });
  }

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
        style={{
          transform: `translate3d(${offset.x}px, ${offset.y}px, 0) scale(${scale})`,
        }}
        onClick={(e) => e.stopPropagation()}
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
          onClick={() => zoomBy(1 / 1.25)}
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
          onClick={() => zoomBy(1.25)}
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
