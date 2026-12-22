import { expect, test } from "bun:test";
import {
  extractSelectedSkills,
  filterSlashCommands,
  findActiveSlash,
  type SlashCommand,
} from "../src/slashCommand";

const sample: SlashCommand[] = [
  {
    name: "api-review",
    displayName: "API 设计审查",
    description: "盘点公共 API",
    path: "D:\\skills\\api-review\\SKILL.md",
    scope: "user",
  },
  {
    name: "agent-skills:code-review-and-quality",
    description: "Multi-axis code review",
    path: "D:\\skills\\code-review\\SKILL.md",
    scope: "user",
  },
  {
    name: "compact",
    description: "Compact conversation history",
  },
];

test("findActiveSlash triggers at start or after whitespace only", () => {
  expect(findActiveSlash("/", 1)).toEqual({ from: 0, to: 1, query: "" });
  expect(findActiveSlash("/api", 4)).toEqual({ from: 0, to: 4, query: "api" });
  expect(findActiveSlash("先跑 /rev", 7)).toEqual({
    from: 3,
    to: 7,
    query: "rev",
  });
  expect(findActiveSlash("第一行\n/com", 8)).toEqual({
    from: 4,
    to: 8,
    query: "com",
  });

  // 路径、URL、分数不应触发
  expect(findActiveSlash("src/foo.ts", 7)).toBeNull();
  expect(findActiveSlash("https://a.com", 10)).toBeNull();
  expect(findActiveSlash("1/2", 3)).toBeNull();
  expect(findActiveSlash("/api 帮我看看", 9)).toBeNull();
});

test("filterSlashCommands ranks prefix matches first", () => {
  expect(filterSlashCommands(sample, "").map((c) => c.name)).toEqual([
    "api-review",
    "agent-skills:code-review-and-quality",
    "compact",
  ]);
  expect(filterSlashCommands(sample, "com").map((c) => c.name)).toEqual([
    "compact",
  ]);
  expect(filterSlashCommands(sample, "审查").map((c) => c.name)).toEqual([
    "api-review",
  ]);
});

test("extractSelectedSkills only returns Codex skills still present in text", () => {
  expect(
    extractSelectedSkills("/api-review 看看这个接口", sample),
  ).toEqual([{ name: "api-review", path: "D:\\skills\\api-review\\SKILL.md" }]);

  // 命名空间 skill
  expect(
    extractSelectedSkills(
      "请用 /agent-skills:code-review-and-quality 检查",
      sample,
    ),
  ).toEqual([
    {
      name: "agent-skills:code-review-and-quality",
      path: "D:\\skills\\code-review\\SKILL.md",
    },
  ]);

  // Agy 命令无 path，不会出现在 skills 数组
  expect(extractSelectedSkills("/compact", sample)).toEqual([]);

  // 用户删掉后不残留
  expect(extractSelectedSkills("/api-rev 看看", sample)).toEqual([]);
  expect(extractSelectedSkills("path/api-review", sample)).toEqual([]);
});
