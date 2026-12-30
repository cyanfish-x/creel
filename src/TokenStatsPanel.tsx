import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getAgentDescriptor } from "./agents";
import { Select } from "./Select";
import { Icon } from "./Icon";
import { useI18n } from "./i18n";
import {
  buildHeatmapWeeks,
  formatCount,
  formatPercent,
  formatTokensFull,
  formatUsd,
  getTokenStats,
  type StatsPeriod,
  type StatsSourceFilter,
  type TokenHeatmapCell,
  type TokenSeriesPoint,
  type TokenStatsProgress,
  type TokenStatsSnapshot,
  type TokenStatsUpdatedEvent,
} from "./tokenStats";
import styles from "./tokenStats.module.css";
import { settingsCx } from "./settingsStyles";

type BreakdownTab = "model" | "project" | "source";

const defaultFilters = { period: "30d", sourceFilter: "all" } as const;

// 设置页切换会卸载统计组件。快照随设置弹窗实例保留，筛选仅保留到关闭弹窗。
export class TokenStatsSession {
  filters: { period: StatsPeriod; sourceFilter: StatsSourceFilter } = defaultFilters;
  breakdown: BreakdownTab = "model";
  private snapshots = new Map<string, TokenStatsSnapshot>();

  resetFilters() {
    this.filters = defaultFilters;
    this.breakdown = "model";
  }

  read({ period, sourceFilter } = this.filters) {
    return this.snapshots.get(`${period}:${sourceFilter}`) ?? null;
  }

  save(snapshot: TokenStatsSnapshot) {
    this.snapshots.set(`${snapshot.period}:${snapshot.sourceFilter}`, snapshot);
  }
}

type Props = {
  session?: TokenStatsSession;
  active: boolean;
  initialData?: TokenStatsSnapshot | null;
  /** 可选注入数据加载器，用于测试或非 Tauri 预览 */
  fetchStats?: (params: {
    period: StatsPeriod;
    sourceFilter: StatsSourceFilter;
    refresh?: boolean;
  }) => Promise<TokenStatsSnapshot | null>;
};

