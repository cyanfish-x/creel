import { Icon } from "./Icon";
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
      className="usageRing"
      style={{ ["--ring-size" as string]: `${size}px` }}
      width={size}
      height={size}
      viewBox={`0 0 ${size} ${size}`}
      aria-hidden="true"
    >
      <circle
        className="usageRingTrack"
        cx={size / 2}
        cy={size / 2}
        r={r}
        fill="none"
        strokeWidth={stroke}
      />
      <circle
        className={`usageRingFill ${tone}`}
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
  usage,
  loading,
  error,
  now,
  onRefresh,
}: Props) {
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
      ? `上下文已用 ${ctxPct}%（点击查看用量）`
      : "查看上下文与用量";

  const freeTokens =
    contextUsage?.windowTokens != null
      ? Math.max(0, contextUsage.windowTokens - contextUsage.usedTokens)
      : undefined;
  const bd = contextUsage?.breakdown;

  return (
    <div className="usageWrap" onClick={(e) => e.stopPropagation()}>
      <button
        type="button"
        className="usageTrigger"
        title={triggerTitle}
        aria-label="上下文与用量"
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          toggle();
        }}
      >
        <Ring percent={triggerPct} size={14} stroke={1.7} tone={triggerTone} />
      </button>

      {open && (
        <div className="usagePopover" role="dialog" aria-label="上下文与用量">
          <section className="usageSection">
            <div className="usageHead">
              <span className="usageTitle">上下文窗口</span>
              {contextUsage?.compacted && (
                <span className="usageBadge">已压缩</span>
              )}
            </div>
            {contextUsage ? (
              <>
                <div className="usageStatRow">
                  <span className="usagePct">
                    {ctxPct != null ? `已用 ${ctxPct}%` : "已用"}
                  </span>
                  <span className="usageSub">
                    {contextUsage.windowTokens
                      ? `${formatTokens(contextUsage.usedTokens)} / ${formatTokens(contextUsage.windowTokens)} tokens`
                      : `${formatTokens(contextUsage.usedTokens)} tokens`}
                  </span>
                </div>
                {ctxPct != null && (
                  <div className="usageBar">
                    <div
                      className={`usageBarFill ${toneForUsed(ctxPct)}`}
                      style={{ width: `${ctxPct}%` }}
                    />
                  </div>
                )}
                <div className="usageList">
                  {bd?.input != null && (
                    <div className="usageDetailRow">
                      <span className="usageDetailLabel">
                        <span className="usageDot" />
                        输入
                      </span>
                      <span className="usageDetailValue">
                        {formatTokens(bd.input)}
                      </span>
                    </div>
                  )}
                  {bd?.cachedInput != null && bd.cachedInput > 0 && (
                    <div className="usageDetailRow">
                      <span className="usageDetailLabel">
                        <span className="usageDot muted" />
                        缓存命中
                      </span>
                      <span className="usageDetailValue">
                        {formatTokens(bd.cachedInput)}
                      </span>
                    </div>
                  )}
                  {bd?.output != null && bd.output > 0 && (
                    <div className="usageDetailRow">
                      <span className="usageDetailLabel">
                        <span className="usageDot muted" />
                        输出
                      </span>
                      <span className="usageDetailValue">
                        {formatTokens(bd.output)}
                      </span>
                    </div>
                  )}
                  {bd?.reasoning != null && bd.reasoning > 0 && (
                    <div className="usageDetailRow">
                      <span className="usageDetailLabel">
                        <span className="usageDot muted" />
                        推理
                      </span>
                      <span className="usageDetailValue">
                        {formatTokens(bd.reasoning)}
                      </span>
                    </div>
                  )}
                  {freeTokens != null && (
                    <div className="usageDetailRow">
                      <span className="usageDetailLabel">
                        <span className="usageDot hollow" />
                        剩余
                      </span>
                      <span className="usageDetailValue">
                        {formatTokens(freeTokens)}
                      </span>
                    </div>
                  )}
                </div>
              </>
            ) : (
              <p className="usageEmpty">
                {hasHistory
                  ? "暂无历史记录，续聊后更新"
                  : "发送消息后显示"}
              </p>
            )}
          </section>

          <section className="usageSection">
            <div className="usageHead">
              <span className="usageTitle">用量</span>
              <button
                type="button"
                className={`usageRefresh${loading ? " spinning" : ""}`}
                title="刷新用量"
                aria-label="刷新用量"
                disabled={loading}
                onClick={onRefresh}
              >
                <Icon name="refresh" />
              </button>
            </div>
            {error && (
              <p
                className={usage ? "usageError usageErrorInline" : "usageError"}
                role="alert"
              >
                {usage ? `刷新失败：${error}` : error}
              </p>
            )}
            {usage && usage.groups.length > 0 ? (
              usage.groups.map((group) => (
                <div className="usageGroup" key={group.name}>
                  <div className="usageGroupName">{group.name}</div>
                  {group.buckets.map((b) => {
                    const resetText = formatResetIn(b.resetsAt, now);
                    const tone = toneForRemaining(b.remainingPercent);
                    return (
                      <div className="usageBucket" key={b.id}>
                        <div className="usageBucketMeta">
                          <span className="usageBucketLabel">{b.label}</span>
                          {resetText && (
                            <span className="usageBucketReset">{resetText}</span>
                          )}
                        </div>
                        <div className="usageBucketRight">
                          <span>剩余 {b.remainingPercent}%</span>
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
              <p className="usageEmpty">正在读取用量…</p>
            ) : (
              <p className="usageEmpty">暂无可用用量数据</p>
            )}
          </section>
        </div>
      )}
    </div>
  );
}
