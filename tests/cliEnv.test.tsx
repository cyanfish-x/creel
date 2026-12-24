import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import {
  applyCliEnvUpdates,
  areBothCliUnavailable,
  cliInlineNotice,
  initialCliEnvMap,
  isCliUnavailable,
  reduceLoginEvent,
  shouldRefreshEnvOnError,
  statusLabel,
  type CliEnvMap,
} from "../src/cliEnv";
import { DEFAULT_SETTINGS } from "../src/settings";
import { en } from "../src/locales/en";
import { SettingsDialog } from "../src/SettingsDialog";

describe("cliEnv helpers", () => {
  test("initial checking state never triggers false unavailable warnings", () => {
    const map = initialCliEnvMap();
    expect(map.codex.status).toBe("checking");
    expect(map.agy.status).toBe("checking");
    expect(isCliUnavailable(map.codex)).toBe(false);
    expect(isCliUnavailable(map.agy)).toBe(false);
    expect(areBothCliUnavailable(map)).toBe(false);
    expect(cliInlineNotice(map.codex)).toBeNull();
    expect(statusLabel("checking")).toBe(en.cliStatus.checking);
  });

  test("single agent unavailable does not block the other", () => {
    const map = applyCliEnvUpdates(initialCliEnvMap(), [
      {
        agent: "codex",
        status: "ready",
        source: "auto",
        path: "C:\\bin\\codex.exe",
        version: "0.179.0",
        authSummary: "已登录（ChatGPT）",
        checkedAt: 1,
      },
      {
        agent: "agy",
        status: "not_logged_in",
        source: "auto",
        path: "C:\\bin\\agy.exe",
        version: "1.6.3",
        authSummary: "未登录",
        checkedAt: 2,
      },
    ]);

    expect(isCliUnavailable(map.codex)).toBe(false);
    expect(isCliUnavailable(map.agy)).toBe(true);
    expect(areBothCliUnavailable(map)).toBe(false);
    expect(cliInlineNotice(map.codex)).toBeNull();
    expect(cliInlineNotice(map.agy)).toEqual({
      text: en.cli.noticeNotLoggedIn("Antigravity"),
      action: "login",
    });
  });

  test("both unavailable is detected only after both resolve to failing states", () => {
    const partial = applyCliEnvUpdates(initialCliEnvMap(), [
      {
        agent: "codex",
        status: "not_found",
        source: "auto",
        checkedAt: 1,
      },
    ]);
    expect(areBothCliUnavailable(partial)).toBe(false);

    const both = applyCliEnvUpdates(partial, [
      {
        agent: "agy",
        status: "invalid_path",
        source: "manual",
        path: "D:\\missing\\agy.exe",
        checkedAt: 2,
      },
    ]);
    expect(areBothCliUnavailable(both)).toBe(true);
    expect(cliInlineNotice(both.agy)?.action).toBe("locate");
  });

  test("reduces login lifecycle events accurately", () => {
    let state = reduceLoginEvent(
      {},
      { agent: "codex", phase: "running", authUrl: "https://example.com/auth" },
    );
    expect(state.codex?.phase).toBe("running");
    expect(state.codex?.authUrl).toBe("https://example.com/auth");

    state = reduceLoginEvent(state, {
      agent: "codex",
      phase: "failed",
      message: "超时",
    });
    expect(state.codex?.phase).toBe("failed");
    expect(state.codex?.authUrl).toBe("https://example.com/auth");
    expect(state.codex?.message).toBe("超时");

    state = reduceLoginEvent(state, { agent: "codex", phase: "completed" });
    expect(state.codex).toBeUndefined();
  });

  test("matches missing-cli and auth errors for targeted refresh", () => {
    expect(
      shouldRefreshEnvOnError("[CREEL_ERR:CLI_NOT_FOUND:codex] Codex CLI not found"),
    ).toBe(true);
    expect(
      shouldRefreshEnvOnError("[CREEL_ERR:CLI_MANUAL_PATH_INVALID] Invalid path"),
    ).toBe(true);
    expect(shouldRefreshEnvOnError("401 Unauthorized")).toBe(true);
    expect(shouldRefreshEnvOnError("Transient network error")).toBe(false);
  });
});

describe("SettingsDialog CLI section", () => {
  test("supports initialSection=cli and renders both CLI cards with controls", () => {
    const cliEnv: CliEnvMap = {
      codex: {
        agent: "codex",
        status: "ready",
        source: "manual",
        path: "D:\\Tools\\codex.exe",
        version: "0.179.0",
        authSummary: "已登录（ChatGPT）",
        checkedAt: 10,
      },
      agy: {
        agent: "agy",
        status: "not_logged_in",
        source: "auto",
        path: "C:\\Users\\demo\\AppData\\Local\\agy\\bin\\agy.exe",
        version: "1.6.3",
        authSummary: "未登录",
        checkedAt: 11,
      },
    };
    const html = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="cli"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        cliEnv={cliEnv}
        cliLogin={{
          agy: {
            phase: "running",
            authUrl: "https://accounts.google.com/o/oauth2/v2/auth?state=xyz",
          },
        }}
        onRecheckCli={() => {}}
        onPickCli={() => {}}
        onClearCli={() => {}}
        onStartCliLogin={() => {}}
        onCancelCliLogin={() => {}}
      />,
    );

    expect(html).toContain(en.settings.nav.cli);
    expect(html).toContain(en.cli.sectionTitle);
    expect(html).toContain(en.cli.recheckAll);
    expect(html).toContain("D:\\Tools\\codex.exe");
    expect(html).toContain(en.cliSource.manual);
    expect(html).toContain(en.cli.restoreAuto);
    expect(html).toContain("0.179.0");
    expect(html).toContain("已登录（ChatGPT）");
    expect(html).toContain(en.cliSource.auto);
    expect(html).toContain(en.cli.waitingBrowser);
    expect(html).toContain(en.common.cancel);
    expect(html).toContain("https://accounts.google.com/o/oauth2/v2/auth?state=xyz");
    expect(html).toContain("agy login");
  });

  test("renders checking state cleanly without false alarms", () => {
    const html = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="cli"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        cliEnv={initialCliEnvMap()}
      />,
    );
    expect(html).toContain(en.cliStatus.checking);
    expect(html).not.toContain(en.cliStatus.not_found);
    expect(html).not.toContain("路径无效");
  });
});
