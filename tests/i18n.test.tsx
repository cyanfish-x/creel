import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { chatHistory, chatTitle, type Chat, type Turn } from "../src/chat";
import {
  formatAuthSummary,
  formatCliDetail,
  formatLoginMessage,
  shouldRefreshEnvOnError,
  type CliEnvStatus,
} from "../src/cliEnv";
import {
  extractErrorCode,
  formatError,
  makeCodedError,
} from "../src/errors";
import {
  I18nProvider,
  LOCALES,
  resolveLocale,
  sanitizeLocalePreference,
  useI18n,
  type LocaleEntry,
} from "../src/i18n";
import { en } from "../src/locales/en";
import { zhCN } from "../src/locales/zh-CN";
import { Reply } from "../src/Reply";
import {
  DEFAULT_SETTINGS,
  SETTINGS_KEY,
  loadSettings,
  saveSettings,
} from "../src/settings";
import { matchPermissionVisibility } from "../src/SettingsDialog";
import { formatSessionTime } from "../src/sidebar";

function makeMemoryStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (k: string) => map.get(k) ?? null,
    key: (i: number) => [...map.keys()][i] ?? null,
    removeItem: (k: string) => void map.delete(k),
    setItem: (k: string, v: string) => void map.set(k, v),
  };
}

describe("i18n locale resolution & persistence", () => {
  test("resolveLocale follows explicit preference or matches system languages", () => {
    expect(resolveLocale("en", ["zh-CN"])).toBe("en");
    expect(resolveLocale("zh-CN", ["en-US"])).toBe("zh-CN");
    expect(resolveLocale("auto", ["zh-CN", "en-US"])).toBe("zh-CN");
    expect(resolveLocale("auto", ["zh_Hans_CN"])).toBe("zh-CN");
    expect(resolveLocale("auto", ["ja-JP", "en-US"])).toBe("en");
    expect(resolveLocale("auto", ["fr-FR"])).toBe("en");
    expect(resolveLocale("auto", [])).toBe("en");
  });

  test("resolveLocale uses longest-prefix matching for regional variants", () => {
    const customLocales: LocaleEntry[] = [
      { id: "en", nativeName: "English", matchPrefixes: ["en"] },
      { id: "zh-CN", nativeName: "简体中文", matchPrefixes: ["zh"] },
      // Simulate a regional variant registered after the broader `zh` prefix
      { id: "en", nativeName: "TraditionalMock", matchPrefixes: ["zh-tw"] },
    ];
    expect(resolveLocale("auto", ["zh-TW"], customLocales)).toBe("en");
    expect(resolveLocale("auto", ["zh-CN"], customLocales)).toBe("zh-CN");
  });

  test("sanitizeLocalePreference falls back to auto on invalid values", () => {
    expect(sanitizeLocalePreference("auto")).toBe("auto");
    expect(sanitizeLocalePreference("en")).toBe("en");
    expect(sanitizeLocalePreference("zh-CN")).toBe("zh-CN");
    expect(sanitizeLocalePreference("fr-FR")).toBe("auto");
    expect(sanitizeLocalePreference(null)).toBe("auto");
    expect(sanitizeLocalePreference(123)).toBe("auto");
  });

  test("Settings.locale persists and remains backwards-compatible with legacy records", () => {
    const storage = makeMemoryStorage();
    // Legacy v1 record without locale field
    storage.setItem(
      SETTINGS_KEY,
      JSON.stringify({
        defaultPermissions: { codex: "on-request", agy: "turbo" },
        defaultModels: { codex: { model: "gpt-5" } },
      }),
    );
    expect(loadSettings(storage)).toEqual({
      locale: "auto",
      defaultPermissions: { codex: "on-request", agy: "turbo" },
      defaultModels: { codex: { model: "gpt-5" } },
    });

    // Save explicit locale
    saveSettings(
      { ...DEFAULT_SETTINGS, locale: "en" },
      storage,
    );
    expect(loadSettings(storage).locale).toBe("en");

    // Invalid locale falls back to auto without dropping valid permissions
    storage.setItem(
      SETTINGS_KEY,
      JSON.stringify({
        locale: "invalid-lang",
        defaultPermissions: { codex: "auto", agy: "ask" },
      }),
    );
    expect(loadSettings(storage)).toEqual({
      locale: "auto",
      defaultPermissions: { codex: "auto", agy: "ask" },
      defaultModels: {},
    });
  });

  test("I18nContext defaults to English without Provider and switches inside Provider", () => {
    function Probe() {
      const { locale, strings } = useI18n();
      return `${locale}:${strings.settings.nav.general}`;
    }
    expect(renderToStaticMarkup(<Probe />)).toBe("en:General");
    expect(
      renderToStaticMarkup(
        <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
          <Probe />
        </I18nProvider>,
      ),
    ).toBe("zh-CN:通用");
  });

  test("all registered locales share identical top-level section keys", () => {
    expect(Object.keys(LOCALES["zh-CN"]).sort()).toEqual(
      Object.keys(LOCALES.en).sort(),
    );
    expect(Object.keys(zhCN.errors).sort()).toEqual(
      Object.keys(en.errors).sort(),
    );
  });
});

