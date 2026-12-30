import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nProvider } from "../src/i18n";
import { DEFAULT_SETTINGS } from "../src/settings";
import { SettingsDialog } from "../src/SettingsDialog";
import { settingsStyles } from "../src/settingsStyles";
import { TokenStatsPanel, TokenStatsSession } from "../src/TokenStatsPanel";
import tsStyles from "../src/tokenStats.module.css";
import {
  buildHeatmapWeeks,
  formatCount,
  formatPercent,
  formatTokensFull,
  formatUsd,
  type TokenHeatmapCell,
  type TokenStatsSnapshot,
} from "../src/tokenStats";

const sampleSnapshot: TokenStatsSnapshot = {
  period: "30d",
  sourceFilter: "all",
  scanning: false,
  progress: { scanned: 12, total: 12 },
  updatedAt: 1798034724050,
  fileCount: 12,
  summary: {
    totalTokens: 1_520_000,
    inputTokens: 320_000,
    cacheReadTokens: 1_080_000,
    cacheWriteTokens: 20_000,
    outputTokens: 100_000,
    reasoningTokens: 35_000,
    calls: 42,
    cacheHitRate: 0.7605,
    estimatedCostUsd: 2.345,
    pricedCalls: 40,
    unpricedCalls: 2,
  },
  series: [
    {
      key: "2026-12-22",
      label: "12-22",
      totalTokens: 600_000,
      inputTokens: 120_000,
      cacheReadTokens: 430_000,
      cacheWriteTokens: 10_000,
      outputTokens: 40_000,
      calls: 18,
      costUsd: 0.92,
    },
    {
      key: "2026-12-23",
      label: "12-23",
      totalTokens: 920_000,
      inputTokens: 200_000,
      cacheReadTokens: 650_000,
      cacheWriteTokens: 10_000,
      outputTokens: 60_000,
      calls: 24,
      costUsd: 1.425,
    },
  ],
  heatmap: [
    {
      date: "2026-12-21",
      weekday: 0,
      totalTokens: 0,
      calls: 0,
      costUsd: 0,
      level: 0,
    },
    {
      date: "2026-12-22",
      weekday: 1,
      totalTokens: 600_000,
      calls: 18,
      costUsd: 0.92,
      level: 2,
    },
    {
      date: "2026-12-23",
      weekday: 2,
      totalTokens: 920_000,
      calls: 24,
      costUsd: 1.425,
      level: 4,
    },
  ],
  bySource: [
    {
      id: "codex",
      totalTokens: 1_000_000,
      inputTokens: 200_000,
      cacheReadTokens: 720_000,
      cacheWriteTokens: 20_000,
      outputTokens: 60_000,
      reasoningTokens: 25_000,
      calls: 25,
      cacheHitRate: 0.766,
      costUsd: 1.75,
    },
    {
      id: "agy_app",
      totalTokens: 520_000,
      inputTokens: 120_000,
      cacheReadTokens: 360_000,
      cacheWriteTokens: 0,
      outputTokens: 40_000,
      reasoningTokens: 10_000,
      calls: 17,
      cacheHitRate: 0.75,
      costUsd: 0.595,
    },
  ],
  byModel: [
    {
      model: "gpt-6.2-sol",
      totalTokens: 1_000_000,
      inputTokens: 200_000,
      cacheReadTokens: 720_000,
      cacheWriteTokens: 20_000,
      outputTokens: 60_000,
      reasoningTokens: 25_000,
      calls: 25,
      cacheHitRate: 0.766,
      costUsd: 1.75,
      priced: true,
    },
  ],
  byProject: [
    {
      key: "d:\\dev_work\\creel",
      name: "creel",
      path: "D:\\dev_work\\creel",
      totalTokens: 1_000_000,
      inputTokens: 200_000,
      cacheReadTokens: 720_000,
      cacheWriteTokens: 20_000,
      outputTokens: 60_000,
      calls: 25,
      cacheHitRate: 0.766,
      costUsd: 1.75,
    },
  ],
};

