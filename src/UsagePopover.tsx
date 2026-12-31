import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import styles from "./usage.module.css";
import {
  contextPercent,
  formatResetIn,
  formatTokens,
  toneForRemaining,
  toneForUsed,
  type ContextUsage,
  type MeterTone,
  type UsageSnapshot,
} from "./usage";

function formatWindowLabel(
  win: string,
  fallback: string,
  s: ReturnType<typeof useStrings>,
): string {
  if (win === "5h") return s.usage.window5h;
  if (win === "mcp-monthly") return s.usage.windowMcpMonthly;
  if (win === "weekly") return s.usage.windowWeekly;
  const dm = /^(\d+)d$/.exec(win);
  if (dm) return s.usage.windowDays(Number(dm[1]));
  const hm = /^(\d+)h$/.exec(win);
  if (hm) return s.usage.windowHours(Number(hm[1]));
  const mm = /^(\d+)m$/.exec(win);
  if (mm) return s.usage.windowMinutes(Number(mm[1]));
  return fallback;
}

type RingProps = {
  percent: number;
  size?: number;
  stroke?: number;
  tone?: MeterTone | "idle";
};

function Ring({ percent, size = 14, stroke = 1.8, tone = "ok" }: RingProps) {
  const clamped = Math.max(0, Math.min(100, percent));
  const r = (size - stroke) / 2;
  const c = 2 * Math.PI * r;
  const offset = c * (1 - clamped / 100);
  return (
    <svg
      className={styles.usageRing}
      style={{ ["--ring-size" as string]: `${size}px` }}
      width={size}
      height={size}
      viewBox={`0 0 ${size} ${size}`}
      aria-hidden="true"
    >
      <circle
        className={styles.usageRingTrack}
        cx={size / 2}
        cy={size / 2}
        r={r}
        fill="none"
        strokeWidth={stroke}
      />
      <circle
        className={`${styles.usageRingFill} ${styles[tone]}`}
        cx={size / 2}
        cy={size / 2}
        r={r}
        fill="none"
        strokeWidth={stroke}
        strokeDasharray={c}
        strokeDashoffset={offset}
        strokeLinecap="round"
      />
    </svg>
  );
}

type Props = {
  open: boolean;
  toggle: () => void;
  contextUsage?: ContextUsage;
  hasHistory?: boolean;
  supportsQuota?: boolean;
  usage?: UsageSnapshot;
  loading?: boolean;
  error?: string;
  now?: number;
  onRefresh: () => void;
};

