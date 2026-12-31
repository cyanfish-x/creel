import { expect, test } from "bun:test";
import { latestControl } from "../src/runtimeControl";
import snapshot from "./runtime-control.json";

test("重新订阅时按绑定恢复后台任务，不接受旧快照或其他会话", () => {
  const { binding } = snapshot;
  const restored = latestControl(binding, undefined, snapshot);
  expect(Object.keys(restored.control.tasks)).toHaveLength(3);
  expect(restored.control.approvals.permission).toEqual({ task: "a" });
  const newer = { ...snapshot, revision: 12, control: { ...snapshot.control, foreground: "auto" } };
  expect(latestControl(binding, restored, newer)).toBe(newer);
  expect(latestControl(binding, newer, restored)).toBe(newer);
  expect(latestControl(binding, newer, { ...newer })).toBe(newer);
  for (const other of [{ ...binding, generation: "new" }, { ...binding, sessionId: "other" }]) {
    expect(latestControl(other, newer, snapshot)).toBeUndefined();
    const first = { ...snapshot, binding: other, revision: 0 };
    expect(latestControl(other, newer, first)).toBe(first);
    expect(latestControl(other, first, newer)).toBe(first);
  }
});
