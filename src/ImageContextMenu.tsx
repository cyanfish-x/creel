import { ContextMenu } from "./ContextMenu";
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
  const pathUnavailable = !native || Boolean(image.missing) || !image.path;

  return (
    <ContextMenu top={top} left={left} onClose={onClose} label={s.imageMenu.ariaLabel}
      className={elevated ? "imageContextMenu elevated" : "imageContextMenu"}>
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
    </ContextMenu>
  );
}
