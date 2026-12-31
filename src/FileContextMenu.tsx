import { createContext, useContext } from "react";
import { ContextMenu } from "./ContextMenu";
import { normalizeProjectRelPath } from "./fileRef";
import { joinRepoPath } from "./git";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";

export const FileActions = createContext<{
  root: string;
  add: (path: string) => void;
  open: (path: string) => void;
} | null>(null);
export type FileTarget = {
  left: number;
  top: number;
  path: string;
  isDir?: boolean;
  canOpen?: boolean;
  canAdd?: boolean;
  deleted?: boolean;
};

export function resolveFileMenuTarget(
  target: Pick<FileTarget, "path" | "isDir" | "canOpen" | "canAdd">,
  root?: string,
  projectRoot?: string,
) {
  const effectiveRoot = root ?? projectRoot ?? "";
  const absolute = effectiveRoot ? joinRepoPath(effectiveRoot, target.path) : target.path;
  const relative = projectRoot ? normalizeProjectRelPath(absolute, projectRoot) : null;
  return {
    absolute,
    relative,
    showOpen: !target.isDir && target.canOpen !== false,
    showAdd: !target.isDir && target.canAdd !== false,
  };
}

type Props = {
  target: FileTarget;
  root?: string;
  onClose: () => void;
  onReveal: (path: string) => void;
  onOpened?: () => void;
  notify: (text: string) => void;
};

export function FileContextMenu({ target, root, onClose, onReveal, onOpened, notify }: Props) {
  const actions = useContext(FileActions);
  const s = useStrings();
  const labels = s.git.contextMenu;
  const { absolute, relative, showOpen, showAdd } = resolveFileMenuTarget(target, root, actions?.root);
  const actionDisabled = !actions || !relative || target.deleted;
  async function copy(path: string) {
    onClose();
    try {
      await navigator.clipboard.writeText(path);
      notify(labels.copiedPath);
    } catch {
      notify(s.common.copyFailed);
    }
  }
  return (
    <ContextMenu left={target.left} top={target.top} onClose={onClose} className="fileContextMenu">
      {showOpen && (
        <button role="menuitem" disabled={actionDisabled}
          onClick={() => { onClose(); if (actions && relative) { actions.open(relative); onOpened?.(); } }}>
          <Icon name="file" />{labels.openInNewTab}
        </button>
      )}
      <button role="menuitem" onClick={() => { onClose(); onReveal(target.path); }}>
        <Icon name="external" />{labels.revealInExplorer}
      </button>
      <hr />
      <button role="menuitem" onClick={() => copy(target.path)}>
        <Icon name="copy" />{labels.copyRelativePath}
      </button>
      <button role="menuitem" onClick={() => copy(absolute)}>
        <Icon name="copy" />{labels.copyAbsolutePath}
      </button>
      {showAdd && (
        <button role="menuitem" disabled={actionDisabled}
          onClick={() => { onClose(); if (actions && relative) actions.add(relative); }}>
          <Icon name="plus" />{labels.addToChat}
        </button>
      )}
    </ContextMenu>
  );
}
