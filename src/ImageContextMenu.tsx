import { useEffect } from "react";
import type { ChatImage } from "./attachments";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";

export type ImageContextMenuState = {
  image: ChatImage;
  top: number;
  left: number;
  elevated?: boolean;
};

type Props = {
  state: ImageContextMenuState;
  native: boolean;
  onCopy: (image: ChatImage) => void;
  onOpenInTab: (image: ChatImage) => void;
  onReveal: (image: ChatImage) => void;
  onSaveAs: (image: ChatImage) => void;
  onClose: () => void;
};

export function ImageContextMenu({
  state,
  native,
  onCopy,
  onOpenInTab,
  onReveal,
  onSaveAs,
  onClose,
}: Props) {
  const s = useStrings();
  const { image, top, left, elevated } = state;
  const unavailable = !native || Boolean(image.missing) || !image.id;
  const pathUnavailable = unavailable || !image.path;

  useEffect(() => {
    function onPointerDown(e: PointerEvent) {
      const target = e.target as Element | null;
      if (target?.closest(".imageContextMenu")) return;
      onClose();
    }
    function onKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        e.stopPropagation();
        onClose();
      }
    }
    function onWheel(e: WheelEvent) {
      const target = e.target as Element | null;
      if (target?.closest(".imageContextMenu")) return;
      onClose();
    }
    function onDismiss() {
      onClose();
    }
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("wheel", onWheel, { capture: true, passive: true });
    window.addEventListener("resize", onDismiss);
    window.addEventListener("blur", onDismiss);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("wheel", onWheel, true);
      window.removeEventListener("resize", onDismiss);
      window.removeEventListener("blur", onDismiss);
    };
  }, [onClose]);

  return (
    <div
      className={
        elevated
          ? "menu threadMenu imageContextMenu elevated"
          : "menu threadMenu imageContextMenu"
      }
      style={{ top, left }}
      role="menu"
      aria-label={s.imageMenu.ariaLabel}
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
    >
      <button
        type="button"
        role="menuitem"
        disabled={unavailable}
        onClick={() => {
          onClose();
          onCopy(image);
        }}
      >
        <Icon name="copy" />
        <span>{s.imageMenu.copyImage}</span>
      </button>
      <button
        type="button"
        role="menuitem"
        disabled={pathUnavailable}
        onClick={() => {
          onClose();
          onOpenInTab(image);
        }}
      >
        <Icon name="external" />
        <span>{s.imageMenu.openInTab}</span>
      </button>
      <button
        type="button"
        role="menuitem"
        disabled={pathUnavailable}
        onClick={() => {
          onClose();
          onReveal(image);
        }}
      >
        <Icon name="folder" />
        <span>{s.imageMenu.revealInExplorer}</span>
      </button>
      <button
        type="button"
        role="menuitem"
        disabled={unavailable}
        onClick={() => {
          onClose();
          onSaveAs(image);
        }}
      >
        <Icon name="download" />
        <span>{s.imageMenu.saveAs}</span>
      </button>
    </div>
  );
}
