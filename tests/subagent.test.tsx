import { describe, expect, it } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nProvider } from "../src/i18n";
import { Reply } from "../src/Reply";
import { OverviewPopover } from "../src/OverviewPopover";
import {
  activeTabId,
  closeTab,
  initialDockState,
  openSubAgentTab,
  visibleTabs,
} from "../src/dock";
import {
  applySubAgentEnvelope,
  applySubAgentOpen,
  canInspectSubAgent,
} from "../src/subagent";
import type { Chat, Turn } from "../src/chat";

describe("subagent right-panel dock & state reduction", () => {
  it("opens, deduplicates, scopes by parent chat, and closes subagent tabs", () => {
    const ctxA = { projectId: 1, chatId: "chat-a" };
    const ctxB = { projectId: 1, chatId: "chat-b" };
    let state = initialDockState();

    state = openSubAgentTab(state, ctxA, {
      agent: "codex",
      childId: "child-1",
      title: "Explore repo",
      taskId: "sub:child-1",
      model: "gpt-6.3-astra",
    });
    expect(visibleTabs(state, ctxA)).toHaveLength(1);
    expect(visibleTabs(state, ctxB)).toHaveLength(0);
    const tabId = activeTabId(state, ctxA);
    expect(tabId).toBe("subagent:1:chat-a:codex:child-1");

    // Re-opening same child updates title/metadata without duplicating
    state = openSubAgentTab(state, ctxA, {
      agent: "codex",
      childId: "child-1",
      title: "Explore auth module",
      effort: "high",
    });
    expect(visibleTabs(state, ctxA)).toHaveLength(1);
    expect(state.tabs[0].title).toBe("Explore auth module");
    expect(state.tabs[0].kind === "subagent" && state.tabs[0].payload.effort).toBe("high");

    // Closing removes it cleanly
    state = closeTab(state, ctxA, tabId!);
    expect(visibleTabs(state, ctxA)).toHaveLength(0);
    expect(activeTabId(state, ctxA)).toBeNull();
  });

  it("checks inspectability across supported and unsupported agents", () => {
    expect(canInspectSubAgent("codex", "th-1")).toBe(true);
    expect(canInspectSubAgent("zcode-desktop", "sess_subagent_1")).toBe(true);
    expect(canInspectSubAgent("agy", "conv-1")).toBe(true);
    expect(canInspectSubAgent("codex", "")).toBe(false);
    expect(canInspectSubAgent("codex", undefined)).toBe(false);
    expect(canInspectSubAgent("custom-acp", "conv-1")).toBe(false);
  });

  it("reduces live open snapshot, streaming deltas, activities, finish, and ignores stale seq", () => {
    let view = applySubAgentOpen({
      subscriptionId: "sub-view-1",
      live: true,
      status: "running",
      model: "gpt-6.3-astra",
      effort: "medium",
      seq: 0,
      turns: [
        {
          turnId: "t1",
          question: "Check tests",
          reply: "Starting ",
          notice: "",
          blocks: ["Starting "],
        },
      ],
    });
    expect(view.live).toBe(true);
    expect(view.turns).toHaveLength(1);
    expect(view.turns[0].reply).toBe("Starting ");

    // Ignore mismatched subscriptionId
    view = applySubAgentEnvelope(view, {
      subscriptionId: "other-sub",
      seq: 1,
      kind: "event",
      payload: { turnId: "t1", eventKind: "turnDelta", payload: { delta: "NOPE" } },
    });
    expect(view.turns[0].reply).toBe("Starting ");

    // Stream delta + activity + finish
    view = applySubAgentEnvelope(view, {
      subscriptionId: "sub-view-1",
      seq: 1,
      kind: "event",
      payload: {
        turnId: "t1",
        eventKind: "turnDelta",
        payload: { delta: "scan...", messageId: "m1" },
      },
    });
    view = applySubAgentEnvelope(view, {
      subscriptionId: "sub-view-1",
      seq: 2,
      kind: "event",
      payload: {
        turnId: "t1",
        eventKind: "turnActivity",
        payload: {
          activity: {
            id: "cmd-1",
            kind: "commandExecution",
            command: "bun test",
            status: "in_progress",
          },
        },
      },
    });
    // Duplicate/stale seq ignored
    view = applySubAgentEnvelope(view, {
      subscriptionId: "sub-view-1",
      seq: 2,
      kind: "event",
      payload: { turnId: "t1", eventKind: "turnDelta", payload: { delta: "DUP" } },
    });
    expect(view.turns[0].reply).toContain("scan...");
    expect(view.turns[0].reply).not.toContain("DUP");

    view = applySubAgentEnvelope(view, {
      subscriptionId: "sub-view-1",
      seq: 3,
      kind: "event",
      payload: { turnId: "t1", eventKind: "turnFinished", payload: { stopped: false, ended: 2000 } },
    });
    expect(view.live).toBe(false);
    expect(view.status).toBe("completed");
    expect(view.turns[0].outcome).toBe("completed");
    const cmdBlock = view.turns[0].blocks?.find(
      (b) => typeof b !== "string" && b.id === "cmd-1",
    );
    expect(typeof cmdBlock !== "string" && cmdBlock?.status).toBe("completed");

    // Snapshot replacement works (for ZCode V4 / Agy tail)
    view = applySubAgentEnvelope(view, {
      subscriptionId: "sub-view-1",
      seq: 4,
      kind: "snapshot",
      payload: {
        live: false,
        status: "completed",
        turns: [{ question: "Prompt", reply: "Full summary", notice: "", blocks: ["Full summary"] }],
      },
    });
    expect(view.turns).toHaveLength(1);
    expect(view.turns[0].reply).toBe("Full summary");
  });

  it("renders View process entry on inspectable subagent in Reply and OverviewPopover, and hides when childId missing", () => {
    const turnWithChild: Turn = {
      question: "Delegate work",
      reply: "",
      notice: "",
      blocks: [
        {
          id: "sub:th-1",
          kind: "subAgent",
          background: true,
          label: "Codebase Researcher",
          status: "in_progress",
          subAgent: { threadId: "th-1", role: "Codebase Researcher", state: "running" },
        },
        {
          id: "sub:no-id",
          kind: "subAgent",
          background: true,
          label: "Legacy Agent",
          status: "completed",
          subAgent: { role: "Legacy Agent", state: "completed" },
        },
      ],
    };
    const replyHtml = renderToStaticMarkup(
      <I18nProvider preference="en">
        <Reply
          agent="codex"
          turn={turnWithChild}
          onOpenSubAgent={() => {}}
        />
      </I18nProvider>,
    );
    const matches = replyHtml.match(/class="subAgentOpenBtn"/g) ?? [];
    expect(matches.length).toBe(1);

    const chat: Chat = {
      id: "chat-1",
      project: 0,
      agent: "codex",
      title: "Test",
      status: "",
      turns: [turnWithChild],
      historyState: "ready",
    };
    const overviewHtml = renderToStaticMarkup(
      <I18nProvider preference="en">
        <OverviewPopover
          open={true}
          setOpen={() => {}}
          onToggle={() => {}}
          chat={chat}
          gitStatus={null}
          noProject={false}
          canStopTurn={false}
          onStopTurn={() => {}}
          onOpenGit={() => {}}
          onOpenFiles={() => {}}
          onOpenTerminal={() => {}}
          onOpenSubAgent={() => {}}
          onLocateActivity={() => {}}
        />
      </I18nProvider>,
    );
    expect(overviewHtml).toContain("View process");
  });
});
