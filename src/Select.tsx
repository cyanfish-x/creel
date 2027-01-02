import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Icon } from "./Icon";
import styles from "./select.module.css";

export type SelectOption = {
  value: string;
  label: string;
  description?: string;
  tone?: string;
  meta?: string;
};

const isRisky = (tone?: string) => tone === "danger" || tone === "risky";

const MENU_GAP = 6;

export function resolveSelectPlacement(
  spaceBelow: number,
  spaceAbove: number,
  menuHeight: number,
  preferred: "top" | "bottom",
): { placement: "top" | "bottom"; maxHeight?: number } {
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
  return resolveSelectPlacement(spaceBelow, spaceAbove, menuHeight, preferred);
}

export function Select({
  value,
  options,
  onChange,
  label,
  header,
  triggerLabel,
  align = "right",
  placement = "bottom",
  variant = "default",
  size = "default",
  active = false,
  minWidth = 148,
  maxWidth,
  showArrow = true,
  loading = false,
  loadingText,
  onOpenChange,
}: {
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  label?: string;
  header?: string;
  triggerLabel?: string;
  align?: "left" | "right";
  placement?: "top" | "bottom";
  variant?: "default" | "ghost";
  size?: "default" | "sm";
  active?: boolean;
  minWidth?: number;
  maxWidth?: number;
  showArrow?: boolean;
  loading?: boolean;
  loadingText?: string;
  onOpenChange?: (open: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [resolvedPlacement, setResolvedPlacement] = useState<"top" | "bottom">(placement);
  const [menuMaxHeight, setMenuMaxHeight] = useState<number | undefined>();
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const openRef = useRef(open);
  openRef.current = open;
  const onOpenChangeRef = useRef(onOpenChange);
  onOpenChangeRef.current = onOpenChange;
  const current = options.find((o) => o.value === value) ?? options[0];

  const updateOpen = (next: boolean) => {
    if (openRef.current === next) return;
    openRef.current = next;
    setOpen(next);
    onOpenChangeRef.current?.(next);
  };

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
  }, [open, placement, options.length, loading]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) updateOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        updateOpen(false);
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
    size === "sm" ? styles.sm : "",
    active ? styles.active : "",
    isRisky(current?.tone) ? styles.risky : "",
  ]
    .filter(Boolean)
    .join(" ");

  const triggerStyle =
    minWidth > 0 || maxWidth !== undefined
      ? {
          ...(minWidth > 0 ? { minWidth } : {}),
          ...(maxWidth !== undefined ? { maxWidth } : {}),
        }
      : undefined;

  const displayLabel = triggerLabel ?? current?.label ?? value;

  return (
    <div ref={rootRef} className={`${styles["ui-select"]} ui-select`}>
      <button
        ref={triggerRef}
        type="button"
        className={triggerClass}
        style={triggerStyle}
        title={current?.description || current?.label || displayLabel}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          updateOpen(!open);
        }}
      >
        <span className={styles["ui-select-label"]}>{displayLabel}</span>
        {showArrow && <Icon name="down" />}
      </button>
      {open && (
        <div
          ref={menuRef}
          className={[
            styles["ui-select-menu"],
            "ui-select-menu",
            size === "sm" ? styles.sm : "",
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
            const selected = opt.value === current?.value;
            return (
              <button
                key={opt.value}
                type="button"
                role="option"
                aria-selected={selected}
                title={opt.label}
                className={
                  isRisky(opt.tone)
                    ? `${styles["ui-select-option"]} ui-select-option ${styles.risky} risky`
                    : `${styles["ui-select-option"]} ui-select-option`
                }
                onClick={() => {
                  updateOpen(false);
                  if (opt.value !== value) onChange(opt.value);
                }}
              >
                <span className={styles["ui-select-copy"]}>
                  <strong>{opt.label}</strong>
                  {opt.description && <small>{opt.description}</small>}
                </span>
                {(opt.meta || selected) && (
                  <span className={styles["ui-select-tail"]}>
                    {opt.meta && <span className={styles["ui-select-meta"]}>{opt.meta}</span>}
                    {selected && <Icon name="check" />}
                  </span>
                )}
              </button>
            );
          })}
          {loading && loadingText && (
            <div className={styles["ui-select-note"]}>{loadingText}</div>
          )}
        </div>
      )}
    </div>
  );
}
