import {
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
} from "react";

export const MIN_IMAGE_SCALE = 0.25;
export const MAX_IMAGE_SCALE = 8;
export const IMAGE_ZOOM_STEP = 1.25;

export type ImageOffset = { x: number; y: number };
export type ImagePanZoomState = { scale: number; offset: ImageOffset };

const INITIAL_OFFSET: ImageOffset = { x: 0, y: 0 };

export function clampImageScale(scale: number): number {
  return Math.min(MAX_IMAGE_SCALE, Math.max(MIN_IMAGE_SCALE, scale));
}

export function computeZoomState(
  curScale: number,
  curOffset: ImageOffset,
  nextRawScale: number,
  anchorX = 0,
  anchorY = 0,
): ImagePanZoomState {
  const nextScale = clampImageScale(nextRawScale);
  if (nextScale === curScale) {
    return { scale: curScale, offset: curOffset };
  }
  const ratio = nextScale / curScale;
  return {
    scale: nextScale,
    offset: {
      x: anchorX - (anchorX - curOffset.x) * ratio,
      y: anchorY - (anchorY - curOffset.y) * ratio,
    },
  };
}

export function computeDoubleClickZoomState(
  curScale: number,
  curOffset: ImageOffset,
  anchorX: number,
  anchorY: number,
): ImagePanZoomState {
  if (Math.abs(curScale - 1) > 0.05) {
    return { scale: 1, offset: { ...INITIAL_OFFSET } };
  }
  return computeZoomState(curScale, curOffset, 2, anchorX, anchorY);
}

type UseImagePanZoomOptions = {
  src: string;
  stageRef: RefObject<HTMLElement | null>;
  active?: boolean;
};

export function useImagePanZoom({
  src,
  stageRef,
  active = true,
}: UseImagePanZoomOptions) {
  const [scale, setScale] = useState(1);
  const [offset, setOffset] = useState<ImageOffset>(INITIAL_OFFSET);
  const [dragging, setDragging] = useState(false);

  const dragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    origX: number;
    origY: number;
    moved: boolean;
  } | null>(null);

  const stateRef = useRef<ImagePanZoomState>({ scale, offset });
  stateRef.current = { scale, offset };

  function reset() {
    setScale(1);
    setOffset(INITIAL_OFFSET);
  }

  function zoomBy(factor: number) {
    const { scale: curScale, offset: curOffset } = stateRef.current;
    const next = computeZoomState(curScale, curOffset, curScale * factor);
    if (next.scale === curScale) return;
    setScale(next.scale);
    setOffset(next.offset);
  }

  useEffect(() => {
    reset();
  }, [src]);

  useEffect(() => {
    if (!active) return;
    const el = stageRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const rect = el.getBoundingClientRect();
      const mx = e.clientX - (rect.left + rect.width / 2);
      const my = e.clientY - (rect.top + rect.height / 2);

      const { scale: curScale, offset: curOffset } = stateRef.current;
      const factor = Math.exp(-e.deltaY * 0.0018);
      const next = computeZoomState(curScale, curOffset, curScale * factor, mx, my);
      if (next.scale === curScale) return;
      setScale(next.scale);
      setOffset(next.offset);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [stageRef, active]);

  function handlePointerDown(e: ReactPointerEvent<HTMLElement>) {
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

  function handlePointerMove(e: ReactPointerEvent<HTMLElement>) {
    const d = dragRef.current;
    if (!d || d.pointerId !== e.pointerId) return;
    const dx = e.clientX - d.startX;
    const dy = e.clientY - d.startY;
    if (Math.abs(dx) > 2 || Math.abs(dy) > 2) d.moved = true;
    setOffset({ x: d.origX + dx, y: d.origY + dy });
  }

  function handlePointerEnd(e: ReactPointerEvent<HTMLElement>) {
    const d = dragRef.current;
    if (!d || d.pointerId !== e.pointerId) return;
    dragRef.current = null;
    setDragging(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  }

  function handleDoubleClick(e: ReactMouseEvent<HTMLElement>) {
    e.stopPropagation();
    const el = stageRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const mx = e.clientX - (rect.left + rect.width / 2);
    const my = e.clientY - (rect.top + rect.height / 2);
    const { scale: curScale, offset: curOffset } = stateRef.current;
    const next = computeDoubleClickZoomState(curScale, curOffset, mx, my);
    setScale(next.scale);
    setOffset(next.offset);
  }

  return {
    scale,
    offset,
    dragging,
    reset,
    zoomBy,
    zoomIn: () => zoomBy(IMAGE_ZOOM_STEP),
    zoomOut: () => zoomBy(1 / IMAGE_ZOOM_STEP),
    transform: `translate3d(${offset.x}px, ${offset.y}px, 0) scale(${scale})`,
    canZoomIn: scale < MAX_IMAGE_SCALE - 0.001,
    canZoomOut: scale > MIN_IMAGE_SCALE + 0.001,
    handlePointerDown,
    handlePointerMove,
    handlePointerEnd,
    handleDoubleClick,
  };
}
