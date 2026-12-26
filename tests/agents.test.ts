import { afterEach, expect, test } from "bun:test";
import {
  BUILTIN_AGENTS,
  formatArgsLine,
  getCreateTargets,
  splitCreateTargets,
  getDefaultPermissionMode,
  getPermissionModes,
  getValidSourceFilters,
  isDesktopProfile,
  normalizeProfileSource,
  parseArgsLine,
  resetRegisteredAgents,
  setRegisteredAgents,
  slugifyAgentId,
  supportsStructuredSkillInput,
  type AgentDescriptor,
} from "../src/agents";
import { evaluateFirstRunOnboarding, hasAnyReadyCli } from "../src/onboarding";
import { loadSettings } from "../src/settings";
import { matchesSourceFilter } from "../src/sidebar";

afterEach(() => {
  resetRegisteredAgents();
});

test("内置双端描述符提供完整能力、权限模式与新建目标", () => {
  expect(BUILTIN_AGENTS.map((a) => a.id)).toEqual(["codex", "agy"]);
  expect(getPermissionModes("codex").map((m) => m.value)).toEqual([
    "read-only",
    "on-request",
    "auto",
    "full",
  ]);
  expect(getPermissionModes("agy").map((m) => m.value)).toEqual(["ask", "turbo"]);
  expect(getDefaultPermissionMode("codex")).toBe("read-only");
  expect(getDefaultPermissionMode("agy")).toBe("ask");

  expect(supportsStructuredSkillInput("codex")).toBe(true);
  expect(supportsStructuredSkillInput("agy")).toBe(false);

  expect(getCreateTargets()).toEqual([
    { agent: "codex", source: "codex_cli", channel: "cli", multipleTargets: false },
    { agent: "agy", source: "agy_cli", channel: "cli", multipleTargets: true },
    { agent: "agy", source: "agy_desktop", channel: "desktop", multipleTargets: true },
  ]);

  expect(isDesktopProfile("codex_desktop")).toBe(true);
  expect(isDesktopProfile("agy_desktop")).toBe(true);
  expect(isDesktopProfile("agy_cli")).toBe(false);
  expect(normalizeProfileSource("agy", "agy_app")).toBe("agy_desktop");
  expect(normalizeProfileSource("codex", undefined, "Codex Desktop")).toBe(
    "codex_desktop",
  );
});

test("注册第三家 Agent 后，设置、筛选、创建目标与引导判定自动适配无需硬编码", () => {
  const zcode: AgentDescriptor = {
    id: "zcode",
    name: "Zcode",
    icon: "command",
    defaultPermissionMode: "safe",
    permissionModes: [
      { value: "safe" },
      { value: "yolo", tone: "danger" },
    ],
    defaultSource: "zcode_cli",
    profiles: [
      {
        id: "zcode_cli",
        channel: "cli",
        canCreate: true,
        defaultCreate: true,
      },
      {
        id: "zcode_desktop",
        channel: "desktop",
        canCreate: true,
        defaultCreate: false,
      },
    ],
    cli: { login: "zcode login" },
    capabilities: {
      streaming: true,
      cancel: true,
      historyList: true,
      historyLoad: true,
      historyPagination: false,
      models: true,
      reasoningEffort: false,
      approvals: true,
      images: false,
      skills: false,
      structuredSkillInput: false,
      slashCommands: true,
      nativeSearch: false,
      quotaUsage: false,
      tokenStats: false,
      selfInstall: false,
      selfUpdate: false,
      supportsProfiles: true,
      needsHistoryCwdForStats: false,
    },
  };

  setRegisteredAgents([...BUILTIN_AGENTS, zcode]);

  expect(getCreateTargets().some((t) => t.source === "zcode_desktop")).toBe(true);
  expect(getValidSourceFilters().has("zcode")).toBe(true);
  expect(getValidSourceFilters().has("zcode_desktop")).toBe(true);
  expect(isDesktopProfile("zcode_desktop")).toBe(true);
  expect(
    matchesSourceFilter({ agent: "zcode", source: "zcode_desktop" }, "zcode"),
  ).toBe(true);
  expect(
    matchesSourceFilter(
      { agent: "zcode", source: "zcode_desktop" },
      "zcode_desktop",
    ),
  ).toBe(true);
  expect(
    matchesSourceFilter({ agent: "zcode", source: "zcode_desktop" }, "zcode_cli"),
  ).toBe(false);

  const settings = loadSettings(undefined);
  expect(settings.defaultPermissions.zcode).toBe("safe");

  const env = {
    codex: { agent: "codex", status: "ready" as const, source: "auto" as const, checkedAt: 1 },
    agy: { agent: "agy", status: "ready" as const, source: "auto" as const, checkedAt: 1 },
    zcode: { agent: "zcode", status: "not_found" as const, source: "auto" as const, checkedAt: 1 },
  };
  expect(hasAnyReadyCli(env)).toBe(true);
  expect(evaluateFirstRunOnboarding(env, false)).toBe("show");
});

test("自定义 ACP Agent 的 ID 规范化与启动参数解析往返正确", () => {
  expect(slugifyAgentId("My Custom Agent!")).toBe("my-custom-agent");
  expect(slugifyAgentId("  Zcode_01  ")).toBe("zcode_01");
  expect(parseArgsLine('acp --script "D:\\my agents\\run.mjs" --flag')).toEqual([
    "acp",
    "--script",
    "D:\\my agents\\run.mjs",
    "--flag",
  ]);
  expect(formatArgsLine(["acp", "D:\\my agents\\run.mjs"])).toBe(
    'acp "D:\\my agents\\run.mjs"',
  );
});

test("新对话展示当前和上一个来源，保持注册顺序并忽略失效来源", () => {
  const targets = getCreateTargets();
  const { primary, overflow } = splitCreateTargets(targets, "agy_desktop", "codex_cli");
  expect(primary.map((t) => t.source)).toEqual(["codex_cli", "agy_desktop"]);
  expect(overflow.map((t) => t.source)).toEqual(["agy_cli"]);
  expect(splitCreateTargets(targets.slice(0, 2), "agy_cli", "removed").overflow).toEqual([]);
});