describe("coded error extraction & formatting", () => {
  test("extracts known code and optional argument across string and Error inputs", () => {
    expect(extractErrorCode("[CREEL_ERR:GIT_STALE] Repo changed")).toEqual({
      code: "GIT_STALE",
      rawCode: "GIT_STALE",
      fallback: "Repo changed",
    });

    const err = makeCodedError("MODEL_UNAVAILABLE", "Unavailable", "openai/gpt-5.2");
    expect(extractErrorCode(err)).toEqual({
      code: "MODEL_UNAVAILABLE",
      rawCode: "MODEL_UNAVAILABLE",
      arg: "openai/gpt-5.2",
      fallback: "Unavailable",
    });

    expect(
      extractErrorCode("Error: [CREEL_ERR:CLI_SCRIPT_UNSUPPORTED:ps1] Script"),
    ).toEqual({
      code: "CLI_SCRIPT_UNSUPPORTED",
      rawCode: "CLI_SCRIPT_UNSUPPORTED",
      arg: "ps1",
      fallback: "Script",
    });
  });

  test("formats known error codes per locale and strips unknown headers gracefully", () => {
    const raw = "[CREEL_ERR:CLI_NOT_FOUND:codex] Codex CLI not found";
    expect(formatError(raw, en.errors)).toContain("Codex CLI not found");
    expect(formatError(raw, zhCN.errors)).toContain("找不到 Codex");

    const modelErr = makeCodedError("MODEL_UNAVAILABLE", "Missing", "provider/model-v1");
    expect(formatError(modelErr, en.errors)).toBe(
      "Model unavailable: provider/model-v1",
    );
    expect(formatError(modelErr, zhCN.errors)).toBe(
      "当前模型不可用：provider/model-v1",
    );

    const configErr = "[CREEL_ERR:CLI_MODEL_CONFIG_UNAVAILABLE:agy] agy failed";
    expect(formatError(configErr, en.errors)).toContain(
      "Antigravity failed to load model configuration",
    );
    expect(formatError(configErr, zhCN.errors)).toContain(
      "Antigravity 未能获取模型配置",
    );

    expect(formatError("[CREEL_ERR:FUTURE_CODE] Some English detail", zhCN.errors)).toBe(
      "Some English detail",
    );
    expect(formatError(new Error("Plain system failure"), zhCN.errors)).toBe(
      "Plain system failure",
    );
  });
});

