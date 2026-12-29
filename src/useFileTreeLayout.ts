import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { isContextMenuEvent } from "./ContextMenu";
import { fileTreeLayout } from "./fileTreeLayout";

export function useFileTreeLayout(path: string, active: boolean, external: boolean,
  treeWidth: number | null, onWidthChange?: (width: number) => void) {
  const isEmpty = !path;
  const [panelWidth, setPanelWidth] = useState(0);
  const [emptyMinimum, setEmptyMinimum] = useState(180);
  const emptyButton = useRef<HTMLButtonElement>(null);
  const treeButton = useRef<HTMLButtonElement>(null);
  const treeRef = useRef<HTMLElement>(null);
  const [overlayOpen, setOverlayOpen] = useState(false);
  const [splitTree, setSplitTree] = useState(true);
  const [draft, setDraft] = useState<number | null>(null);
  const minimum = isEmpty ? emptyMinimum : 320;
  const { overlay, width: visibleWidth } = fileTreeLayout(panelWidth, minimum, draft ?? treeWidth);
  const treeOpen = !external && (overlay ? overlayOpen : splitTree);

  useEffect(() => {
    setOverlayOpen(false);
  }, [path, active, overlay]);

  useEffect(() => {
    if (!overlayOpen || !active) return;
    function outside(e: PointerEvent) {
      const el = e.target;
      if (!(el instanceof Element) || treeRef.current?.contains(el) ||
          treeButton.current?.contains(el) || isContextMenuEvent(e)) return;
      setOverlayOpen(false);
    }
    function escape(e: KeyboardEvent) {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      e.preventDefault();
      e.stopPropagation();
      setOverlayOpen(false);
      treeButton.current?.focus();
    }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", escape);
    };
  }, [overlayOpen, active]);

  const bodyRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const body = bodyRef.current;
    if (!body) return;
    const button = emptyButton.current;
    const observer = new ResizeObserver(() => {
      if (body.clientWidth) setPanelWidth(body.clientWidth);
      if (button?.offsetWidth && button.parentElement) {
        const style = getComputedStyle(button.parentElement);
        setEmptyMinimum(Math.ceil(button.offsetWidth + parseFloat(style.paddingLeft) + parseFloat(style.paddingRight)));
      }
    });
    observer.observe(body);
    if (button) observer.observe(button);
    return () => observer.disconnect();
  }, [isEmpty]);

  const drag = useRef<{ id: number; x: number; start: number } | null>(null);
  function cancelDrag() {
    drag.current = null;
    setDraft(null);
  }
  useEffect(() => {
    if (!active || overlay || !treeOpen) cancelDrag();
  }, [active, overlay, treeOpen]);

  function updateDrag(e: ReactPointerEvent<HTMLDivElement>, commit: boolean) {
    const start = drag.current;
    if (!start || e.pointerId !== start.id) return;
    const next = fileTreeLayout(panelWidth, minimum, start.start + start.x - e.clientX).width;
    if (!commit) return setDraft(next);
    cancelDrag();
    if (next !== start.start) onWidthChange?.(next);
  }
  const grip = {
    onPointerDown(e: ReactPointerEvent<HTMLDivElement>) {
      if (e.button !== 0 || drag.current) return;
      e.preventDefault();
      e.currentTarget.setPointerCapture(e.pointerId);
      drag.current = { id: e.pointerId, x: e.clientX, start: visibleWidth };
      setDraft(visibleWidth);
    },
    onPointerMove: (e: ReactPointerEvent<HTMLDivElement>) => updateDrag(e, false),
    onPointerUp: (e: ReactPointerEvent<HTMLDivElement>) => updateDrag(e, true),
    onPointerCancel: cancelDrag,
    onLostPointerCapture: cancelDrag,
  };
  function toggleTree() {
    if (overlay) setOverlayOpen(!overlayOpen);
    else setSplitTree(!splitTree);
  }
  return { bodyRef, emptyButton, treeButton, treeRef, overlay, treeOpen, toggleTree,
    closeOverlay: () => setOverlayOpen(false), visibleWidth, treeResizing: draft !== null, grip };
}
