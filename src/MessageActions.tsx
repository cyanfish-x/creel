import { memo, useEffect, useRef, useState } from "react";
import { Icon } from "./Icon";
import { useI18n } from "./i18n";

const replyTimeFormatters = new Map<string, Intl.DateTimeFormat>();

function getReplyTimeFormatter(
  locale: string,
  variant: "short" | "year" | "full",
): Intl.DateTimeFormat {
  const key = `${locale}:${variant}`;
  let fmt = replyTimeFormatters.get(key);
  if (!fmt) {
    fmt = new Intl.DateTimeFormat(locale, {
      ...(variant === "short" ? {} : { year: "numeric" }),
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      ...(variant === "full" ? { second: "2-digit" } : {}),
      hourCycle: "h23",
    });
    replyTimeFormatters.set(key, fmt);
  }
  return fmt;
}

export function formatReplyTime(
  ts: number | undefined,
  locale: string,
  fallback?: string,
  now = Date.now(),
): string {
  if (ts == null || !Number.isFinite(ts) || ts <= 0) return fallback ?? "";
  const d = new Date(ts);
  const sameYear = d.getFullYear() === new Date(now).getFullYear();
  return getReplyTimeFormatter(locale, sameYear ? "short" : "year").format(d);
}

function formatReplyFullTime(ts: number | undefined, locale: string): string {
  if (ts == null || !Number.isFinite(ts) || ts <= 0) return "";
  return getReplyTimeFormatter(locale, "full").format(new Date(ts));
}

export const MessageActions = memo(function MessageActions({
  onFork,
  text,
  ts,
  fallbackTime,
  label,
  align = "left",
}: {
  onFork?: () => void;
  text?: string;
  ts?: number;
  fallbackTime?: string;
  label: string;
  align?: "left" | "right";
}) {
  const { locale, strings: s } = useI18n();
  const [copyState, setCopyState] = useState<"" | "copied" | "failed">("");
  const copyTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    return () => {
      if (copyTimer.current != null) clearTimeout(copyTimer.current);
    };
  }, []);
  async function copy() {
    if (!text) return;
    if (copyTimer.current != null) clearTimeout(copyTimer.current);
    try {
      await navigator.clipboard.writeText(text);
      setCopyState("copied");
    } catch {
      setCopyState("failed");
    }
    copyTimer.current = setTimeout(() => {
      setCopyState("");
      copyTimer.current = null;
    }, 1600);
  }
  const hasTs = ts != null && Number.isFinite(ts) && ts > 0;
  const timeText = formatReplyTime(ts, locale, fallbackTime);
  const fullTime = hasTs ? formatReplyFullTime(ts, locale) : "";
  const iso = hasTs ? new Date(ts).toISOString() : undefined;
  if (!text && !timeText) return null;
  return (
    <div
      className={
        "replyActions" +
        (align === "right" ? " right" : "") +
        (copyState ? " shown" : "")
      }
    >
      {text && (
        <button
          type="button"
          className="copy"
          title={label}
          aria-label={label}
          onClick={copy}
        >
          <Icon name={copyState === "copied" ? "check" : "copy"} />
          {copyState === "copied"
            ? s.common.copied
            : copyState === "failed"
              ? s.common.copyFailed
              : null}
        </button>
      )}
      {onFork && (
        <button type="button" className="copy" title={s.reply.fork} aria-label={s.reply.fork} onClick={onFork}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M15 21V4m-4 4 4-4 4 4M15 18Q15 12 8 12H4m4-4-4 4 4 4" />
          </svg>
        </button>
      )}
      {timeText && (
        <time
          className="replyTime"
          dateTime={iso}
          title={fullTime || undefined}
        >
          {timeText}
        </time>
      )}
    </div>
  );
});
