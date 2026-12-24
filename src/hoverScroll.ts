export type ScrollOverflow = {
  overflowX: string;
  overflowY: string;
};

export type ScrollableLike = {
  clientWidth: number;
  clientHeight: number;
  scrollWidth: number;
  scrollHeight: number;
  parentElement: ScrollableLike | null;
};

const SCROLL_OVERFLOW = new Set(["auto", "scroll", "overlay"]);

export function isScrollableElement(
  el: ScrollableLike,
  style: ScrollOverflow,
): boolean {
  const canY =
    SCROLL_OVERFLOW.has(style.overflowY) && el.scrollHeight > el.clientHeight + 1;
  const canX =
    SCROLL_OVERFLOW.has(style.overflowX) && el.scrollWidth > el.clientWidth + 1;
  return canY || canX;
}

export function findScrollableAncestor<T extends ScrollableLike>(
  start: T | null,
  getStyle: (el: T) => ScrollOverflow,
): T | null {
  let cur: T | null = start;
  while (cur) {
    if (isScrollableElement(cur, getStyle(cur))) return cur;
    cur = cur.parentElement as T | null;
  }
  return null;
}

const HOVER_ATTR = "data-scroll-hover";
const ACTIVE_ATTR = "data-scroll-active";
const ACTIVE_HIDE_MS = 800;

/**
 * 全局滚动条按需显示：仅在当前 hover 的最近可滚动容器（或正在滚动的容器）显示滑块，
 * 避免浮层与主视图或嵌套容器出现多条滚动条叠加。
 */
export function installHoverScroll(doc: Document = document): () => void {
  const win = doc.defaultView ?? window;
  let hovered: HTMLElement | null = null;
  let raf = 0;
  let pendingTarget: EventTarget | null = null;
  const activeTimers = new Map<HTMLElement, ReturnType<typeof setTimeout>>();

  const setHovered = (next: HTMLElement | null) => {
    if (hovered === next) return;
    if (hovered) hovered.removeAttribute(HOVER_ATTR);
    hovered = next;
    if (hovered) hovered.setAttribute(HOVER_ATTR, "1");
  };

  const getStyle = (el: HTMLElement): ScrollOverflow => {
    const cs = win.getComputedStyle(el);
    return { overflowX: cs.overflowX, overflowY: cs.overflowY };
  };

  const updateFromTarget = (target: EventTarget | null) => {
    const start =
      target instanceof HTMLElement
        ? target
        : target instanceof Node
          ? target.parentElement
          : null;
    if (!start) {
      setHovered(null);
      return;
    }
    setHovered(findScrollableAncestor(start, getStyle));
  };

  // 不短路相同 target：容器在流式输出/展开折叠区后可能原地从“不溢出”变为“溢出”。
  const scheduleUpdate = (e: Event) => {
    pendingTarget = e.target;
    if (raf) return;
    raf = win.requestAnimationFrame(() => {
      raf = 0;
      updateFromTarget(pendingTarget);
    });
  };

  const clearHover = () => {
    pendingTarget = null;
    if (raf) {
      win.cancelAnimationFrame(raf);
      raf = 0;
    }
    setHovered(null);
  };

  const onScroll = (e: Event) => {
    const el = e.target;
    if (!(el instanceof HTMLElement)) return;
    el.setAttribute(ACTIVE_ATTR, "1");
    const prev = activeTimers.get(el);
    if (prev) clearTimeout(prev);
    activeTimers.set(
      el,
      setTimeout(() => {
        activeTimers.delete(el);
        el.removeAttribute(ACTIVE_ATTR);
      }, ACTIVE_HIDE_MS),
    );
  };

  doc.addEventListener("pointermove", scheduleUpdate, { passive: true });
  doc.addEventListener("pointerdown", scheduleUpdate, { passive: true });
  doc.addEventListener("wheel", scheduleUpdate, { passive: true });
  doc.documentElement.addEventListener("pointerleave", clearHover);
  doc.addEventListener("scroll", onScroll, { capture: true, passive: true });
  win.addEventListener("blur", clearHover);

  return () => {
    doc.removeEventListener("pointermove", scheduleUpdate);
    doc.removeEventListener("pointerdown", scheduleUpdate);
    doc.removeEventListener("wheel", scheduleUpdate);
    doc.documentElement.removeEventListener("pointerleave", clearHover);
    doc.removeEventListener("scroll", onScroll, { capture: true });
    win.removeEventListener("blur", clearHover);
    clearHover();
    for (const [el, timer] of activeTimers) {
      clearTimeout(timer);
      el.removeAttribute(ACTIVE_ATTR);
    }
    activeTimers.clear();
  };
}
