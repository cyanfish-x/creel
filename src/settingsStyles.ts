import { bindStyles } from "./css";
import settingsStyles from "./settings.module.css";

/**
 * 保留外部样式（`buttons.css`、`appearance.module.css`）及桌面冒烟测试定位所需的标记类名；
 * 所有设置页自身样式规则均在 `settings.module.css` 内做 hash 隔离。
 */
const KEEP_GLOBAL = [
  "settings-dialog",
  "settings-close",
  "settings-row",
  "storage-refresh",
  "storage-path-row",
  "sidebar-foot",
  "agent-runtime-toggle",
  "cli-btn",
  "cli-btn-sm",
  "cli-proxy-modes",
] as const;

export { settingsStyles };
export const settingsCx = bindStyles(settingsStyles, KEEP_GLOBAL);
