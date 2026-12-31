import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { receive, type Chat } from "../src/chat";
import {
  contextPercent,
  formatResetIn,
  formatTokens,
  toneForRemaining,
  toneForUsed,
} from "../src/usage";
import { en } from "../src/locales/en";
import { UsagePopover } from "../src/UsagePopover";

describe("usage helpers", () => {
  test("formats token counts concisely", () => {
    expect(formatTokens(0)).toBe("0");
    expect(formatTokens(850)).toBe("850");
    expect(formatTokens(16692)).toBe("16.7K");
    expect(formatTokens(258400)).toBe("258K");
    expect(formatTokens(1_000_000)).toBe("1M");
    expect(formatTokens(1_500_000)).toBe("1.5M");
  });

  test("computes context percent safely", () => {
    expect(contextPercent(undefined)).toBeUndefined();
    expect(contextPercent({ usedTokens: 100, updatedAt: 1 })).toBeUndefined();
    expect(
      contextPercent({ usedTokens: 71800, windowTokens: 512000, updatedAt: 1 }),
    ).toBe(14);
    expect(
      contextPercent({ usedTokens: 900, windowTokens: 500, updatedAt: 1 }),
    ).toBe(100);
  });

  test("formats reset countdowns and handles missing timestamps", () => {
    const now = 1_700_000_000_000;
    expect(formatResetIn(undefined, now)).toBeUndefined();
    expect(formatResetIn(1_700_000_000 - 10, now)).toBe(en.usage.resetsSoon);
    expect(formatResetIn(1_700_000_000 + 12 * 60, now)).toBe(
      en.usage.resetsInMins(12),
    );
    expect(
      formatResetIn(1_700_000_000 + 3 * 3600 + 38 * 60, now),
    ).toBe(en.usage.resetsInHours(3, 38));
    expect(
      formatResetIn(1_700_000_000 + 5 * 86400 + 13 * 3600, now),
    ).toBe(en.usage.resetsInDays(5, 13));
  });

  test("maps tones for used and remaining percentages", () => {
    expect(toneForUsed(14)).toBe("ok");
    expect(toneForUsed(70)).toBe("warn");
    expect(toneForUsed(90)).toBe("danger");
    expect(toneForRemaining(80)).toBe("ok");
    expect(toneForRemaining(30)).toBe("warn");
    expect(toneForRemaining(10)).toBe("danger");
  });
});

describe("chat receive usage events", () => {
  const baseChat = (): Chat[] => [
    {
      id: "c1",
      project: { id: 0, path: "D:/repo" },
      agent: "codex",
      draft: "",
      status: "生成中",
      turns: [{ question: "hi", reply: "", notice: "" }],
    },
  ];

  test("updates contextUsage without mutating turns", () => {
    const initial = baseChat();
    const next = receive(initial, "c1", 0, {
      contextUsage: {
        usedTokens: 21994,
        windowTokens: 258400,
        breakdown: { input: 21989, output: 5 },
        updatedAt: 123,
      },
    });
    expect(next[0].contextUsage?.usedTokens).toBe(21994);
    expect(next[0].contextUsage?.windowTokens).toBe(258400);
    expect(next[0].turns).toBe(initial[0].turns);
  });

  test("marks context compacted and keeps flag across follow-up usage update", () => {
    const withCtx = receive(baseChat(), "c1", 0, {
      contextUsage: { usedTokens: 1000, windowTokens: 10000, updatedAt: 1 },
    });
    const compacted = receive(withCtx, "c1", 0, { contextCompacted: true }, 2);
    expect(compacted[0].contextUsage?.compacted).toBe(true);
    expect(compacted[0].contextUsage?.usedTokens).toBe(1000);

    const afterUpdate = receive(compacted, "c1", 0, {
      contextUsage: { usedTokens: 600, windowTokens: 10000, updatedAt: 3 },
    });
    expect(afterUpdate[0].contextUsage?.compacted).toBe(true);
    expect(afterUpdate[0].contextUsage?.usedTokens).toBe(600);
  });

  test("ignores zero placeholder context update when positive usage exists", () => {
    const withCtx = receive(baseChat(), "c1", 0, {
      contextUsage: { usedTokens: 16692, windowTokens: 1048576, updatedAt: 1 },
    });
    const afterZero = receive(withCtx, "c1", 0, {
      contextUsage: { usedTokens: 0, windowTokens: 1048576, updatedAt: 2 },
    });
    expect(afterZero[0].contextUsage?.usedTokens).toBe(16692);
  });

  test("ignores rateLimits event in chat list state", () => {
    const initial = baseChat();
    const next = receive(initial, "c1", 0, {
      rateLimits: {
        agent: "codex",
        fetchedAt: 1,
        groups: [],
      },
    });
    expect(next).toBe(initial);
  });
});

