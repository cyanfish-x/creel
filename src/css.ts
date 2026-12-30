/**
 * 将 CSS Modules 样式映射封装为便捷类名绑定函数。
 * - 模块内定义的类名自动映射为编译期 hash 类名；
 * - 外部全局类（如 `clip`、`tbIcon`）原样透传；
 * - `keepGlobal` 仅用于保留外部样式表（如 `buttons.css`）或 E2E 定位所需的标记类名。
 */
export function bindStyles(
  styles: Record<string, string>,
  keepGlobal: readonly string[] = [],
) {
  const kept = new Set(keepGlobal);
  return (...inputs: Array<string | false | null | undefined>): string => {
    const out: string[] = [];
    for (const input of inputs) {
      if (!input) continue;
      for (const token of input.split(/\s+/)) {
        if (!token) continue;
        const hashed = styles[token];
        if (hashed) {
          out.push(hashed);
          if (kept.has(token)) out.push(token);
        } else {
          out.push(token);
        }
      }
    }
    return out.join(" ");
  };
}