export function TokenStatsPanel({ active, initialData = null, fetchStats, session }: Props) {
  const { strings } = useI18n();
  const ts = strings.settings.tokenStats;
  const loader = fetchStats ?? getTokenStats;

  const [store] = useState(() => session ?? new TokenStatsSession());
  const [{ period, sourceFilter }, setFilters] = useState(store.filters);
  const [breakdownTab, setBreakdown] = useState(store.breakdown);
  const [data, setData] = useState(() => initialData ?? store.read());
  const [scan, setScan] = useState<TokenStatsProgress | null>(
    initialData?.scanning ? initialData.progress : null,
  );
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState("");
  const [hoveredBar, setHoveredBar] = useState<number | null>(null);
  const [hoveredCell, setHoveredCell] = useState<TokenHeatmapCell | null>(null);

  const filterRef = useRef({ period, sourceFilter });
  filterRef.current = { period, sourceFilter };
  const reqSeqRef = useRef(0);

  function changeFilters(next: TokenStatsSession["filters"]) {
    if (next.period === period && next.sourceFilter === sourceFilter) return;
    ++reqSeqRef.current;
    store.filters = next;
    setFilters(next);
    setData(store.read(next));
    setHoveredBar(null);
    setHoveredCell(null);
    setRefreshing(false);
    setError("");
  }

  function setBreakdownTab(tab: BreakdownTab) {
    store.breakdown = tab;
    setBreakdown(tab);
  }

  const loadSnapshot = useCallback(
    async (nextPeriod: StatsPeriod, nextSource: StatsSourceFilter, refresh = false) => {
      const seq = ++reqSeqRef.current;
      if (refresh) setRefreshing(true);
      setError("");
      try {
        const res = await loader({
          period: nextPeriod,
          sourceFilter: nextSource,
          refresh,
        });
        if (seq !== reqSeqRef.current) return;
        if (res) {
          setScan(res.scanning ? res.progress : null);
          // 首次索引期间，空快照尚不能说明该时段没有记录。
          if (!res.scanning || res.fileCount > 0 || res.summary.calls > 0) {
            store.save(res);
            setData(res);
          }
        }
      } catch (err) {
        if (seq !== reqSeqRef.current) return;
        setScan(null);
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        if (seq === reqSeqRef.current) setRefreshing(false);
      }
    },
    [loader, store],
  );

  // 订阅后台低优先级扫描进度与 Agy 会话列表刷新事件
  useEffect(() => {
    if (!active || fetchStats || !isTauri()) return;
    let cancelled = false;
    const unlisteners: (() => void)[] = [];

    void listen("history-index-updated", () => {
      if (cancelled) return;
      const cur = filterRef.current;
      void loadSnapshot(cur.period, cur.sourceFilter, false);
    }).then(fn => {
      if (cancelled) fn();
      else unlisteners.push(fn);
    });

    void listen<TokenStatsUpdatedEvent>("token-stats-updated", (event) => {
      if (cancelled) return;
      const payload = event.payload;
      setScan(payload.scanning ? payload.progress : null);
      if (payload.scanning && !payload.hasNew) return;
      const cur = filterRef.current;
      void loadSnapshot(cur.period, cur.sourceFilter, false);
    }).then((fn) => {
      if (cancelled) fn();
      else unlisteners.push(fn);
    });

    void listen<{ agent?: string }>("sessions-updated", (event) => {
      const target = event.payload?.agent;
      if (
        cancelled ||
        !target ||
        !getAgentDescriptor(target)?.capabilities.needsHistoryCwdForStats
      ) {
        return;
      }
      const cur = filterRef.current;
      void loadSnapshot(cur.period, cur.sourceFilter, false);
    }).then((fn) => {
      if (cancelled) fn();
      else unlisteners.push(fn);
    });

    return () => {
      cancelled = true;
      for (const fn of unlisteners) fn();
    };
  }, [active, fetchStats, loadSnapshot]);

  // 切换到本页或筛选条件变更时拉取最新聚合；失活或卸载时取消在途回填
  useEffect(() => {
    if (!active) return;
    if (initialData && !fetchStats && !isTauri()) return;
    void loadSnapshot(period, sourceFilter, false);
    return () => {
      reqSeqRef.current += 1;
    };
  }, [active, period, sourceFilter, loadSnapshot, initialData, fetchStats]);

  const sourceLabel = useCallback(
    (id: string): string => {
      if (id === "zcode_desktop") return "ZCode";
      if (id === "codex") return ts.sources.codex;
      if (id === "agy_cli") return ts.sources.agyCli;
      if (id === "agy_app") return ts.sources.agyApp;
      if (id === "agy") return ts.sources.agyAll;
      return id;
    },
    [ts],
  );

  const weeks = useMemo(
    () => buildHeatmapWeeks(data?.heatmap ?? []),
    [data?.heatmap],
  );

  const series = data?.series ?? [];
  const maxBarTokens = useMemo(
    () => Math.max(1, ...series.map((p) => p.totalTokens)),
    [series],
  );

  const activePoint: TokenSeriesPoint | null =
    hoveredBar != null && series[hoveredBar] ? series[hoveredBar] : null;

  const pending = !data && !error;
  const busy = Boolean(scan) || refreshing || pending;
  const refreshTitle = scan
    ? scan.total > 0
      ? ts.scanningProgress(scan.scanned, scan.total)
      : ts.scanningInitial
    : ts.refresh;
  const summary = data?.summary;
  const totalTok = summary?.totalTokens ?? 0;
  const inputShare = totalTok > 0 ? ((summary?.inputTokens ?? 0) / totalTok) * 100 : 0;
  const cacheReadShare =
    totalTok > 0 ? ((summary?.cacheReadTokens ?? 0) / totalTok) * 100 : 0;
  const cacheWriteShare =
    totalTok > 0 ? ((summary?.cacheWriteTokens ?? 0) / totalTok) * 100 : 0;
  const outputShare = totalTok > 0 ? ((summary?.outputTokens ?? 0) / totalTok) * 100 : 0;

  const metrics = [
    {
      label: ts.kpi.totalTokens,
      value: summary && formatTokensFull(summary.totalTokens),
      detail: summary && ts.kpi.inOut(
        formatTokensFull(summary.inputTokens + summary.cacheReadTokens + summary.cacheWriteTokens),
        formatTokensFull(summary.outputTokens),
      ),
    },
    {
      label: ts.kpi.cacheHitRate,
      value: summary && formatPercent(summary.cacheHitRate),
      detail: summary && ts.kpi.cachedTokens(formatTokensFull(summary.cacheReadTokens)),
    },
    {
      label: ts.kpi.calls,
      value: summary && formatCount(summary.calls),
      detail: summary && (summary.reasoningTokens > 0
        ? ts.kpi.reasoningTokens(formatTokensFull(summary.reasoningTokens))
        : ts.kpi.filesIndexed(data?.fileCount ?? 0)),
    },
    {
      label: ts.kpi.estimatedCost,
      value: summary && formatUsd(summary.estimatedCostUsd),
      detail: summary && ts.kpi.costReference,
      title: ts.kpi.costDisclaimer,
    },
  ];

  const periodOptions: { id: StatsPeriod; label: string }[] = [
    { id: "today", label: ts.periods.today },
    { id: "7d", label: ts.periods.d7 },
    { id: "30d", label: ts.periods.d30 },
    { id: "all", label: ts.periods.all },
  ];

  const sourceOptions: { value: StatsSourceFilter; label: string }[] = [
    { value: "all", label: ts.sources.all },
    { value: "zcode_desktop", label: "ZCode" },
    { value: "codex", label: ts.sources.codex },
    { value: "agy", label: ts.sources.agyAll },
    { value: "agy_cli", label: ts.sources.agyCli },
    { value: "agy_app", label: ts.sources.agyApp },
  ];

  const isDesktop = Boolean(fetchStats || initialData) || isTauri();
  if (!isDesktop) {
    return (
      <div className={settingsCx("settings-card", styles["ts-empty-card"])}>
        <p>{ts.desktopOnly}</p>
      </div>
    );
  }

  return (
    <div className={styles["ts-root"]} aria-busy={pending}>
      {/* 顶部控制条 */}
      <div className={styles["ts-toolbar"]}>
        <div className="ts-seg" role="tablist" aria-label={ts.periodAria}>
          {periodOptions.map((opt) => (
            <button
              key={opt.id}
              type="button"
              role="tab"
              aria-selected={period === opt.id}
              className={period === opt.id ? "ts-seg-btn active" : "ts-seg-btn"}
              onClick={() => {
                changeFilters({ period: opt.id, sourceFilter });
              }}
            >
              {opt.label}
            </button>
          ))}
        </div>

        <div className={styles["ts-toolbar-right"]}>
          <Select
            label={ts.sourceAria}
            value={sourceFilter}
            options={sourceOptions}
            onChange={(value) => {
              changeFilters({ period, sourceFilter: value as StatsSourceFilter });
            }}
          />

          <button
            type="button"
            className={settingsCx("cli-btn", styles["ts-refresh-btn"], (scan || refreshing) && "spinning")}
            disabled={busy}
            title={refreshTitle}
            onClick={() => void loadSnapshot(period, sourceFilter, true)}
          >
            <Icon name="refresh" />
            <span>{scan ? ts.scanningShort : ts.refresh}</span>
          </button>
        </div>
      </div>

      {error && (
        <div className={settingsCx("cli-inline-alert")} role="alert">
          {error}
        </div>
      )}

      {/* 总览 4 指标卡 */}
      <div className={styles["ts-kpi-grid"]}>
        {metrics.map(({ label, value, detail, title }) => (
          <div key={label} className={settingsCx("settings-card", styles["ts-kpi"])}>
            <span className={styles["ts-kpi-label"]}>{label}</span>
            <strong className={styles["ts-kpi-value"]}>
              {pending ? <span className={styles["ts-placeholder"]} /> : value ?? "—"}
            </strong>
            <span className={styles["ts-kpi-sub"]} title={title ?? detail}>
              {pending ? <span className={styles["ts-placeholder"]} /> : detail}
            </span>
          </div>
        ))}
      </div>

      {/* Token 构成条 */}
      <div className={settingsCx("settings-card", styles["ts-section-card"])}>
        <div className={styles["ts-card-head"]}>
          <h4>{ts.composition.title}</h4>
          <span className={styles["ts-muted-meta"]}>
            {!data ? null : totalTok > 0
              ? `${formatCount(totalTok)} tokens`
              : ts.noDataInRange}
          </span>
        </div>
        <div className={styles["ts-stack-bar"]} aria-hidden="true">
          {inputShare > 0 && (
            <div
              className={`${styles["ts-stack-seg"]} ${styles["seg-input"]}`}
              style={{ width: `${Math.max(inputShare, 0.8)}%` }}
            />
          )}
          {cacheReadShare > 0 && (
            <div
              className={`${styles["ts-stack-seg"]} ${styles["seg-cache-read"]}`}
              style={{ width: `${Math.max(cacheReadShare, 0.8)}%` }}
            />
          )}
          {cacheWriteShare > 0 && (
            <div
              className={`${styles["ts-stack-seg"]} ${styles["seg-cache-write"]}`}
              style={{ width: `${Math.max(cacheWriteShare, 0.8)}%` }}
            />
          )}
          {outputShare > 0 && (
            <div
              className={`${styles["ts-stack-seg"]} ${styles["seg-output"]}`}
              style={{ width: `${Math.max(outputShare, 0.8)}%` }}
            />
          )}
        </div>
        <div className={styles["ts-legend"]}>
          {pending && <span className={styles["ts-placeholder"]} />}
          {summary && (
            <>
              <span className={styles["ts-legend-item"]}>
                <i className={`${styles["ts-dot"]} ${styles["seg-input"]}`} />
                <span>{ts.composition.input}</span>
                <strong>{formatTokensFull(summary.inputTokens)}</strong>
              </span>
              <span className={styles["ts-legend-item"]}>
                <i className={`${styles["ts-dot"]} ${styles["seg-cache-read"]}`} />
                <span>{ts.composition.cacheRead}</span>
                <strong>{formatTokensFull(summary.cacheReadTokens)}</strong>
              </span>
              {summary.cacheWriteTokens > 0 && (
                <span className={styles["ts-legend-item"]}>
                  <i className={`${styles["ts-dot"]} ${styles["seg-cache-write"]}`} />
                  <span>{ts.composition.cacheWrite}</span>
                  <strong>{formatTokensFull(summary.cacheWriteTokens)}</strong>
                </span>
              )}
              <span className={styles["ts-legend-item"]}>
                <i className={`${styles["ts-dot"]} ${styles["seg-output"]}`} />
                <span>{ts.composition.output}</span>
                <strong>{formatTokensFull(summary.outputTokens)}</strong>
              </span>
              {summary.reasoningTokens > 0 && (
                <span className={`${styles["ts-legend-item"]} ${styles["ts-legend-note"]}`}>
                  <span>{ts.composition.reasoningIncluded}</span>
                  <strong>{formatTokensFull(summary.reasoningTokens)}</strong>
                </span>
              )}
            </>
          )}
        </div>
      </div>

      {/* 时间趋势柱状图 */}
      <div className={settingsCx("settings-card", styles["ts-section-card"])}>
        <div className={styles["ts-card-head"]}>
          <h4>{ts.trend.title}</h4>
          <span className={`${styles["ts-muted-meta"]} ${styles["ts-hover-readout"]}`}>
            {!data ? null : activePoint
              ? ts.trend.pointDetail(
                  activePoint.key,
                  formatTokensFull(activePoint.totalTokens),
                  formatCount(activePoint.calls),
                  formatUsd(activePoint.costUsd),
                )
              : ts.trend.peak(formatTokensFull(maxBarTokens > 1 ? maxBarTokens : 0))}
          </span>
        </div>

        {series.length > 0 ? (
          <div className={styles["ts-chart-wrap"]} onMouseLeave={() => setHoveredBar(null)}>
            <svg
              className={styles["ts-chart-svg"]}
              viewBox={`0 0 ${Math.max(series.length * 22, 240)} 112`}
              preserveAspectRatio="none"
              role="img"
              aria-label={ts.trend.title}
            >
              <line x1="0" y1="28" x2="100%" y2="28" className={styles["ts-grid-line"]} vectorEffect="non-scaling-stroke" />
              <line x1="0" y1="68" x2="100%" y2="68" className={styles["ts-grid-line"]} vectorEffect="non-scaling-stroke" />
              <line x1="0" y1="108" x2="100%" y2="108" className={styles["ts-grid-line"]} vectorEffect="non-scaling-stroke" />
              {series.map((pt, i) => {
                const slotW = Math.max(series.length * 22, 240) / series.length;
                const barW = Math.max(3, Math.min(18, slotW * 0.66));
                const x = i * slotW + (slotW - barW) / 2;
                const totalH =
                  pt.totalTokens > 0
                    ? Math.max(3, (pt.totalTokens / maxBarTokens) * 98)
                    : 0;
                const cacheH =
                  pt.totalTokens > 0
                    ? (pt.cacheReadTokens / pt.totalTokens) * totalH
                    : 0;
                const outH =
                  pt.totalTokens > 0
                    ? (pt.outputTokens / pt.totalTokens) * totalH
                    : 0;
                const inH = Math.max(0, totalH - cacheH - outH);
                const yBase = 108;
                const isHover = hoveredBar === i;
                return (
                  <g
                    key={pt.key}
                    tabIndex={0}
                    role="graphics-symbol"
                    aria-label={ts.trend.pointDetail(
                      pt.key,
                      formatTokensFull(pt.totalTokens),
                      formatCount(pt.calls),
                      formatUsd(pt.costUsd),
                    )}
                    className={isHover ? `${styles["ts-bar-group"]} ${styles.hovered}` : styles["ts-bar-group"]}
                    onMouseEnter={() => setHoveredBar(i)}
                    onFocus={() => setHoveredBar(i)}
                  >
                    <rect
                      x={i * slotW}
                      y={0}
                      width={slotW}
                      height={112}
                      className={styles["ts-bar-hit"]}
                    />
                    {totalH > 0 && (
                      <>
                        {/* 底部：缓存命中 */}
                        {cacheH > 0 && (
                          <rect
                            x={x}
                            y={yBase - cacheH}
                            width={barW}
                            height={cacheH}
                            rx={1.5}
                            className={styles["ts-bar-cache"]}
                          />
                        )}
                        {/* 中间：净输入 + 缓存写 */}
                        {inH > 0 && (
                          <rect
                            x={x}
                            y={yBase - cacheH - inH}
                            width={barW}
                            height={inH}
                            rx={1.5}
                            className={styles["ts-bar-input"]}
                          />
                        )}
                        {/* 顶部：输出 */}
                        {outH > 0 && (
                          <rect
                            x={x}
                            y={yBase - totalH}
                            width={barW}
                            height={outH}
                            rx={1.5}
                            className={styles["ts-bar-output"]}
                          />
                        )}
                      </>
                    )}
                  </g>
                );
              })}
            </svg>
            <div className={styles["ts-chart-axis"]}>
              <span>{series[0]?.label}</span>
              {series.length > 4 && (
                <span>{series[Math.floor(series.length / 2)]?.label}</span>
              )}
              <span>{series[series.length - 1]?.label}</span>
            </div>
          </div>
        ) : (
          <div className={styles["ts-chart-empty"]}>
            {data ? ts.noDataInRange : pending && <span className={styles["ts-placeholder"]} aria-label={strings.common.loading} />}
          </div>
        )}
      </div>

      {/* 每日消耗热力图（GitHub 风格近 36 周） */}
      <div className={settingsCx("settings-card", styles["ts-section-card"])}>
        <div className={styles["ts-card-head"]}>
          <h4>{ts.heatmap.title}</h4>
          <span className={`${styles["ts-muted-meta"]} ${styles["ts-hover-readout"]}`}>
            {hoveredCell
              ? ts.heatmap.cellDetail(
                  hoveredCell.date,
                  formatTokensFull(hoveredCell.totalTokens),
                  formatCount(hoveredCell.calls),
                  formatUsd(hoveredCell.costUsd),
                )
              : ts.heatmap.subtitle}
          </span>
        </div>

        <div
          className={styles["ts-heatmap-wrap"]}
          onMouseLeave={() => setHoveredCell(null)}
        >
          <div className={styles["ts-heatmap-weekdays"]} aria-hidden="true">
            <span>{ts.heatmap.mon}</span>
            <span />
            <span>{ts.heatmap.wed}</span>
            <span />
            <span>{ts.heatmap.fri}</span>
            <span />
            <span />
          </div>
          <div className={styles["ts-heatmap-cols"]}>
            {pending && <div className={styles["ts-heat-placeholder"]} />}
            {weeks.map((week, wi) => (
              <div className={styles["ts-heatmap-col"]} key={wi}>
                <span className={styles["ts-heatmap-month"]}>
                  {week.monthLabel ? ts.heatmap.month(week.monthLabel) : ""}
                </span>
                {week.cells.map((cell, di) =>
                  cell ? (
                    <button
                      key={cell.date}
                      type="button"
                      className={`${styles["ts-heat-cell"]} ${styles[`lv-${cell.level}`]}`}
                      aria-label={`${cell.date}: ${formatTokensFull(cell.totalTokens)}`}
                      onMouseEnter={() => setHoveredCell(cell)}
                      onFocus={() => setHoveredCell(cell)}
                    />
                  ) : (
                    <span key={di} className={`${styles["ts-heat-cell"]} ${styles["ts-heat-empty"]}`} aria-hidden="true" />
                  ),
                )}
              </div>
            ))}
          </div>
        </div>
        <div className={styles["ts-heatmap-foot"]}>
          <span>{ts.heatmap.less}</span>
          <i className={`${styles["ts-heat-swatch"]} ${styles["lv-0"]}`} />
          <i className={`${styles["ts-heat-swatch"]} ${styles["lv-1"]}`} />
          <i className={`${styles["ts-heat-swatch"]} ${styles["lv-2"]}`} />
          <i className={`${styles["ts-heat-swatch"]} ${styles["lv-3"]}`} />
          <i className={`${styles["ts-heat-swatch"]} ${styles["lv-4"]}`} />
          <span>{ts.heatmap.more}</span>
        </div>
      </div>

      {/* 多维排行：按模型 / 按项目 / 按来源 */}
      <div className={settingsCx("settings-card", styles["ts-section-card"])}>
        <div className={styles["ts-card-head"]}>
          <div className="ts-seg ts-seg-sm" role="tablist" aria-label={ts.breakdown.title}>
            <button
              type="button"
              role="tab"
              aria-selected={breakdownTab === "model"}
              className={breakdownTab === "model" ? "ts-seg-btn active" : "ts-seg-btn"}
              onClick={() => setBreakdownTab("model")}
            >
              {ts.breakdown.byModel}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={breakdownTab === "project"}
              className={breakdownTab === "project" ? "ts-seg-btn active" : "ts-seg-btn"}
              onClick={() => setBreakdownTab("project")}
            >
              {ts.breakdown.byProject}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={breakdownTab === "source"}
              className={breakdownTab === "source" ? "ts-seg-btn active" : "ts-seg-btn"}
              onClick={() => setBreakdownTab("source")}
            >
              {ts.breakdown.bySource}
            </button>
          </div>
          <span className={styles["ts-muted-meta"]}>{ts.breakdown.columnsHint}</span>
        </div>

        {pending && (
          <div className={styles["ts-rank-list"]} aria-hidden="true">
            <span className={styles["ts-placeholder"]} />
            <span className={styles["ts-placeholder"]} />
            <span className={styles["ts-placeholder"]} />
          </div>
        )}
        {data && breakdownTab === "model" && (
          <div className={styles["ts-rank-list"]}>
            {(data?.byModel ?? []).length === 0 ? (
              <div className={styles["ts-empty-inline"]}>{ts.noDataInRange}</div>
            ) : (
              (data?.byModel ?? []).map((row) => {
                const pct =
                  totalTok > 0 ? Math.min(100, (row.totalTokens / totalTok) * 100) : 0;
                return (
                  <div className={styles["ts-rank-row"]} key={row.model}>
                    <div className={styles["ts-rank-main"]}>
                      <span className={styles["ts-rank-name"]} title={row.model}>
                        {row.model === "unknown" ? strings.common.unknown : row.model}
                      </span>
                      <span className={styles["ts-rank-meta"]}>
                        {formatCount(row.calls)} · {ts.breakdown.cacheShort}{" "}
                        {formatPercent(row.cacheHitRate)}
                      </span>
                    </div>
                    <div className={styles["ts-rank-bar-track"]}>
                      <div
                        className={styles["ts-rank-bar-fill"]}
                        style={{ width: `${Math.max(pct, 1.5)}%` }}
                      />
                    </div>
                    <div className={styles["ts-rank-nums"]}>
                      <strong>{formatTokensFull(row.totalTokens)}</strong>
                      <span>{row.priced ? formatUsd(row.costUsd) : "—"}</span>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        )}

        {data && breakdownTab === "project" && (
          <div className={styles["ts-rank-list"]}>
            {(data?.byProject ?? []).length === 0 ? (
              <div className={styles["ts-empty-inline"]}>{ts.noDataInRange}</div>
            ) : (
              (data?.byProject ?? []).map((row) => {
                const pct =
                  totalTok > 0 ? Math.min(100, (row.totalTokens / totalTok) * 100) : 0;
                const displayName =
                  row.key === "__unassigned__" || !row.name
                    ? ts.breakdown.unassignedProject
                    : row.name;
                return (
                  <div className={styles["ts-rank-row"]} key={row.key}>
                    <div className={styles["ts-rank-main"]}>
                      <span className={styles["ts-rank-name"]} title={row.path || displayName}>
                        {displayName}
                      </span>
                      <span className={styles["ts-rank-meta"]} title={row.path}>
                        {row.path ? row.path : formatCount(row.calls)}
                      </span>
                    </div>
                    <div className={styles["ts-rank-bar-track"]}>
                      <div
                        className={styles["ts-rank-bar-fill"]}
                        style={{ width: `${Math.max(pct, 1.5)}%` }}
                      />
                    </div>
                    <div className={styles["ts-rank-nums"]}>
                      <strong>{formatTokensFull(row.totalTokens)}</strong>
                      <span>{row.priced === false ? "—" : formatUsd(row.costUsd)}</span>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        )}

        {data && breakdownTab === "source" && (
          <div className={styles["ts-rank-list"]}>
            {(data?.bySource ?? []).length === 0 ? (
              <div className={styles["ts-empty-inline"]}>{ts.noDataInRange}</div>
            ) : (
              (data?.bySource ?? []).map((row) => {
                const pct =
                  totalTok > 0 ? Math.min(100, (row.totalTokens / totalTok) * 100) : 0;
                return (
                  <div className={styles["ts-rank-row"]} key={row.id}>
                    <div className={styles["ts-rank-main"]}>
                      <span className={styles["ts-rank-name"]}>{sourceLabel(row.id)}</span>
                      <span className={styles["ts-rank-meta"]}>
                        {formatCount(row.calls)} · {ts.breakdown.cacheShort}{" "}
                        {formatPercent(row.cacheHitRate)}
                      </span>
                    </div>
                    <div className={styles["ts-rank-bar-track"]}>
                      <div
                        className={styles["ts-rank-bar-fill"]}
                        style={{ width: `${Math.max(pct, 1.5)}%` }}
                      />
                    </div>
                    <div className={styles["ts-rank-nums"]}>
                      <strong>{formatTokensFull(row.totalTokens)}</strong>
                      <span>{row.priced === false ? "—" : formatUsd(row.costUsd)}</span>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        )}
      </div>

      <p className={styles["ts-footnote"]}>
        {ts.footnote}
        {summary && summary.unpricedCalls > 0
          ? ` ${ts.unpricedNote(summary.unpricedCalls)}`
          : ""}
      </p>
    </div>
  );
}
