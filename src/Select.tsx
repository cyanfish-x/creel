import { useEffect, useRef, useState } from "react";
import { Icon } from "./Icon";
import styles from "./select.module.css";

export type SelectOption = {
  value: string;
  label: string;
  description?: string;
  tone?: string;
};

const isRisky = (tone?: string) => tone === "danger" || tone === "risky";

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
  const rootRef = useRef<HTMLDivElement>(null);
  const current = options.find((o) => o.value === value) ?? options[0];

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
          className={`${styles["ui-select-menu"]} ui-select-menu ${styles[align]} ${styles[placement]}`}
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
