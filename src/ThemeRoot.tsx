import { createContext, useContext, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import { readThemes, rgb, themeColors, themeKey, type Mode, type Palette } from "./theme";
import { fontKey, readFonts, type Fonts } from "./fonts";

type Theme = {
  fonts: Fonts;
  onFonts: (next: Fonts) => void;
  mode: Mode;
  palette: Palette;
  colors: ReturnType<typeof themeColors>;
  onMode: (mode: Mode) => void;
  onPalette: (palette: Palette) => void;
  toggle: () => void;
};

const ThemeContext = createContext<Theme | null>(null);

export function useTheme() {
  const theme = useContext(ThemeContext);
  if (!theme) throw new Error("Missing ThemeRoot");
  return theme;
}

export function useOptionalTheme() {
  return useContext(ThemeContext);
}

// 将主题更新限制在根节点和显式消费者，避免重新构建历史会话和搜索结果。
export function ThemeRoot({ appRef, sideResizing, sideWidth, children, onClick }: {
  appRef: React.Ref<HTMLDivElement>;
  sideResizing: boolean;
  sideWidth: number | null;
  children: React.ReactNode;
  onClick?: () => void;
}) {
  const [mode, setMode] = useState<Mode>(() => localStorage.getItem("theme") === "dark" ? "dark" : "light");
  const [themes, setThemes] = useState(() => readThemes(localStorage.getItem(themeKey)));
  const [fonts, setFonts] = useState(() => readFonts(localStorage.getItem(fontKey)));
  useLayoutEffect(() => {
    const style = document.documentElement.style;
    style.setProperty("--font-size-base", fonts.size + "px");
    if (fonts.family === "system") style.removeProperty("--font-ui");
    else style.setProperty("--font-ui", '"' + fonts.family + '", "Microsoft YaHei UI", sans-serif');
  }, [fonts]);
  const requested = useRef(mode);
  const capturing = useRef(false);
  const theme = useMemo<Theme>(() => {
    function onMode(next: Mode) {
      if (next === requested.current) return;
      requested.current = next;
      localStorage.setItem("theme", next);
      if (!document.startViewTransition || matchMedia("(prefers-reduced-motion: reduce)").matches) {
        setMode(next);
        return;
      }
      // 仅捕获旧根节点。若新根也参与快照，WebView2 会在动画期间吞掉下一次点击。
      if (capturing.current) return;
      capturing.current = true;
      const root = document.documentElement;
      root.style.viewTransitionName = "root";
      document.startViewTransition(() => {
        root.style.removeProperty("view-transition-name");
        capturing.current = false;
        flushSync(() => setMode(requested.current));
      });
    }
    return {
      fonts,
      onFonts(next) {
        setFonts(next);
        localStorage.setItem(fontKey, JSON.stringify(next));
      },
      mode,
      palette: themes[mode],
      colors: themeColors(mode, themes[mode]),
      onMode,
      toggle: () => onMode(requested.current === "dark" ? "light" : "dark"),
      onPalette(palette) {
        const next = { ...themes, [mode]: palette };
        setThemes(next);
        localStorage.setItem(themeKey, JSON.stringify(next));
      },
    };
  }, [mode, themes, fonts]);

  const panel = theme.colors["--panel"];
  useLayoutEffect(() => {
    document.documentElement.style.backgroundColor = panel;
    if (isTauri()) void invoke("theme", { dark: mode === "dark", background: rgb(panel) }).catch(console.error);
  }, [mode, panel]);

  return (
    <ThemeContext.Provider value={theme}>
      <div
        ref={appRef}
        className={["app", mode === "dark" && "dark", sideResizing && "sideResizing"].filter(Boolean).join(" ")}
        onClick={onClick}
        style={{
          ...theme.colors,
          "--side-w-custom": sideWidth === null ? undefined : `${sideWidth}px`,
        } as React.CSSProperties}
      >
        {children}
      </div>
    </ThemeContext.Provider>
  );
}

export function ThemeToggle() {
  const { mode, toggle } = useTheme();
  const label = useStrings().main.toggleTheme;
  return (
    <button className="tbIcon" title={label} aria-label={label} onClick={toggle}>
      <Icon name={mode === "dark" ? "sun" : "moon"} />
    </button>
  );
}