describe("tokenStats formatting & heatmap layout", () => {
  test("formats USD, percentages, counts, and large token volumes", () => {
    expect(formatUsd(0)).toBe("$0.00");
    expect(formatUsd(0.0042)).toBe("$0.0042");
    expect(formatUsd(2.345)).toBe("$2.35");
    expect(formatUsd(123.45)).toBe("$123.5");
    expect(formatUsd(1520)).toBe("$1,520");

    expect(formatPercent(0)).toBe("0%");
    expect(formatPercent(0.056)).toBe("5.6%");
    expect(formatPercent(0.7605)).toBe("76%");
    expect(formatPercent(1.2)).toBe("100%");

    expect(formatCount(12345)).toBe("12,345");
    expect(formatTokensFull(1_500_000_000)).toBe("1.50B");
    expect(formatTokensFull(1_520_000)).toBe("1.5M");
  });

  test("groups heatmap cells into Mon..Sun week columns and defers adjacent month labels", () => {
    const cells: TokenHeatmapCell[] = [
      { date: "2026-11-29", weekday: 6, totalTokens: 10, calls: 1, costUsd: 0, level: 1 },
      { date: "2026-12-01", weekday: 1, totalTokens: 20, calls: 1, costUsd: 0, level: 2 },
      { date: "2026-12-07", weekday: 0, totalTokens: 30, calls: 1, costUsd: 0, level: 3 },
      { date: "2026-12-14", weekday: 0, totalTokens: 40, calls: 1, costUsd: 0, level: 4 },
    ];
    const weeks = buildHeatmapWeeks(cells);
    // 第 0 周 (11-29 Sun) 标 "11"；第 1 周 (12-01 Tue) 紧邻上一列月标暂缓；第 2 周 (12-07 Mon) 应补出 "12"
    expect(weeks.length).toBe(4);
    expect(weeks[0].cells[6]?.date).toBe("2026-11-29");
    expect(weeks[0].monthLabel).toBe("11");
    expect(weeks[1].monthLabel).toBeUndefined();
    expect(weeks[2].monthLabel).toBe("12");
    expect(weeks[3].monthLabel).toBeUndefined();
  });
});

describe("TokenStatsPanel & SettingsDialog integration", () => {
  test("renders KPI cards, trend chart, heatmap, and model breakdown", () => {
    const html = renderToStaticMarkup(
      <I18nProvider preference="zh-CN">
        <TokenStatsPanel active={true} initialData={sampleSnapshot} />
      </I18nProvider>,
    );
    expect(html).toContain('aria-label="数据来源筛选"');
    expect(html).toContain("全部来源");
    expect(html).toContain("1.5M");
    expect(html).toContain("76%");
    expect(html).toContain("$2.35");
    expect(html).toContain("gpt-6.2-sol");
    expect(html).toContain(tsStyles["ts-chart-svg"]);
    expect(html).toContain(`${tsStyles["ts-heat-cell"]} ${tsStyles["lv-4"]}`);
    expect(html).toContain("2 次调用的模型未匹配到参考单价");
  });

  function renderSession(session: TokenStatsSession) {
    return renderToStaticMarkup(
      <I18nProvider preference="zh-CN">
        <TokenStatsPanel active session={session} fetchStats={async () => sampleSnapshot} />
      </I18nProvider>,
    );
  }

  test("a cold first frame reserves the chart without reporting empty usage", () => {
    const html = renderSession(new TokenStatsSession());
    expect(html).toContain('aria-busy="true"');
    expect(html).toContain(tsStyles["ts-placeholder"]);
    expect(html).toContain(tsStyles["ts-chart-empty"]);
    expect(html).not.toContain("暂无 Token 记录");
    expect(html).not.toContain("$0.00");
  });

  test("a remount renders the matching snapshot synchronously, without stale scan state", () => {
    const session = new TokenStatsSession();
    session.save({ ...sampleSnapshot, scanning: true });
    session.filters = { period: "7d", sourceFilter: "codex" };
    expect(renderSession(session)).not.toContain("1.5M");
    session.save({ ...sampleSnapshot, ...session.filters, series: [] });
    session.breakdown = "source";
    expect(renderSession(session)).toContain("暂无 Token 记录");
    session.resetFilters();
    expect(session.breakdown).toBe("model");
    const html = renderSession(session);
    expect(html).toContain("1.5M");
    expect(html).toContain("ts-chart-svg");
    expect(html).not.toContain("ts-placeholder");
    expect(html).not.toContain("扫描中");
  });

  test("uses the standard settings dialog for token stats", () => {
    const html = renderToStaticMarkup(
      <I18nProvider preference="en">
        <SettingsDialog
          open={true}
          onClose={() => {}}
          settings={DEFAULT_SETTINGS}
          onChange={() => {}}
          initialSection="tokenStats"
        />
      </I18nProvider>,
    );
    expect(html).toContain(settingsStyles["settings-dialog"]);
    expect(html).toContain("Token Usage");
    expect(html).toContain("Data &amp; Storage");
  });
});
