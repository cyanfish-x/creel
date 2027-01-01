import { clampFileTreeWidth, FILE_TREE_MIN_WIDTH } from "./persistence";

export function fileTreeLayout(panel: number, viewerMinimum: number, saved: number | null) {
  const room = panel - viewerMinimum;
  const preferred =
    saved === null
      ? panel >= 640
        ? 216
        : 192
      : (clampFileTreeWidth(saved) ?? FILE_TREE_MIN_WIDTH);
  if (room < FILE_TREE_MIN_WIDTH) {
    return { overlay: true, width: Math.min(preferred, Math.floor(panel * 0.8)) };
  }
  const width = clampFileTreeWidth(Math.min(preferred, room), panel) ?? FILE_TREE_MIN_WIDTH;
  return { overlay: false, width };
}