describe("UsagePopover rendering", () => {
  test("renders empty state when no data yet", () => {
    const html = renderToStaticMarkup(
      <UsagePopover
        open={true}
        toggle={() => {}}
        onRefresh={() => {}}
      />,
    );
    expect(html).toContain(en.usagePopover.contextTitle);
    expect(html).toContain(en.usagePopover.emptyNew);
    expect(html).toContain(en.usagePopover.noData);
  });

  test("renders history empty hint when session has turns", () => {
    const html = renderToStaticMarkup(
      <UsagePopover
        open={true}
        hasHistory={true}
        toggle={() => {}}
        onRefresh={() => {}}
      />,
    );
    expect(html).toContain(en.usagePopover.emptyHistory);
  });

  test("renders context usage and usage groups cleanly", () => {
    const html = renderToStaticMarkup(
      <UsagePopover
        open={true}
        toggle={() => {}}
        contextUsage={{
          usedTokens: 16692,
          windowTokens: 1048576,
          breakdown: { input: 16670, output: 22, reasoning: 20 },
          compacted: true,
          updatedAt: 100,
        }}
        usage={{
          agent: "agy",
          fetchedAt: 100,
          groups: [
            {
              name: "Gemini Models",
              buckets: [
                {
                  id: "gemini-5h",
                  window: "5h",
                  label: "5h 限额",
                  remainingPercent: 75,
                },
              ],
            },
          ],
        }}
        onRefresh={() => {}}
      />,
    );
    expect(html).toContain(en.usagePopover.compacted);
    expect(html).toContain("16.7K / 1M tokens");
    expect(html).toContain(en.usagePopover.input);
    expect(html).toContain(en.usagePopover.reasoning);
    expect(html).toContain("Gemini Models");
    expect(html).toContain("5h limit");
    expect(html).toContain(en.usagePopover.remainingPct(75));
  });

  test("renders error state", () => {
    const html = renderToStaticMarkup(
      <UsagePopover
        open={true}
        toggle={() => {}}
        error="读取用量失败"
        onRefresh={() => {}}
      />,
    );
    expect(html).toContain("读取用量失败");
  });

  test("keeps cached usage visible when refresh fails", () => {
    const html = renderToStaticMarkup(
      <UsagePopover
        open={true}
        toggle={() => {}}
        now={1_700_000_000_000}
        usage={{
          agent: "codex",
          fetchedAt: 1,
          groups: [
            {
              name: "Codex",
              buckets: [
                {
                  id: "codex-5h",
                  window: "5h",
                  label: "5h 限额",
                  remainingPercent: 80,
                  resetsAt: 1_700_000_000 + 3600,
                },
              ],
            },
          ],
        }}
        error="网络超时"
        onRefresh={() => {}}
      />,
    );
    expect(html).toContain(en.usagePopover.refreshFailed("网络超时"));
    expect(html).toContain(en.usagePopover.remainingPct(80));
    expect(html).toContain(en.usage.resetsInHours(1, 0));
  });
});

test("ZCode separates MCP and weekly quota windows", () => {
  const html = renderToStaticMarkup(
    <UsagePopover open toggle={() => {}} onRefresh={() => {}} usage={{
      agent: "zcode-desktop", fetchedAt: 1,
      groups: [{ name: "Z.ai", buckets: [
        { id: "0", window: "mcp-monthly", label: "", remainingPercent: 90 },
        { id: "1", window: "weekly", label: "", remainingPercent: 62 },
      ] }],
    }} />,
  );
  expect(html).toContain(en.usage.windowMcpMonthly);
  expect(html).toContain(en.usage.windowWeekly);
  expect(html).toContain(en.usagePopover.remainingPct(62));
});
