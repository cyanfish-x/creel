import { createContext, useContext } from "react";
import { ContextMenu } from "./ContextMenu";
import { normalizeProjectRelPath } from "./fileRef";
import { joinRepoPath } from "./git";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";

export const FileActions = createContext<{ root: string; add: (path: string) => void } | null>(null);
export type FileTarget = {
  left: number;
  top: number;
  path: string;
  isDir?: boolean;
  canAdd?: boolean;
  deleted?: boolean;
};

type Props = {
  target: FileTarget;
  root?: string;
  onClose: () => void;
  onReveal: (path: string) => void;
  notify: (text: string) => void;
};

export function FileContextMenu({ target, root, onClose, onReveal, notify }: Props) {
  const actions = useContext(FileActions);
  const s = useStrings();
  const labels = s.git.contextMenu;
  const effectiveRoot = root ?? actions?.root ?? "";
  const absolute = effectiveRoot ? joinRepoPath(effectiveRoot, target.path) : target.path;
  const relative = actions?.root ? normalizeProjectRelPath(absolute, actions.root) : null;
  const showAdd = !target.isDir && target.canAdd !== false;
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
        <button role="menuitem" disabled={!actions || !relative || target.deleted}
          onClick={() => { onClose(); if (actions && relative) actions.add(relative); }}>
          <Icon name="plus" />{labels.addToChat}
        </button>
      )}
    </ContextMenu>
  );
}
