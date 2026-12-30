import { onboardingAgentSummary } from "../src/onboarding";
import { settingsStyles } from "../src/settingsStyles";
import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import {
  applyCliEnvUpdates,
  areBothCliUnavailable,
  cliInlineNotice,
  compareCliVersions,
  formatCliDetail,
  formatInstallMessage,
  formatLoginMessage,
  formatUpdateMessage,
  hasAnyCliUpdate,
  createVersionChecks,
  canStartUpdate,
  type CliLatestVersionMap,
  hasCliUpdate,
  initialCliEnvMap,
  installAltCommand,
  installCommand,
  isCliUnavailable,
  reduceInstallEvent,
  reduceLoginEvent,
  reduceUpdateEvent,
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

  test("preserves backend failure detail in login and update messages", () => {
    expect(
      formatLoginMessage(
        {
          phase: "failed",
          messageCode: "login_exited",
          message: 'Error: unexpected argument "login".',
        },
        en,
      ),
    ).toBe(
      `${en.cliLoginMessages.login_exited}: Error: unexpected argument "login".`,
    );

    expect(
      formatLoginMessage(
        {
          phase: "failed",
          messageCode: "login_unsupported",
          message: 'Error: unexpected argument "login".',
        },
        en,
      ),
    ).toBe(
      `${en.cliLoginMessages.login_unsupported}: Error: unexpected argument "login".`,
    );

    expect(
      formatLoginMessage(
        {
          phase: "failed",
          messageCode: "login_cancelled",
          message: "Sign-in cancelled",
        },
        en,
      ),
    ).toBe(en.cliLoginMessages.login_cancelled);

    let updateState = reduceUpdateEvent({}, { agent: "agy", phase: "running" }, 1000);
    expect(updateState.agy?.phase).toBe("running");
    expect(updateState.agy?.startedAt).toBe(1000);

    updateState = reduceUpdateEvent(
      updateState,
      { agent: "agy", phase: "running", line: "Downloading 10%" },
      2000,
    );
    updateState = reduceUpdateEvent(
      updateState,
      {
        agent: "agy",
        phase: "running",
        line: "Downloading 45%",
        replace: true,
      },
      3000,
    );
    updateState = reduceUpdateEvent(
      updateState,
      { agent: "agy", phase: "running", line: "Verifying checksum..." },
      4000,
    );
    expect(updateState.agy?.startedAt).toBe(1000);
    expect(updateState.agy?.lines).toEqual([
      "Downloading 45%",
      "Verifying checksum...",
    ]);
    expect(updateState.agy?.lastLine).toBe("Verifying checksum...");

    updateState = reduceUpdateEvent(updateState, {
      agent: "agy",
      phase: "failed",
      messageCode: "update_exited",
      message: "network unreachable",
    });
    expect(formatUpdateMessage(updateState.agy!, en)).toBe(
      `${en.cliUpdateMessages.update_exited}: network unreachable`,
    );
    expect(updateState.agy?.lines).toEqual([
      "Downloading 45%",
      "Verifying checksum...",
    ]);

    updateState = reduceUpdateEvent(updateState, {
      agent: "agy",
      phase: "completed",
    });
    expect(updateState.agy).toBeUndefined();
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
        cliChecking={true}
      />,
    );
    expect(html).toContain(en.cliStatus.checking);
    expect(html).toContain("cli-btn spinning");
    expect(html).not.toContain(en.cliStatus.not_found);
    expect(html).not.toContain("路径无效");
  });

  test("renders update action and fallback command when agy login is unsupported", () => {
    const cliEnv: CliEnvMap = {
      codex: {
        agent: "codex",
        status: "not_found",
        source: "auto",
        canUpdate: false,
        checkedAt: 1,
      },
      agy: {
        agent: "agy",
        status: "error",
        source: "auto",
        path: "C:\\Users\\demo\\AppData\\Local\\agy\\bin\\agy.exe",
        version: "1.5.15",
        detailCode: "login_unsupported",
        detail: 'Error: unexpected argument "login".',
        canUpdate: true,
        updateMethod: "cli",
        checkedAt: 2,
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
        onRecheckCli={() => {}}
        onPickCli={() => {}}
        onStartCliUpdate={() => {}}
        onCancelCliUpdate={() => {}}
      />,
    );
    expect(html).toContain(en.cliDetailCodes.login_unsupported);
    expect(html).toContain(en.cli.update);
    expect(html).toContain("agy update");

    const updatingHtml = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="cli"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        cliEnv={cliEnv}
        cliUpdate={{
          agy: {
            phase: "running",
            lines: ["Checking for updates...", "Downloading 52%"],
            lastLine: "Downloading 52%",
          },
        }}
        onRecheckCli={() => {}}
        onPickCli={() => {}}
        onStartCliUpdate={() => {}}
        onCancelCliUpdate={() => {}}
      />,
    );
    expect(updatingHtml).toContain(en.cli.updating);
    expect(updatingHtml).toContain(en.common.cancel);
    expect(updatingHtml).toContain("agy update");
    expect(updatingHtml).toContain("Checking for updates...");
    expect(updatingHtml).toContain("Downloading 52%");
    expect(updatingHtml).not.toContain("<details class=\"cli-update-log-details\"");
  });

  test("renders install action, official script, npm alternative, and install log for missing CLIs", () => {
    expect(installCommand("codex")).toContain("chatgpt.com/codex/install.ps1");
    expect(installCommand("agy")).toContain("antigravity.google/cli/install.ps1");
    expect(installAltCommand("codex")).toBe("npm install -g @openai/codex");
    expect(installAltCommand("agy")).toBeNull();

    let installState = reduceInstallEvent(
      {},
      { agent: "codex", phase: "running", line: "Downloading Codex..." },
      1000,
    );
    installState = reduceInstallEvent(installState, {
      agent: "codex",
      phase: "failed",
      message: "access denied",
    });
    expect(formatInstallMessage(installState.codex!, en)).toBe(
      `${en.cliInstallMessages.install_failed}: access denied`,
    );

    const cliEnv: CliEnvMap = {
      codex: {
        agent: "codex",
        status: "not_found",
        source: "auto",
        checkedAt: 1,
      },
      agy: {
        agent: "agy",
        status: "not_found",
        source: "auto",
        checkedAt: 2,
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
        cliInstall={{
          codex: {
            phase: "running",
            lines: ["Fetching script...", "Downloading Codex..."],
            lastLine: "Downloading Codex...",
          },
        }}
        onRecheckCli={() => {}}
        onPickCli={() => {}}
        onStartCliInstall={() => {}}
        onCancelCliInstall={() => {}}
      />,
    );
    expect(html).toContain(en.cli.install);
    expect(html).toContain(en.cli.installing);
    expect(html).toContain("Fetching script...");
    expect(html).toContain("Downloading Codex...");
    expect(html).toContain("chatgpt.com/codex/install.ps1");
    expect(html).toContain("npm install -g @openai/codex");
    expect(html).toContain("antigravity.google/cli/install.ps1");
  });

  test("caps streamed task log lines at MAX_UPDATE_LOG_LINES and preserves indent", () => {
    let state = reduceUpdateEvent({}, { agent: "agy", phase: "running" }, 100);
    state = reduceUpdateEvent(state, {
      agent: "agy",
      phase: "running",
      line: "  indented start",
    });
    expect(state.agy?.lines).toEqual(["  indented start"]);

    for (let i = 0; i < 510; i++) {
      state = reduceUpdateEvent(state, {
        agent: "agy",
        phase: "running",
        line: `line-${i}`,
      });
    }
    expect(state.agy?.lines?.length).toBe(500);
    expect(state.agy?.lines?.[0]).toBe("line-10");
    expect(state.agy?.lines?.[499]).toBe("line-509");
  });

  test("renders network proxy card in general section across system and manual modes", () => {
    const cliEnv = initialCliEnvMap();
    const systemHtml = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="general"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        cliEnv={cliEnv}
        proxyConfig={{
          mode: "system",
          systemProxy: "http://127.0.0.1:7890",
        }}
        onSaveProxy={() => {}}
      />,
    );
    expect(systemHtml).toContain(en.cli.proxyTitle);
    expect(systemHtml).toContain(
      en.cli.proxySystemDetected("http://127.0.0.1:7890"),
    );

    const manualHtml = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="general"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        cliEnv={cliEnv}
        proxyConfig={{
          mode: "manual",
          url: "http://127.0.0.1:7897",
        }}
        onSaveProxy={() => {}}
      />,
    );
    expect(manualHtml).toContain("http://127.0.0.1:7897");
    expect(manualHtml).toContain(en.cli.proxySave);
    expect(manualHtml).toContain(en.cli.proxyHint);

    const cliHtml = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="cli"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        cliEnv={cliEnv}
        proxyConfig={{ mode: "inherit" }}
        onSaveProxy={() => {}}
      />,
    );
    expect(cliHtml).not.toContain('data-cli-proxy="true"');
  });

  test("compares CLI versions and renders update pill, primary CTA, profiles, and nav dot", () => {
    expect(compareCliVersions("0.179.0", "0.180.0")).toBe(-1);
    expect(compareCliVersions("1.6.4", "1.6.4")).toBe(0);
    expect(compareCliVersions("1.10.0", "1.9.9")).toBe(1);
    expect(compareCliVersions("v1.6.4", "1.6.5")).toBe(-1);
    expect(compareCliVersions("bad", "1.0.0")).toBeNull();

    const cliEnv: CliEnvMap = {
      codex: {
        agent: "codex",
        status: "ready",
        source: "auto",
        path: "D:\\Tools\\codex.exe",
        version: "0.179.0",
        authSummary: "Signed in (ChatGPT)",
        canUpdate: true,
        updateMethod: "npm",
        installChannel: "npm",
        checkedAt: 10,
      },
      agy: {
        agent: "agy",
        status: "ready",
        source: "auto",
        path: "C:\\Users\\demo\\AppData\\Local\\agy\\bin\\agy.exe",
        version: "1.6.3",
        authSummary: "Signed in (Google OAuth)",
        canUpdate: true,
        updateMethod: "cli",
        checkedAt: 11,
      },
    };
    const latest = {
      codex: { latestVersion: "0.180.0", checkedAt: 20 },
      agy: { latestVersion: "1.6.4", checkedAt: 20 },
    };
    expect(hasCliUpdate(cliEnv.codex, latest)).toBe(true);
    expect(hasCliUpdate(cliEnv.agy, latest)).toBe(true);
    expect(hasAnyCliUpdate(cliEnv, latest)).toBe(true);
    expect(
      hasAnyCliUpdate(cliEnv, {
        codex: { latestVersion: "0.179.0", checkedAt: 20 },
        agy: { latestVersion: "1.6.3", checkedAt: 20 },
      }),
    ).toBe(false);

    const html = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="cli"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        cliEnv={cliEnv}
        cliLatestVersions={latest}
        onRecheckCli={() => {}}
        onStartCliUpdate={() => {}}
      />,
    );

    expect(html).toContain("https://github.com/openai/codex/releases");
    expect(html).toContain("https://antigravity.google/docs/changelog/?tab=cli");
    expect(html).toContain(en.cli.updateToVersion("0.180.0"));
    expect(html).not.toContain(en.cli.updateAvailableBadge("1.6.4"));
    expect(html).toContain(en.cli.runtime);
    expect(html).toContain(en.cli.moreActions);
    expect(html).toContain("v0.179.0");
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain(`${settingsStyles["cli-btn-mini"]} ${settingsStyles["cli-btn-accent"]}`);
    expect(html.indexOf("v0.179.0")).toBeLessThan(html.indexOf(en.cli.runtime));
    expect(html).toContain(en.cli.updateToVersion("1.6.4"));
    expect(html).toContain(en.cli.profilesLabel);
    expect(html).toContain(`${en.cli.profileCli} / ${en.cli.profileDesktop}`);
    expect(html).toContain(en.cli.channels.npm);
    expect(html).toContain(`class="${settingsStyles["update-dot"]}"`);

    for (const installChannel of ["desktop", "standalone", "external"] as const) {
      const managed = { ...cliEnv.codex, installChannel, canUpdate: false };
      const env = { ...cliEnv, codex: managed };
      const versions = { codex: latest.codex, agy: { ...latest.agy, latestVersion: "1.6.3" } };
      expect(hasAnyCliUpdate(env, versions)).toBe(false);
      const managedHtml = renderToStaticMarkup(
        <SettingsDialog open initialSection="cli" onClose={() => {}} settings={DEFAULT_SETTINGS}
          onChange={() => {}} cliEnv={env} cliLatestVersions={versions} />,
      );
      expect(managedHtml).toContain(en.cli.channels[installChannel]);
      expect(managedHtml).not.toContain("npm install");
      expect(managedHtml).not.toContain("0.180.0");
      expect(managedHtml).not.toContain(`class="${settingsStyles["update-dot"]}"`);
    }

    const upToDateHtml = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="cli"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        cliEnv={cliEnv}
        cliLatestVersions={{
          codex: { latestVersion: "0.179.0", checkedAt: 20 },
          agy: { latestVersion: "1.6.3", checkedAt: 20 },
        }}
        onRecheckCli={() => {}}
        onStartCliUpdate={() => {}}
      />,
    );
    expect(upToDateHtml).toContain(settingsStyles["cli-up-to-date"]);
    expect(upToDateHtml).toContain(en.cli.upToDate);
    expect(upToDateHtml).not.toContain(`>${en.cli.update}<`);
    expect(upToDateHtml).not.toContain(`class="${settingsStyles["update-dot"]}"`);
  });
});

