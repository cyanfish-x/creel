import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { initialCliEnvMap, type CliEnvMap } from "../src/cliEnv";
import {
  ONBOARDING_KEY,
  evaluateFirstRunOnboarding,
  hasAnyReadyCli,
  loadOnboardingCompleted,
  markOnboardingCompleted,
  onboardingAgentSummary,
} from "../src/onboarding";
import { en } from "../src/locales/en";
import { OnboardingDialog } from "../src/OnboardingDialog";

function memoryStorage(): Storage {
  const store = new Map<string, string>();
  return {
    get length() {
      return store.size;
    },
    clear() {
      store.clear();
    },
    getItem(key: string) {
      return store.get(key) ?? null;
    },
    key(index: number) {
      return [...store.keys()][index] ?? null;
    },
    removeItem(key: string) {
      store.delete(key);
    },
    setItem(key: string, value: string) {
      store.set(key, value);
    },
  };
}

describe("onboarding helpers", () => {
  test("persists completion state safely and tolerates invalid json", () => {
    const storage = memoryStorage();
    expect(loadOnboardingCompleted(storage)).toBe(false);

    storage.setItem(ONBOARDING_KEY, "{broken");
    expect(loadOnboardingCompleted(storage)).toBe(false);

    markOnboardingCompleted(storage);
    expect(loadOnboardingCompleted(storage)).toBe(true);
  });

  test("evaluates first-run decision cleanly without flashing", () => {
    const checking = initialCliEnvMap();
    expect(evaluateFirstRunOnboarding(checking, false)).toBe("pending");

    const partial: CliEnvMap = {
      codex: {
        agent: "codex",
        status: "ready",
        source: "auto",
        version: "0.179.0",
        authSummary: "已登录（ChatGPT）",
        checkedAt: 1,
      },
      agy: { agent: "agy", status: "checking" },
    };
    expect(evaluateFirstRunOnboarding(partial, false)).toBe("pending");

    const bothReady: CliEnvMap = {
      ...partial,
      agy: {
        agent: "agy",
        status: "ready",
        source: "auto",
        version: "1.6.3",
        authSummary: "已登录（Google OAuth）",
        checkedAt: 2,
      },
    };
    expect(evaluateFirstRunOnboarding(bothReady, false)).toBe("skip");

    const oneMissing: CliEnvMap = {
      ...partial,
      agy: {
        agent: "agy",
        status: "not_logged_in",
        source: "auto",
        version: "1.6.3",
        checkedAt: 3,
      },
    };
    expect(evaluateFirstRunOnboarding(oneMissing, false)).toBe("show");
    expect(evaluateFirstRunOnboarding(oneMissing, true)).toBe("skip");
  });

  test("formats concise per-agent summary lines", () => {
    expect(
      onboardingAgentSummary({
        agent: "codex",
        status: "ready",
        source: "auto",
        version: "0.179.0",
        authMethod: "chatgpt",
        authSummary: "Signed in (ChatGPT)",
        checkedAt: 1,
      }),
    ).toBe(`${en.authMethods.chatgpt} · v0.179.0`);
    expect(
      onboardingAgentSummary({
        agent: "agy",
        status: "not_logged_in",
        source: "auto",
        version: "1.6.3",
        checkedAt: 1,
      }),
    ).toBe(`${en.onboarding.notLoggedIn} · v1.6.3`);
    expect(
      onboardingAgentSummary({
        agent: "codex",
        status: "not_found",
        source: "auto",
        checkedAt: 1,
      }),
    ).toBe(en.onboarding.notFound);
  });
});

describe("OnboardingDialog rendering", () => {
  test("renders mixed ready + login-required agents with projects and storage", () => {
    const cliEnv: CliEnvMap = {
      codex: {
        agent: "codex",
        status: "ready",
        source: "auto",
        version: "0.179.0",
        authSummary: "已登录（ChatGPT）",
        checkedAt: 1,
      },
      agy: {
        agent: "agy",
        status: "not_logged_in",
        source: "auto",
        version: "1.6.3",
        checkedAt: 2,
      },
    };
    expect(hasAnyReadyCli(cliEnv)).toBe(true);

    const html = renderToStaticMarkup(
      <OnboardingDialog
        open={true}
        logoSrc="/logo.svg"
        cliEnv={cliEnv}
        cliChecking={false}
        cliLogin={{}}
        projectCount={3}
        storageStats={{
          dir: "C:\\Users\\demo\\AppData\\Roaming\\dev.cyanfish.creel\\attachments",
          isDefault: true,
          totalBytes: 1024,
          fileCount: 2,
          orphanBytes: 0,
          orphanCount: 0,
          maxTotalBytes: 524288000,
          maxAgeDays: 30,
        }}
        storageLoading={false}
        storageBusy={false}
        onRecheckCli={() => {}}
        onPickCli={() => {}}
        onClearCli={() => {}}
        onStartCliLogin={() => {}}
        onCancelCliLogin={() => {}}
        onPickProject={() => {}}
        onPickStorageDir={() => {}}
        onComplete={() => {}}
      />,
    );

    expect(html).toContain(en.onboarding.title);
    expect(html).toContain(`aria-label="${en.onboarding.recheckTitle}"`);
    expect(html).not.toContain("onboarding-recheck-bar");
    expect(html).toContain("已登录（ChatGPT） · v0.179.0");
    expect(html).toContain(en.cliStatus.ready);
    expect(html).toContain(`${en.onboarding.notLoggedIn} · v1.6.3`);
    expect(html).toContain(`>${en.cli.signIn}<`);
    expect(html).toContain(en.onboarding.projectsLoaded(3));
    expect(html).toContain(en.storageUi.changeLocation);
    expect(html).toContain(en.onboarding.startUsing);
  });

  test("allows skipping in clean environment when neither CLI is ready", () => {
    const cliEnv: CliEnvMap = {
      codex: { agent: "codex", status: "not_found", source: "auto", checkedAt: 1 },
      agy: { agent: "agy", status: "not_found", source: "auto", checkedAt: 1 },
    };
    expect(hasAnyReadyCli(cliEnv)).toBe(false);

    const html = renderToStaticMarkup(
      <OnboardingDialog
        open={true}
        logoSrc="/logo.svg"
        cliEnv={cliEnv}
        cliChecking={false}
        cliLogin={{}}
        projectCount={0}
        storageStats={null}
        storageLoading={false}
        storageBusy={false}
        onRecheckCli={() => {}}
        onPickCli={() => {}}
        onClearCli={() => {}}
        onStartCliLogin={() => {}}
        onCancelCliLogin={() => {}}
        onPickProject={() => {}}
        onPickStorageDir={() => {}}
        onComplete={() => {}}
      />,
    );

    expect(html).toContain(en.cli.locateFile);
    expect(html).toContain(en.onboarding.selectFolder);
    expect(html).toContain(en.onboarding.skipEnter);
  });
});
