import { bindStyles } from "./css";
import gitStyles from "./git.module.css";

/**
 * 保留桌面冒烟测试定位所需的标记类名；
 * 所有 Git 面板与冲突视图样式规则均在 `git.module.css` 内做 hash 隔离。
 */
const KEEP_GLOBAL = ["gSync", "gFile"] as const;

export { gitStyles };
export const gitCx = bindStyles(gitStyles, KEEP_GLOBAL);
