import { useLayoutEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";

type Props = {
  top: number;
  left: number;
  onClose: () => void;
  children: ReactNode;
  className?: string;
  label?: string;
  triggerSelector?: string;
};

let activeMenu: { element: HTMLElement; dismiss: () => void } | undefined;

export function isContextMenuEvent(event: Event) {
  return !!activeMenu && event.composedPath().includes(activeMenu.element);
}

export function ContextMenu({ top, left, onClose, children, className = "", label, triggerSelector }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  useLayoutEffect(() => { close.current = onClose; });

  useLayoutEffect(() => {
    const el = ref.current!;
    activeMenu?.dismiss();
    const dismiss = () => close.current();
    activeMenu = { element: el, dismiss };
    function position() {
      const { width, height } = el.getBoundingClientRect();
      el.style.left = Math.max(8, Math.min(left, innerWidth - width - 8)) + "px";
      el.style.top = Math.max(8, top + height > innerHeight - 8 ? top - height : top) + "px";
    }
    function outside(e: Event) {
      if (e.composedPath().includes(el)) return;
      if (e.type === "pointerdown" && triggerSelector && e.target instanceof Element &&
          e.target.closest(triggerSelector)) return;
      dismiss();
    }
    const previous = document.activeElement;
    const items = () => Array.from(el.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
    function key(e: KeyboardEvent) {
      if (e.key === "Tab") {
        dismiss();
        return;
      }
      if (!["Escape", "ArrowDown", "ArrowUp", "Home", "End", "Enter", " "].includes(e.key)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.key === "Escape") {
        dismiss();
        if (previous instanceof HTMLElement && previous.isConnected) previous.focus({ preventScroll: true });
        return;
      }
      const buttons = items();
      const count = buttons.length;
      if (!count) return;
      const index = buttons.findIndex(button => button === document.activeElement);
      if (e.key === "Enter" || e.key === " ") {
        if (!e.repeat) buttons[index]?.click();
        return;
      }
      const next = e.key === "Home" ? 0 : e.key === "End" ? count - 1 :
        (index + (e.key === "ArrowDown" ? 1 : -1) + count) % count;
      buttons[next].focus();
    }
    position();
    (items()[0] ?? el).focus({ preventScroll: true });
    const observer = new ResizeObserver(position);
    observer.observe(el);
    const events = ["pointerdown", "wheel", "scroll"];
    for (const name of events) window.addEventListener(name, outside, true);
    window.addEventListener("keydown", key, true);
    window.addEventListener("blur", dismiss);
    window.addEventListener("resize", dismiss);
    return () => {
      if (activeMenu?.element === el) activeMenu = undefined;
      observer.disconnect();
      for (const name of events) window.removeEventListener(name, outside, true);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("blur", dismiss);
      window.removeEventListener("resize", dismiss);
    };
  }, [left, top, triggerSelector]);

  const menu = (
    <div ref={ref} tabIndex={-1} className={`menu threadMenu ${className}`} role="menu" aria-label={label}
      onClick={e => e.stopPropagation()}
      onContextMenu={e => { e.preventDefault(); e.stopPropagation(); }}>
      {children}
    </div>
  );
  const host = typeof document !== "undefined" && document.querySelector(".app");
  return host ? createPortal(menu, host) : menu;
}