export function UsagePopover({
  open,
  toggle,
  contextUsage,
  hasHistory = false,
  supportsQuota = true,
  usage,
  loading,
  error,
  now,
  onRefresh,
}: Props) {
  const s = useStrings();
  const ctxPct = contextPercent(contextUsage);
  const triggerPct = ctxPct ?? 0;
  const triggerTone: MeterTone | "idle" =
    ctxPct == null
      ? "idle"
      : toneForUsed(ctxPct) === "ok"
        ? "idle"
        : toneForUsed(ctxPct);
  const triggerTitle =
    ctxPct != null
      ? s.usagePopover.triggerTitlePct(ctxPct)
      : s.usagePopover.triggerTitle;

  const freeTokens =
    contextUsage?.windowTokens != null
      ? Math.max(0, contextUsage.windowTokens - contextUsage.usedTokens)
      : undefined;
  const bd = contextUsage?.breakdown;

  return (
    <div className={styles.usageWrap} onClick={(e) => e.stopPropagation()}>
      <button
        type="button"
        className={styles.usageTrigger}
        title={triggerTitle}
        aria-label={s.usagePopover.title}
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          toggle();
        }}
      >
        <Ring percent={triggerPct} size={14} stroke={1.7} tone={triggerTone} />
      </button>

      {open && (
        <div className={styles.usagePopover} role="dialog" aria-label={s.usagePopover.title}>
          <section className={styles.usageSection}>
            <div className={styles.usageHead}>
              <span className={styles.usageTitle}>{s.usagePopover.contextTitle}</span>
              {contextUsage?.compacted && (
                <span className={styles.usageBadge}>{s.usagePopover.compacted}</span>
              )}
            </div>
            {contextUsage ? (
              <>
                <div className={styles.usageStatRow}>
                  <span className={styles.usagePct}>
                    {ctxPct != null
                      ? s.usagePopover.usedPct(ctxPct)
                      : s.usagePopover.usedLabel}
                  </span>
                  <span className={styles.usageSub}>
                    {contextUsage.windowTokens
                      ? `${formatTokens(contextUsage.usedTokens)} / ${formatTokens(contextUsage.windowTokens)} tokens`
                      : `${formatTokens(contextUsage.usedTokens)} tokens`}
                  </span>
                </div>
                {ctxPct != null && (
                  <div className={styles.usageBar}>
                    <div
                      className={`${styles.usageBarFill} ${styles[toneForUsed(ctxPct)]}`}
                      style={{ width: `${ctxPct}%` }}
                    />
                  </div>
                )}
                <div className={styles.usageList}>
                  {bd?.input != null && (
                    <div className={styles.usageDetailRow}>
                      <span className={styles.usageDetailLabel}>
                        <span className={styles.usageDot} />
                        {s.usagePopover.input}
                      </span>
                      <span className={styles.usageDetailValue}>
                        {formatTokens(bd.input)}
                      </span>
                    </div>
                  )}
                  {bd?.cachedInput != null && bd.cachedInput > 0 && (
                    <div className={styles.usageDetailRow}>
                      <span className={styles.usageDetailLabel}>
                        <span className={`${styles.usageDot} ${styles.muted}`} />
                        {s.usagePopover.cached}
                      </span>
                      <span className={styles.usageDetailValue}>
                        {formatTokens(bd.cachedInput)}
                      </span>
                    </div>
                  )}
                  {bd?.output != null && bd.output > 0 && (
                    <div className={styles.usageDetailRow}>
                      <span className={styles.usageDetailLabel}>
                        <span className={`${styles.usageDot} ${styles.muted}`} />
                        {s.usagePopover.output}
                      </span>
                      <span className={styles.usageDetailValue}>
                        {formatTokens(bd.output)}
                      </span>
                    </div>
                  )}
                  {bd?.reasoning != null && bd.reasoning > 0 && (
                    <div className={styles.usageDetailRow}>
                      <span className={styles.usageDetailLabel}>
                        <span className={`${styles.usageDot} ${styles.muted}`} />
                        {s.usagePopover.reasoning}
                      </span>
                      <span className={styles.usageDetailValue}>
                        {formatTokens(bd.reasoning)}
                      </span>
                    </div>
                  )}
                  {freeTokens != null && (
                    <div className={styles.usageDetailRow}>
                      <span className={styles.usageDetailLabel}>
                        <span className={`${styles.usageDot} ${styles.hollow}`} />
                        {s.usagePopover.remaining}
                      </span>
                      <span className={styles.usageDetailValue}>
                        {formatTokens(freeTokens)}
                      </span>
                    </div>
                  )}
                </div>
              </>
            ) : (
              <p className={styles.usageEmpty}>
                {hasHistory
                  ? s.usagePopover.emptyHistory
                  : s.usagePopover.emptyNew}
              </p>
            )}
          </section>

          {supportsQuota && (
          <section className={styles.usageSection}>
            <div className={styles.usageHead}>
              <span className={styles.usageTitle}>{s.usagePopover.usageTitle}</span>
              <button
                type="button"
                className={`${styles.usageRefresh}${loading ? ` ${styles.spinning}` : ""}`}
                title={s.usagePopover.refreshTitle}
                aria-label={s.usagePopover.refreshTitle}
                disabled={loading}
                onClick={onRefresh}
              >
                <Icon name="refresh" />
              </button>
            </div>
            {error && (
              <p
                className={usage ? `${styles.usageError} ${styles.usageErrorInline}` : styles.usageError}
                role="alert"
              >
                {usage ? s.usagePopover.refreshFailed(error) : error}
              </p>
            )}
            {usage && usage.groups.length > 0 ? (
              usage.groups.map((group) => (
                <div className={styles.usageGroup} key={group.name}>
                  <div className={styles.usageGroupName}>{group.name}</div>
                  {group.buckets.map((b) => {
                    const resetText = formatResetIn(b.resetsAt, now, s);
                    const tone = toneForRemaining(b.remainingPercent);
                    return (
                      <div className={styles.usageBucket} key={b.id}>
                        <div className={styles.usageBucketMeta}>
                          <span className={styles.usageBucketLabel}>
                            {formatWindowLabel(b.window, b.label, s)}
                          </span>
                          {resetText && (
                            <span className={styles.usageBucketReset}>{resetText}</span>
                          )}
                        </div>
                        <div className={styles.usageBucketRight}>
                          <span>{s.usagePopover.remainingPct(b.remainingPercent)}</span>
                          <Ring
                            percent={b.remainingPercent}
                            size={14}
                            stroke={1.8}
                            tone={tone}
                          />
                        </div>
                      </div>
                    );
                  })}
                </div>
              ))
            ) : error ? null : loading ? (
              <p className={styles.usageEmpty}>{s.usagePopover.loading}</p>
            ) : (
              <p className={styles.usageEmpty}>{s.usagePopover.noData}</p>
            )}
          </section>
          )}
        </div>
      )}
    </div>
  );
}
