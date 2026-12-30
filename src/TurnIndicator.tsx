import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FocusEvent,
  type RefObject,
} from "react";
import type { Turn } from "./chat";
import { displayMessages } from "./codexMessages";
import { useI18n, type LocaleId } from "./i18n";
import styles from "./turnIndicator.module.css";

export interface TurnBounds {
  index: number;
  top: number;
  bottom: number;
}

const EN_MONTHS = [
  "Jan",
  "Feb",
  "Mar",
  "Apr",
  "May",
  "Jun",
  "Jul",
  "Aug",
  "Sep",
  "Oct",
  "Nov",
  "Dec",
] as const;

export function formatTurnTime(
  ts?: number,
  locale: LocaleId = "en",
  fallback?: string,
): string {
  if (!ts || ts <= 0) return fallback || "";
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return fallback || "";
  const year = d.getFullYear();
  const month = d.getMonth();
  const day = d.getDate();
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  if (locale === "zh-CN") {
    return `${year}年${month + 1}月${day}日 ${hh}:${mm}`;
  }
  return `${EN_MONTHS[month]} ${day}, ${year}, ${hh}:${mm}`;
}

/**
 * Strip common Markdown syntax into a concise plain-text snippet suitable for
 * the turn preview popover.
 */
export function stripMarkdownSummary(raw: string, maxLength = 180): string {
  if (!raw) return "";
  let text = raw
    // Remove fenced code blocks' delimiter lines while keeping brief content.
    .replace(/```[^\n]*\n?/g, " ")
    // Replace markdown images with alt text.
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    // Replace markdown links with link label.
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    // Remove inline code backticks.
    .replace(/`([^`]*)`/g, "$1")
    // Strip ATX headings, blockquotes, horizontal rules, and list markers.
    .replace(/^\s{0,3}(?:#{1,6}\s+|>\s?|[-*+]\s+|\d+\.\s+)/gm, "")
    .replace(/^\s*(?:[-*_]\s*){3,}$/gm, " ")
    // Strip bold/italic/strikethrough markers.
    .replace(/(\*\*|__|\*|_|\~\~)/g, "")
    // Strip table separator lines and pipes.
    .replace(/^\s*\|?(?:\s*:?-+:?\s*\|)+\s*$/gm, " ")
    .replace(/\|/g, " ")
    // Collapse whitespace.
    .replace(/\s+/g, " ")
    .trim();

  if (text.length > maxLength) {
    text = `${text.slice(0, maxLength).trimEnd()}…`;
  }
  return text;
}

export function turnTitleText(turn: Turn, imageFallback: string): string {
  const q = turn.question.replace(/\s+/g, " ").trim();
  if (q) return q;
  if (turn.images?.length) return imageFallback;
  return "";
}

export function turnSummaryText(turn: Turn, maxLength = 180, agent?: string, live = false): string {
  const reply = turn.reply?.trim();
  const { blocks, changed } = displayMessages(turn, agent, live);
  if (reply && !changed) return stripMarkdownSummary(reply, maxLength);
  if (blocks.length) {
    const joined = blocks
      .filter((b): b is string => typeof b === "string" && b.trim().length > 0)
      .join(" ");
    if (joined) return stripMarkdownSummary(joined, maxLength);
  }

  if (turn.error?.trim()) return stripMarkdownSummary(turn.error, maxLength);
  if (turn.notice?.trim()) return stripMarkdownSummary(turn.notice, maxLength);
  return "";
}

export function pickActiveTurnIndex(
  items: TurnBounds[],
  viewportTop: number,
  viewportBottom: number,
  isAtBottom = false,
): number {
  if (!items.length) return 0;
  if (isAtBottom) return items[items.length - 1].index;

  const anchor = viewportTop + Math.max(0, viewportBottom - viewportTop) * 0.3;
  let bestIndex = items[0].index;
  let bestDistance = Number.POSITIVE_INFINITY;

  for (const item of items) {
    if (item.top <= anchor && item.bottom >= anchor) {
      return item.index;
    }
    const distance = Math.min(
      Math.abs(item.top - anchor),
      Math.abs(item.bottom - anchor),
    );
    if (distance < bestDistance) {
      bestDistance = distance;
      bestIndex = item.index;
    }
  }
  return bestIndex;
}

export interface TurnIndicatorProps {
  agent?: string;
  live?: boolean;
  turns: Turn[];
  scrollRef: RefObject<HTMLElement | null>;
  activeKey: string;
  onJump: (index: number) => void;
}

export function TurnIndicator({
  agent,
  live,
  turns,
  scrollRef,
  activeKey,
  onJump,
}: TurnIndicatorProps) {
  const { locale, strings } = useI18n();
  const [activeIndex, setActiveIndex] = useState(() =>
    Math.max(0, turns.length - 1),
  );
  const [hoveredIndex, setHoveredIndex] = useState<number | null>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const dotRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const rafRef = useRef<number | null>(null);

  const previewCacheRef = useRef(
    new WeakMap<
      Turn,
      { key: string; preview: { title: string; summary: string; time: string } }
    >(),
  );
  const previews = useMemo(() => {
    const cache = previewCacheRef.current;
    const baseKey = `${agent ?? ""}|${locale}|${strings.chat.imageChat}|${strings.turnIndicator.emptyQuestion}`;
    return turns.map((turn, index) => {
      const isLiveTurn = Boolean(live && index === turns.length - 1);
      if (!isLiveTurn) {
        const cached = cache.get(turn);
        if (cached?.key === baseKey) return cached.preview;
      }
      const preview = {
        title:
          turnTitleText(turn, strings.chat.imageChat) ||
          (turn.automationDecision === "DONT_NOTIFY" ? strings.reply.quietAutomation : turn.automation ? strings.reply.automation : strings.turnIndicator.emptyQuestion),
        summary: turn.automationDecision === "DONT_NOTIFY" ? "" : turnSummaryText(turn, 180, agent, isLiveTurn),
        time: formatTurnTime(turn.started, locale, turn.time),
      };
      if (!isLiveTurn) cache.set(turn, { key: baseKey, preview });
      return preview;
    });
  }, [
    agent,
    live,
    turns,
    locale,
    strings.chat.imageChat,
    strings.turnIndicator.emptyQuestion,
  ]);

  const syncActiveFromScroll = useCallback(() => {
    const scroller = scrollRef.current;
    if (!scroller || turns.length < 2) return;
    const sections = scroller.querySelectorAll<HTMLElement>(
      "section[data-turn-index]",
    );
    if (!sections.length) return;

    const scrollerRect = scroller.getBoundingClientRect();
    const bounds: TurnBounds[] = [];
    sections.forEach((sec) => {
      const idx = Number(sec.dataset.turnIndex);
      if (!Number.isFinite(idx)) return;
      const rect = sec.getBoundingClientRect();
      bounds.push({
        index: idx,
        top: rect.top - scrollerRect.top,
        bottom: rect.bottom - scrollerRect.top,
      });
    });
    const isAtBottom =
      scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight <= 2;
    const next = pickActiveTurnIndex(
      bounds,
      0,
      scroller.clientHeight,
      isAtBottom,
    );
    setActiveIndex((prev) => (prev === next ? prev : next));
  }, [scrollRef, turns.length]);

  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller || turns.length < 2) return;

    const scheduleSync = () => {
      if (rafRef.current !== null) return;
      rafRef.current = requestAnimationFrame(() => {
        rafRef.current = null;
        syncActiveFromScroll();
      });
    };

    scheduleSync();
    scroller.addEventListener("scroll", scheduleSync, { passive: true });
    const observer = new ResizeObserver(scheduleSync);
    observer.observe(scroller);
    if (scroller.firstElementChild) {
      observer.observe(scroller.firstElementChild);
    }

    return () => {
      scroller.removeEventListener("scroll", scheduleSync);
      observer.disconnect();
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [scrollRef, activeKey, turns.length, syncActiveFromScroll]);

  useEffect(() => {
    setHoveredIndex(null);
  }, [activeKey]);

  useEffect(() => {
    if (activeIndex >= turns.length) {
      setActiveIndex(Math.max(0, turns.length - 1));
    }
  }, [activeIndex, turns.length]);

  useEffect(() => {
    const btn = dotRefs.current[activeIndex];
    if (btn && typeof btn.scrollIntoView === "function") {
      btn.scrollIntoView({ block: "nearest" });
    }
  }, [activeIndex]);

  const handleBlur = (e: FocusEvent<HTMLDivElement>) => {
    if (!rootRef.current?.contains(e.relatedTarget as Node | null)) {
      setHoveredIndex(null);
    }
  };

  if (turns.length < 2) return null;

  const activePreview =
    hoveredIndex !== null && hoveredIndex < previews.length
      ? previews[hoveredIndex]
      : null;

  return (
    <div
      ref={rootRef}
      className={styles.turnIndicator}
      onMouseLeave={() => setHoveredIndex(null)}
      onBlur={handleBlur}
      aria-label={strings.turnIndicator.navAria}
      role="navigation"
    >
      <div className={styles.turnIndicatorRail}>
        {previews.map((preview, i) => {
          const isActive = i === activeIndex;
          const isHovered = i === hoveredIndex;
          return (
            <button
              key={i}
              ref={(el) => {
                dotRefs.current[i] = el;
              }}
              type="button"
              className={`${styles.turnDot}${isActive ? ` ${styles.isActive}` : ""}${isHovered ? ` ${styles.isHovered}` : ""}`}
              aria-current={isActive ? "true" : undefined}
              aria-label={strings.turnIndicator.jumpAria(
                i + 1,
                turns.length,
                preview.title,
              )}
              onMouseEnter={() => setHoveredIndex(i)}
              onFocus={() => setHoveredIndex(i)}
              onClick={() => {
                setActiveIndex(i);
                onJump(i);
              }}
            >
              <svg
                className={styles.turnDotIcon}
                viewBox="0 0 12 12"
                aria-hidden="true"
              >
                <circle cx="6" cy="6" r="3" />
              </svg>
            </button>
          );
        })}
      </div>
      {activePreview && hoveredIndex !== null && (
        <div className={styles.turnPreview} role="tooltip">
          <div className={styles.turnPreviewTitle}>{activePreview.title}</div>
          {activePreview.summary && (
            <div className={styles.turnPreviewSummary}>{activePreview.summary}</div>
          )}
          <div className={styles.turnPreviewMeta}>
            <span className={styles.turnPreviewCount}>
              {hoveredIndex + 1}/{turns.length}
            </span>
            {activePreview.time && (
              <span className={styles.turnPreviewTime}>{activePreview.time}</span>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
