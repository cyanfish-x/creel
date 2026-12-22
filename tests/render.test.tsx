import { test, expect } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { Reply } from "../src/Reply";
import { selectModel } from "../src/models";
import { receive, type Chat, type Event } from "../src/chat";

function stream(events: Event[]) {
  let chats: Chat[] = [
    {
      agent: "codex",
      id: "a",
      project: { id: 1, path: "demo" },
      draft: "",
      status: "生成中",
      turns: [{ question: "", reply: "", notice: "" }],
    },
  ];
  for (const e of events) chats = receive(chats, "a", 0, e);
  return chats[0].turns[0];
}

test("流式 Markdown 保留段落、表格对齐、路径、加粗与围栏，不执行 HTML 或远程图片", () => {
  const turn = stream([
    { delta: "检查 `G:\\下载`\n\n|类别|数量|\n|---|---:|\n|**合" },
    {
      delta:
        "计**|41|\n\n```ts\n1 < 2\n```\n\n<script>alert(1)</script>\n\n![图](https://invalid.example/test)",
    },
  ]);
  const html = renderToStaticMarkup(<Reply turn={turn} />);
  for (const expected of [
    "<table>",
    "<strong>合计</strong>",
    "text-align:right",
    "<code>G:\\下载</code>",
    "1 &lt; 2",
  ])
    expect(html).toContain(expected);
  expect(html).not.toMatch(/<script|<img/);
});
test("工具增量按 ID 原位更新，不能拼接前后两条正文", () => {
  const turn = stream([
    { delta: "开始" },
    { activity: { id: "a", label: "分析", status: "pending" } },
    { delta: "之后" },
    { activity: { id: "a", status: "completed", detail: "结果" } },
    { boundary: true },
    { delta: "完成" },
  ]);
  expect(turn.blocks).toEqual([
    "开始",
    { id: "a", label: "分析", status: "completed", detail: "结果" },
    "之后",
    "完成",
  ]);
  expect(turn.reply).toBe("开始\n\n之后\n\n完成");
});
test("切换模型时不沿用不支持的档位，无档位时不传 effort", () => {
  const data = {
    model: "a",
    models: [
      { value: "a", levels: [{ value: "high" }] },
      { value: "b", levels: [{ value: "low" }] },
      { value: "c", levels: [], effort: "low" },
    ],
    levels: [],
    effort: "high",
  };
  expect(selectModel(data, "b").effort).toBe("low");
  expect(selectModel(data, "c").effort).toBeUndefined();
  expect(() => selectModel(data, "missing")).toThrow();
  expect(data.effort).toBe("high");
});
