import { useCallback, useEffect, useRef, useState } from "react";
import { Channel, isTauri } from "@tauri-apps/api/core";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { formatError } from "./errors";
import { useStrings } from "./i18n";
import { Icon } from "./Icon";
import { useTheme } from "./ThemeRoot";
import {
  buildTerminalTheme,
  classifyTerminalKey,
  closeTerminal,
  resizeTerminal,
  spawnTerminal,
  writeTerminal,
  type TerminalEvent,
} from "./terminal";
import styles from "./terminal.module.css";
import { dockCx } from "./dockStyles";

type Phase = "starting" | "running" | "exited" | "error" | "desktopOnly";

type Props = {
  active: boolean;
  projectId: number;
};

export function TerminalTab({ active, projectId }: Props) {
  const { mode, colors, fonts } = useTheme();
  const s = useStrings();
  const stringsRef = useRef(s);
  stringsRef.current = s;
  const activeRef = useRef(active);
  activeRef.current = active;
  const themeRef = useRef({ mode, colors, fonts });
  themeRef.current = { mode, colors, fonts };

  const [phase, setPhase] = useState<Phase>(() =>
    isTauri() ? "starting" : "desktopOnly",
  );
  const [shell, setShell] = useState("");
  const [exitCode, setExitCode] = useState<number | null>(null);
  const [errorMsg, setErrorMsg] = useState("");

  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const sessionIdRef = useRef<string | null>(null);
  const runIdRef = useRef(0);
  const wasAtBottomRef = useRef(true);
  const lastSizeRef = useRef<{ cols: number; rows: number } | null>(null);
  const resizeTimerRef = useRef<number | undefined>(undefined);
  const prevActiveRef = useRef(active);

  const syncSize = useCallback(() => {
    const host = hostRef.current;
    const term = termRef.current;
    const fitAddon = fitRef.current;
    if (!host || !term || !fitAddon || !activeRef.current) return;
    if (host.clientWidth < 20 || host.clientHeight < 20) return;

    const dims = fitAddon.proposeDimensions();
    if (
      !dims ||
      !Number.isFinite(dims.cols) ||
      !Number.isFinite(dims.rows) ||
      dims.cols < 2 ||
      dims.rows < 1
    ) {
      return;
    }

    const prev = lastSizeRef.current;
    if (prev && prev.cols === dims.cols && prev.rows === dims.rows) {
      return;
    }

    fitAddon.fit();
    const cols = term.cols;
    const rows = term.rows;
    lastSizeRef.current = { cols, rows };
    const sid = sessionIdRef.current;
    if (sid) {
      void resizeTerminal(sid, cols, rows).catch(() => {});
    }
  }, []);

  const startSession = useCallback(async () => {
    const term = termRef.current;
    const fitAddon = fitRef.current;
    const host = hostRef.current;
    if (!term || !fitAddon || !host || !isTauri()) return;

    const runId = ++runIdRef.current;
    const prevSid = sessionIdRef.current;
    if (prevSid) {
      sessionIdRef.current = null;
      void closeTerminal(prevSid).catch(() => {});
    }

    setPhase("starting");
    setErrorMsg("");
    setExitCode(null);

    if (
      activeRef.current &&
      host.clientWidth >= 20 &&
      host.clientHeight >= 20
    ) {
      const dims = fitAddon.proposeDimensions();
      if (
        dims &&
        Number.isFinite(dims.cols) &&
        Number.isFinite(dims.rows) &&
        dims.cols >= 2 &&
        dims.rows >= 1
      ) {
        fitAddon.fit();
        lastSizeRef.current = { cols: term.cols, rows: term.rows };
      }
    }

    const cols = term.cols >= 2 ? term.cols : 80;
    const rows = term.rows >= 1 ? term.rows : 24;
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = (evt) => {
      if (runId !== runIdRef.current) return;
      if (evt.type === "output") {
        term.write(evt.data);
      } else if (evt.type === "exit") {
        sessionIdRef.current = null;
        const code = evt.code ?? null;
        setExitCode(code);
        setPhase("exited");
        term.write(stringsRef.current.terminal.exitedNotice(code));
      }
    };

    try {
      const spawned = await spawnTerminal(projectId, cols, rows, channel);
      if (runId !== runIdRef.current) {
        void closeTerminal(spawned.id).catch(() => {});
        return;
      }
      sessionIdRef.current = spawned.id;
      setShell(spawned.shell);
      setPhase("running");
      if (activeRef.current) {
        requestAnimationFrame(() => {
          syncSize();
          term.focus();
        });
      }
    } catch (err) {
      if (runId !== runIdRef.current) return;
      setErrorMsg(formatError(err, stringsRef.current.errors));
      setPhase("error");
    }
  }, [projectId, syncSize]);

  useEffect(() => {
    if (!isTauri()) {
      setPhase("desktopOnly");
      return;
    }
    const host = hostRef.current;
    if (!host) return;

    const { mode: initialMode, colors: initialColors, fonts: initialFonts } = themeRef.current;
    const term = new Terminal({
      theme: buildTerminalTheme(initialMode, initialColors),
      fontFamily: getComputedStyle(host).getPropertyValue("--font-mono").trim(),
      fontSize: Math.round(initialFonts.size * 13 / 14),
      lineHeight: 1.35,
      cursorBlink: true,
      scrollback: 5000,
      allowProposedApi: false,
    });
    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(host);

    termRef.current = term;
    fitRef.current = fitAddon;
    lastSizeRef.current = null;

    term.attachCustomKeyEventHandler((e) => {
      const action = classifyTerminalKey(e, term.hasSelection());
      if (action === "ignore") {
        return true;
      }
      if (action === "app") {
        return false;
      }
      if (action === "copy") {
        e.preventDefault();
        const selected = term.getSelection();
        if (selected) {
          void navigator.clipboard?.writeText(selected).catch(() => {});
          term.clearSelection();
        }
        return false;
      }
      if (action === "native-paste") {
        // 绝不调用 e.preventDefault()，让 WebView2 正常触发原生 paste 事件
        return false;
      }
      if (action === "clipboard-paste") {
        e.preventDefault();
        void navigator.clipboard
          ?.readText()
          .then((text) => {
            if (text) term.paste(text);
          })
          .catch(() => {});
        return false;
      }
      return true;
    });

    const onDataDisposable = term.onData((data) => {
      const sid = sessionIdRef.current;
      if (sid == null) return;
      void writeTerminal(sid, data).catch(() => {});
    });

    const observer = new ResizeObserver(() => {
      if (!activeRef.current) return;
      if (host.clientWidth < 20 || host.clientHeight < 20) return;
      if (resizeTimerRef.current !== undefined) {
        window.clearTimeout(resizeTimerRef.current);
      }
      resizeTimerRef.current = window.setTimeout(() => {
        resizeTimerRef.current = undefined;
        syncSize();
      }, 100);
    });
    observer.observe(host);

    void startSession();

    return () => {
      runIdRef.current += 1;
      if (resizeTimerRef.current !== undefined) {
        window.clearTimeout(resizeTimerRef.current);
        resizeTimerRef.current = undefined;
      }
      observer.disconnect();
      const sid = sessionIdRef.current;
      sessionIdRef.current = null;
      if (sid) {
        void closeTerminal(sid).catch(() => {});
      }
      onDataDisposable.dispose();
      term.dispose();
      termRef.current = null;
      fitRef.current = null;
      lastSizeRef.current = null;
    };
  }, [projectId, startSession, syncSize]);

  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.theme = buildTerminalTheme(mode, colors);
  }, [mode, colors]);

  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.fontSize = Math.round(fonts.size * 13 / 14);
    const frame = requestAnimationFrame(syncSize);
    return () => cancelAnimationFrame(frame);
  }, [fonts.size, syncSize]);

  useEffect(() => {
    const prev = prevActiveRef.current;
    prevActiveRef.current = active;
    const term = termRef.current;
    const host = hostRef.current;
    if (!term || !host) return;

    if (prev && !active) {
      const buf = term.buffer.active;
      wasAtBottomRef.current = buf.viewportY >= buf.baseY;
      const activeEl = document.activeElement;
      if (activeEl && host.contains(activeEl)) {
        term.blur();
      }
    } else if (!prev && active) {
      const rafId = requestAnimationFrame(() => {
        syncSize();
        if (wasAtBottomRef.current) {
          term.scrollToBottom();
        }
        term.focus();
      });
      return () => cancelAnimationFrame(rafId);
    }
  }, [active, syncSize]);

  function handleClear() {
    const term = termRef.current;
    if (!term) return;
    term.clear();
    term.focus();
  }

  function handleRestart() {
    const term = termRef.current;
    if (term) {
      term.reset();
    }
    void startSession();
  }

  const statusText =
    phase === "running"
      ? s.terminal.running
      : phase === "starting"
        ? s.terminal.starting
        : phase === "exited"
          ? s.terminal.exited(exitCode)
          : phase === "error"
            ? errorMsg
            : s.terminal.desktopOnly;

  const dotPhase = phase === "desktopOnly" ? "exited" : phase;

  return (
    <div className={styles.termRoot}>
      <div className={styles.termBar}>
        <div className={styles.termMeta}>
          <span className={`${styles.termDot} ${styles[dotPhase]}`} aria-hidden="true" />
          <span className={styles.termShell}>{shell || s.dock.tabs.terminal.label}</span>
          <span className={styles.termStatus} title={statusText}>
            {statusText}
          </span>
        </div>
        <div className={styles.termActions}>
          <button
            type="button"
            className={dockCx("fvIconBtn")}
            title={s.terminal.clear}
            aria-label={s.terminal.clear}
            disabled={phase === "desktopOnly"}
            onClick={handleClear}
          >
            <Icon name="trash" />
          </button>
          <button
            type="button"
            className={dockCx("fvIconBtn")}
            title={s.terminal.restart}
            aria-label={s.terminal.restart}
            disabled={phase === "desktopOnly"}
            onClick={handleRestart}
          >
            <Icon name="refresh" />
          </button>
        </div>
      </div>

      <div className={styles.termBody}>
        <div className={styles.termHost} data-terminal-host="" ref={hostRef} />
        {phase === "desktopOnly" && (
          <div className={dockCx("fvState", styles.termOverlay)}>
            <span>{s.terminal.desktopOnly}</span>
          </div>
        )}
        {phase === "error" && (
          <div className={dockCx("fvState error", styles.termOverlay)}>
            <span>{errorMsg}</span>
            <button type="button" onClick={handleRestart}>
              {s.terminal.retry}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
