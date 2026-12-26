import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import {
  copyAttachmentImage,
  resolveAttachmentPath,
  saveAttachmentCopy,
  type ChatImage,
} from "../attachments";
import { formatError } from "../errors";
import { revealFile } from "../fs";
import type { ImageContextMenuState } from "../ImageContextMenu";
import type { Strings } from "../locales/en";

export type ActionToastState = {
  text: string;
  error?: boolean;
};

type PositionPointFn = (
  clientX: number,
  clientY: number,
  menuWidth?: number,
  menuHeight?: number,
) => { top: number; left: number };

type Options = {
  projectId: number;
  stringsRef: RefObject<Strings>;
  positionMenuFromPoint: PositionPointFn;
  onBeforeOpenMenu: () => void;
  onOpenFilePreview: (path: string, line?: number, displayName?: string) => void;
};

export function useImageActions({
  projectId,
  stringsRef,
  positionMenuFromPoint,
  onBeforeOpenMenu,
  onOpenFilePreview,
}: Options) {
  const [previewImg, setPreviewImg] = useState<ChatImage | null>(null);
  const [imageMenu, setImageMenu] = useState<ImageContextMenuState | null>(null);
  const [actionToast, setActionToast] = useState<ActionToastState | null>(null);
  const toastTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const showToast = useCallback((text: string, error = false) => {
    setActionToast({ text, error });
    if (toastTimer.current) clearTimeout(toastTimer.current);
    toastTimer.current = setTimeout(
      () => {
        setActionToast(null);
        toastTimer.current = null;
      },
      error ? 3600 : 2000,
    );
  }, []);

  useEffect(
    () => () => {
      if (toastTimer.current) clearTimeout(toastTimer.current);
    },
    [],
  );

  const closeImageMenu = useCallback(() => {
    setImageMenu(null);
  }, []);

  const openImageContextMenu = useCallback(
    (image: ChatImage, e: React.MouseEvent, elevated = false) => {
      e.preventDefault();
      e.stopPropagation();
      onBeforeOpenMenu();
      setImageMenu({
        image,
        ...positionMenuFromPoint(e.clientX, e.clientY, 200, 148),
        elevated,
      });
    },
    [onBeforeOpenMenu, positionMenuFromPoint],
  );

  const handleCopyImage = useCallback(
    (img: ChatImage) => {
      void copyAttachmentImage(img.id)
        .then(() => {
          showToast(stringsRef.current.imageMenu.copied);
        })
        .catch((err) => {
          showToast(
            stringsRef.current.imageMenu.copyFailed(
              formatError(err, stringsRef.current.errors),
            ),
            true,
          );
        });
    },
    [showToast, stringsRef],
  );

  const handleOpenImageInTab = useCallback(
    (img: ChatImage) => {
      setPreviewImg(null);
      void resolveAttachmentPath(img.id)
        .catch(() => img.path)
        .then((resolvedPath) => {
          if (!resolvedPath) return;
          onOpenFilePreview(resolvedPath, undefined, img.name);
        });
    },
    [onOpenFilePreview],
  );

  const handleRevealImage = useCallback(
    (img: ChatImage) => {
      void resolveAttachmentPath(img.id)
        .catch(() => img.path)
        .then((resolvedPath) => revealFile(projectId, resolvedPath, true))
        .catch((err) => {
          showToast(
            stringsRef.current.imageMenu.revealFailed(
              formatError(err, stringsRef.current.errors),
            ),
            true,
          );
        });
    },
    [projectId, showToast, stringsRef],
  );

  const handleSaveImageAs = useCallback(
    (img: ChatImage) => {
      void saveAttachmentCopy(img.id, img.name)
        .then((saved) => {
          if (saved) showToast(stringsRef.current.imageMenu.saved);
        })
        .catch((err) => {
          showToast(
            stringsRef.current.imageMenu.saveFailed(
              formatError(err, stringsRef.current.errors),
            ),
            true,
          );
        });
    },
    [showToast, stringsRef],
  );

  return {
    previewImg,
    setPreviewImg,
    imageMenu,
    closeImageMenu,
    actionToast,
    showToast,
    openImageContextMenu,
    handleCopyImage,
    handleOpenImageInTab,
    handleRevealImage,
    handleSaveImageAs,
  };
}
