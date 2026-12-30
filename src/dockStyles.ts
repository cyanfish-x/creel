import { bindStyles } from "./css";
import dockStyles from "./dock.module.css";

/**
 * 保留外部样式（`buttons.css`、`math.module.css`）及桌面冒烟测试定位所需的标记类名；
 * 所有右侧边栏与文件预览样式规则均在 `dock.module.css` 内做 hash 隔离。
 */
const KEEP_GLOBAL = [
  "active",
  "fvModeSwitch",
  "fvMdBody",
  "dockChatTab",
  "fvBody",
  "fvViewer",
  "fvTree",
  "fvTreeGrip",
  "fvEmptyOpenBtn",
  "fvTreeList",
  "fvTreeRow",
  "treeOverlay",
] as const;

export { dockStyles };
export const dockCx = bindStyles(dockStyles, KEEP_GLOBAL);
