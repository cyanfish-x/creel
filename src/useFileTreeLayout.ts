import { useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { isContextMenuEvent } from "./ContextMenu";
import { fileTreeLayout } from "./fileTreeLayout";
import { clampFileTreeWidth, FILE_TREE_MIN_WIDTH } from "./persistence";

export function useFileTreeLayout(path: string, active: boolean, external: boolean,
  treeWidth: number | null, onWidthChange?: (width: number | null) => void) {
  const isEmpty = !path;
  const [panelWidth, setPanelWidth] = useState<number | null>(null);
  const [emptyMinimum, setEmptyMinimum] = useState(180);
  const emptyButton = useRef<HTMLButtonElement>(null);
  const treeButton = useRef<HTMLButtonElement>(null);
  const treeRef = useRef<HTMLElement>(null);
  const [overlayOpen, setOverlayOpen] = useState(false);
  const [splitTree, setSplitTree] = useState(true);
  const [treeResizing, setTreeResizing] = useState(false);
  const minimum = isEmpty ? emptyMinimum : 320;
  const ready = panelWidth !== null;
  // 首次同步测量完成前避免误判为窄面板浮层导致目录树闪隐。
  const { overlay, width: visibleWidth } = ready
    ? fileTreeLayout(panelWidth, minimum, treeWidth)
    : { overlay: false, width: clampFileTreeWidth(treeWidth ?? 192) ?? FILE_TREE_MIN_WIDTH };
  const treeOpen = !external && (overlay ? overlayOpen : splitTree);

  useEffect(() => {
    if (ready) setOverlayOpen(false);
  }, [path, active, overlay, ready]);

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
  useLayoutEffect(() => {
    const body = bodyRef.current;
    if (!body) return;
    const button = emptyButton.current;
    function measure() {
      if (body && body.clientWidth) setPanelWidth(body.clientWidth);
      if (button?.offsetWidth && button.parentElement) {
        const style = getComputedStyle(button.parentElement);
        setEmptyMinimum(Math.ceil(button.offsetWidth + parseFloat(style.paddingLeft) + parseFloat(style.paddingRight)));
      }
    }
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(body);
    if (button) observer.observe(button);
    return () => observer.disconnect();
  }, [isEmpty]);

  const drag = useRef<{ id: number; x: number; start: number } | null>(null);
  function finishDrag(restoreWidth: boolean) {
    const state = drag.current;
    if (!state) return;
    drag.current = null;
    setTreeResizing(false);
    if (restoreWidth) {
      bodyRef.current?.style.setProperty("--fv-tree-w", `${state.start}px`);
    }
  }
  useEffect(() => {
    if (!active || overlay || !treeOpen) finishDrag(true);
  }, [active, overlay, treeOpen]);

  function updateDrag(e: ReactPointerEvent<HTMLDivElement>, commit: boolean) {
    const state = drag.current;
    if (!state || e.pointerId !== state.id || panelWidth === null) return;
    const next = fileTreeLayout(panelWidth, minimum, state.start + state.x - e.clientX).width;
    // 拖拽期间仅更新 CSS 变量，避免每帧触发 FileTab 子树重渲染。
    bodyRef.current?.style.setProperty("--fv-tree-w", `${next}px`);
    if (!commit) return;
    const changed = next !== state.start;
    finishDrag(!changed || !onWidthChange);
    if (changed) onWidthChange?.(next);
  }
  const grip = {
    onDoubleClick() {
      finishDrag(!onWidthChange);
      onWidthChange?.(null);
    },
    onPointerDown(e: ReactPointerEvent<HTMLDivElement>) {
      if (e.button !== 0 || drag.current || panelWidth === null) return;
      e.preventDefault();
      e.currentTarget.setPointerCapture(e.pointerId);
      drag.current = { id: e.pointerId, x: e.clientX, start: visibleWidth };
      setTreeResizing(true);
    },
    onPointerMove: (e: ReactPointerEvent<HTMLDivElement>) => updateDrag(e, false),
    onPointerUp: (e: ReactPointerEvent<HTMLDivElement>) => updateDrag(e, true),
    onPointerCancel: () => finishDrag(true),
    onLostPointerCapture: () => finishDrag(true),
  };
  function toggleTree() {
    if (overlay) setOverlayOpen(!overlayOpen);
    else setSplitTree(!splitTree);
  }
  return { bodyRef, emptyButton, treeButton, treeRef, overlay, treeOpen, toggleTree,
    closeOverlay: () => setOverlayOpen(false), visibleWidth, treeResizing, grip };
}