test("desktop presence explains the CLI requirement without exposing raw probe errors", () => {
  const env = { agent: "agy", status: "not_found", source: "auto", checkedAt: 1,
    detailCode: "agy_desktop_only", detail: "raw probe error" } as const;
  expect(formatCliDetail(env)).toBe(en.cliDetailCodes.agy_desktop_only);
  expect(onboardingAgentSummary(env)).toBe(en.cliDetailCodes.agy_desktop_only);
  expect(formatUpdateMessage({ phase: "failed", messageCode: "update_version_mismatch",
    message: "1.2.2 / 1.2.3" })).toContain("1.2.2 / 1.2.3");
});

test("only a newer pinned npm release enables Codex update in either entry point", () => {
  const env = { agent: "codex", status: "error", source: "auto", path: "codex.exe", checkedAt: 0,
    version: "1.0.0", canUpdate: true, updateMethod: "npm", detailCode: "login_unsupported" } as const;
  expect(canStartUpdate(env)).toBe(false);
  for (const latestVersion of ["1.0.0", "1.1", "1.2.0-beta", "0.9.0"]) {
    expect(canStartUpdate(env, { latestVersion, checkedAt: 1 })).toBe(false);
  }
  expect(canStartUpdate(env, { latestVersion: "1.1.0", checkedAt: 1 })).toBe(true);
  expect(canStartUpdate({ ...env, agent: "agy", updateMethod: "cli" })).toBe(true);
});

test("version checks coalesce, drop stale replies and refresh when switching back to npm", async () => {
  const env = { ...initialCliEnvMap(), codex: { agent: "codex", path: "npm", status: "ready",
    source: "manual", canUpdate: true, updateMethod: "npm", checkedAt: 0 } } as const;
  const desktop = { ...env, codex: { ...env.codex, path: "desktop", canUpdate: false, updateMethod: "desktop" } } as const;
  const calls: string[][] = [];
  const published: CliLatestVersionMap[] = [];
  let finish!: (value: CliLatestVersionMap) => void;
  const check = createVersionChecks(async ids => {
    calls.push(ids);
    if (calls.length === 1) return new Promise<CliLatestVersionMap>(resolve => { finish = resolve; });
    return { codex: { latestVersion: "3", checkedAt: 3 } };
  }, value => published.push(value));
  const first = check(env);
  expect(check(env)).toBe(first);
  await Promise.resolve();
  const switched = check(desktop);
  finish({ codex: { latestVersion: "2", checkedAt: 2 } });
  await switched;
  expect(published.every(value => !value.codex)).toBe(true);
  await check(env);
  expect(calls).toEqual([["codex"], ["codex"]]);
  expect(published.at(-1)?.codex?.latestVersion).toBe("3");
});
