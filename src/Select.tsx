import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Icon } from "./Icon";
import styles from "./select.module.css";

export type SelectOption = {
  value: string;
  label: string;
  description?: string;
  tone?: string;
};

const isRisky = (tone?: string) => tone === "danger" || tone === "risky";

const MENU_GAP = 6;

function computePlacement(
  trigger: HTMLElement,
  menu: HTMLElement,
  preferred: "top" | "bottom",
): { placement: "top" | "bottom"; maxHeight?: number } {
  const triggerRect = trigger.getBoundingClientRect();
  const menuHeight = menu.scrollHeight;
  let boundTop = 0;
  let boundBottom = window.innerHeight;
  let node: HTMLElement | null = trigger.parentElement;
  while (node && node !== document.body && node !== document.documentElement) {
    const style = getComputedStyle(node);
    const clipsY =
      style.overflowY === "auto" ||
      style.overflowY === "scroll" ||
      style.overflowY === "hidden" ||
      style.overflowY === "clip";
    if (clipsY) {
      const rect = node.getBoundingClientRect();
      boundTop = Math.max(boundTop, rect.top);
      boundBottom = Math.min(boundBottom, rect.bottom);
    }
    node = node.parentElement;
  }
  const spaceBelow = Math.max(0, boundBottom - triggerRect.bottom - MENU_GAP);
  const spaceAbove = Math.max(0, triggerRect.top - boundTop - MENU_GAP);
  const resolved: "top" | "bottom" =
    preferred === "bottom"
      ? spaceBelow < menuHeight && spaceAbove > spaceBelow
        ? "top"
        : "bottom"
      : spaceAbove < menuHeight && spaceBelow > spaceAbove
        ? "bottom"
        : "top";
  const available = resolved === "bottom" ? spaceBelow : spaceAbove;
  const maxHeight =
    available > 0 && available < menuHeight
      ? Math.max(96, Math.floor(available - 6))
      : undefined;
  return { placement: resolved, maxHeight };
}

export function Select({
  value,
  options,
  onChange,
  label,
  header,
  align = "right",
  placement = "bottom",
  variant = "default",
  minWidth = 148,
  showArrow = true,
}: {
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  label?: string;
  header?: string;
  align?: "left" | "right";
  placement?: "top" | "bottom";
  variant?: "default" | "ghost";
  minWidth?: number;
  showArrow?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [resolvedPlacement, setResolvedPlacement] = useState<"top" | "bottom">(placement);
  const [menuMaxHeight, setMenuMaxHeight] = useState<number | undefined>();
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const current = options.find((o) => o.value === value) ?? options[0];

  useLayoutEffect(() => {
    if (!open) {
      setResolvedPlacement(placement);
      setMenuMaxHeight(undefined);
      return;
    }
    const update = () => {
      if (!triggerRef.current || !menuRef.current) return;
      const next = computePlacement(triggerRef.current, menuRef.current, placement);
      setResolvedPlacement(next.placement);
      setMenuMaxHeight(next.maxHeight);
    };
    update();
    window.addEventListener("resize", update, { passive: true });
    document.addEventListener("scroll", update, { passive: true, capture: true });
    return () => {
      window.removeEventListener("resize", update);
      document.removeEventListener("scroll", update, { capture: true });
    };
  }, [open, placement, options.length]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  const triggerClass = [
    styles["ui-select-trigger"],
    "ui-select-trigger",
    variant === "ghost" ? styles.ghost : "",
    isRisky(current?.tone) ? styles.risky : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div ref={rootRef} className={`${styles["ui-select"]} ui-select`}>
      <button
        ref={triggerRef}
        type="button"
        className={triggerClass}
        style={minWidth > 0 ? { minWidth } : undefined}
        title={current?.description || current?.label}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
      >
        <span className={styles["ui-select-label"]}>{current?.label ?? value}</span>
        {showArrow && <Icon name="down" />}
      </button>
      {open && (
        <div
          ref={menuRef}
          className={[
            styles["ui-select-menu"],
            "ui-select-menu",
            styles[align],
            styles[resolvedPlacement],
            resolvedPlacement,
          ]
            .filter(Boolean)
            .join(" ")}
          style={menuMaxHeight !== undefined ? { maxHeight: menuMaxHeight, overflowY: "auto" } : undefined}
          role="listbox"
          aria-label={label}
          onClick={(e) => e.stopPropagation()}
        >
          {header && <div className={styles["ui-select-header"]}>{header}</div>}
          {options.map((opt) => {
            const active = opt.value === current?.value;
            const risky = isRisky(opt.tone);
            return (
              <button
                key={opt.value}
                type="button"
                role="option"
                aria-selected={active}
                className={
                  risky
                    ? `${styles["ui-select-option"]} ui-select-option ${styles.risky} risky`
                    : `${styles["ui-select-option"]} ui-select-option`
                }
                onClick={() => {
                  setOpen(false);
                  if (opt.value !== value) onChange(opt.value);
                }}
              >
                <span className={styles["ui-select-copy"]}>
                  <strong>{opt.label}</strong>
                  {opt.description && <small>{opt.description}</small>}
                </span>
                {active && <Icon name="check" />}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