describe("chat, sidebar, cliEnv, Reply, and permission search localization", () => {
  test("chatTitle, chatHistory, and formatSessionTime localize fallbacks", () => {
    const project = { id: 1, path: "D:\\demo" };
    const untitledRemote: Chat = {
      id: "r1",
      agent: "codex",
      project,
      nativeId: "native-1",
      turns: [],
      draft: "",
      status: "",
    };
    const imageOnly: Chat = {
      id: "i1",
      agent: "agy",
      project,
      turns: [
        {
          question: "",
          reply: "",
          notice: "",
          images: [{ id: "img1", name: "a.png", path: "a.png", mime: "image/png", size: 1, width: 1, height: 1 }],
        },
      ],
      draft: "",
      status: "",
    };
    const draft: Chat = {
      id: "d1",
      agent: "codex",
      project,
      turns: [],
      draft: "",
      status: "",
    };

    expect(chatTitle(untitledRemote, en)).toBe(en.chat.untitled);
    expect(chatTitle(untitledRemote, zhCN)).toBe(zhCN.chat.untitled);
    expect(chatTitle(imageOnly, en)).toBe(en.chat.imageChat);
    expect(chatTitle(imageOnly, zhCN)).toBe(zhCN.chat.imageChat);
    expect(chatTitle(draft, en)).toBe(en.chat.newChat);
    expect(chatTitle(draft, zhCN)).toBe(zhCN.chat.newChat);

    expect(chatHistory([untitledRemote, imageOnly, draft], zhCN.chat.untitled, zhCN)).toEqual([
      untitledRemote,
    ]);
    expect(chatHistory([untitledRemote, imageOnly, draft], en.chat.imageChat, en)).toEqual([
      imageOnly,
    ]);

    const now = Date.UTC(2026, 11, 24, 12, 0, 0);
    expect(formatSessionTime(now - 10_000, now, undefined, en)).toBe(en.sidebar.justNow);
    expect(formatSessionTime(now - 10_000, now, undefined, zhCN)).toBe(zhCN.sidebar.justNow);
  });

  test("Reply renders declined, approval_denied, grantRoot, truncated, and noticeCode in en and zh-CN", () => {
    const turn: Turn = {
      question: "Run script",
      reply: "",
      notice: "",
      noticeCode: "approval_denied",
      blocks: [
        {
          id: "op1",
          kind: "commandExecution",
          label: "echo hi",
          status: "declined",
          truncated: true,
          detail: "tail line",
        },
        {
          id: "op2",
          kind: "approval_denied",
          status: "denied",
        },
        {
          id: "ap1",
          kind: "approval",
          approval: {
            id: "a1",
            titleKey: "file_change",
            title: "Allow file changes",
            grantRoot: "D:\\repo\\src",
            options: [
              { id: "allow", kind: "allow_once", label: "Allow once", tone: "allow" },
              { id: "deny", kind: "reject_once", label: "Decline", tone: "deny" },
            ],
          },
        },
      ],
    };

    const enHtml = renderToStaticMarkup(
      <I18nProvider preference="en" onChangePreference={() => {}}>
        <Reply turn={turn} status="" />
      </I18nProvider>,
    );
    expect(enHtml).toContain(en.activityStatuses.declined);
    expect(enHtml).toContain(en.activityKinds.approval_denied);
    expect(enHtml).toContain(en.approval.grantRoot("D:\\repo\\src"));
    expect(enHtml).toContain(en.chat.truncatedTail);
    expect(enHtml).toContain(en.chat.approvalDeniedNotice);

    const zhHtml = renderToStaticMarkup(
      <I18nProvider preference="zh-CN" onChangePreference={() => {}}>
        <Reply turn={turn} status="" />
      </I18nProvider>,
    );
    expect(zhHtml).toContain(zhCN.activityStatuses.declined);
    expect(zhHtml).toContain(zhCN.activityKinds.approval_denied);
    expect(zhHtml).toContain(zhCN.approval.grantRoot("D:\\repo\\src"));
    expect(zhHtml).toContain(zhCN.chat.truncatedTail);
    expect(zhHtml).toContain(zhCN.chat.approvalDeniedNotice);
  });

  test("cliEnv formatting helpers localize auth methods, details, and login messages", () => {
    const base: CliEnvStatus = {
      agent: "codex",
      status: "ready",
      source: "auto",
      checkedAt: 1,
    };
    expect(formatAuthSummary({ ...base, status: "not_logged_in" }, en)).toBe(
      en.cliAuth.notLoggedIn,
    );
    expect(formatAuthSummary({ ...base, status: "not_logged_in" }, zhCN)).toBe(
      zhCN.cliAuth.notLoggedIn,
    );
    for (const method of ["chatgpt", "api_key", "google_oauth", "unknown"] as const) {
      expect(formatAuthSummary({ ...base, authMethod: method }, en)).toBe(
        en.authMethods[method],
      );
      expect(formatAuthSummary({ ...base, authMethod: method }, zhCN)).toBe(
        zhCN.authMethods[method],
      );
    }

    expect(
      formatCliDetail(
        { ...base, status: "error", detailCode: "version_check_failed", detail: "exit 1" },
        zhCN,
      ),
    ).toBe(`${zhCN.cliDetailCodes.version_check_failed}: exit 1`);
    expect(
      formatCliDetail(
        { ...base, status: "not_found", detailCode: "cli_not_found", detail: "C:\\bin\\codex.exe" },
        en,
      ),
    ).toBe(en.cliDetailCodes.cli_not_found);

    expect(
      formatLoginMessage({ phase: "cancelled", messageCode: "login_cancelled" }, en),
    ).toBe(en.cliLoginMessages.login_cancelled);
    expect(
      formatLoginMessage({ phase: "failed", messageCode: "login_timeout" }, zhCN),
    ).toBe(zhCN.cliLoginMessages.login_timeout);
  });

  test("shouldRefreshEnvOnError handles Error instances and coded CLI errors", () => {
    expect(
      shouldRefreshEnvOnError(makeCodedError("CLI_DISCONNECTED", "Disconnected", "codex")),
    ).toBe(true);
    expect(
      shouldRefreshEnvOnError(makeCodedError("CLI_TIMEOUT", "Timed out")),
    ).toBe(true);
    expect(
      shouldRefreshEnvOnError(makeCodedError("GIT_STALE", "Repo changed")),
    ).toBe(false);
    expect(shouldRefreshEnvOnError(new Error("Invalid API key"))).toBe(true);
    expect(shouldRefreshEnvOnError(new Error("Disk full"))).toBe(false);
  });

  test("matchPermissionVisibility avoids false hiding on short queries", () => {
    expect(matchPermissionVisibility("", true)).toEqual({ showCodex: true, showAgy: true });
    expect(matchPermissionVisibility("re", true)).toEqual({ showCodex: true, showAgy: true });
    expect(matchPermissionVisibility("a", true)).toEqual({ showCodex: true, showAgy: true });
    expect(matchPermissionVisibility("permission", true)).toEqual({ showCodex: true, showAgy: true });
    expect(matchPermissionVisibility("批", true)).toEqual({ showCodex: true, showAgy: true });
    expect(matchPermissionVisibility("legacy", true)).toEqual({ showCodex: true, showAgy: true });
    expect(matchPermissionVisibility("read", true)).toEqual({ showCodex: true, showAgy: false });
    expect(matchPermissionVisibility("codex", true)).toEqual({ showCodex: true, showAgy: false });
    expect(matchPermissionVisibility("只读", true)).toEqual({ showCodex: true, showAgy: false });
    expect(matchPermissionVisibility("agy", true)).toEqual({ showCodex: false, showAgy: true });
    expect(matchPermissionVisibility("turbo", true)).toEqual({ showCodex: false, showAgy: true });
    expect(matchPermissionVisibility("tur", true)).toEqual({ showCodex: false, showAgy: true });
  });
});
