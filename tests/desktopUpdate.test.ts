import { expect, mock, test } from "bun:test";
import type { Update } from "@tauri-apps/plugin-updater";
import { createUpdater, scheduleChecks } from "../src/desktopUpdate";

test("延迟检查，六小时轮询并在退出时清理", () => {
  const run = mock(() => {});
  const timers = {
    setTimeout: mock(() => 1), setInterval: mock(() => 2),
    clearTimeout: mock(() => {}), clearInterval: mock(() => {}),
  };
  const stop = scheduleChecks(run, timers as unknown as Window & typeof globalThis);
  expect(run).not.toHaveBeenCalled();
  const [first, delay] = timers.setTimeout.mock.calls[0];
  expect(delay).toBe(10000);
  first();
  expect(run).toHaveBeenCalledTimes(1);
  expect(timers.setInterval).toHaveBeenCalledWith(run, 21600000);
  stop();
  expect(timers.clearTimeout).toHaveBeenCalledWith(1);
  expect(timers.clearInterval).toHaveBeenCalledWith(2);
});

test("静默失败保留状态，手动检查共用请求并显示错误", async () => {
  const probe = mock(async () => { throw new Error("offline"); });
  const updater = createUpdater(probe);
  await updater.check(true);
  expect(updater.snapshot().status).toBe("idle");
  const background = updater.check(true);
  expect(updater.check()).toBe(background);
  expect(updater.snapshot().status).toBe("checking");
  await background;
  expect(probe).toHaveBeenCalledTimes(2);
  expect(updater.snapshot().error).toBe("offline");
});

test("发现更新只提示，保留日志并避免并发安装", async () => {
  const close = mock(async () => {});
  const update = { version: "1.2.3", body: "说明", close } as unknown as Update;
  const apply = mock(async () => { throw new Error("invalid signature"); });
  const updater = createUpdater(async () => update, apply);
  updater.setVersion("1.2.2");
  await updater.check(true);
  expect(updater.snapshot()).toMatchObject({ status: "available", currentVersion: "1.2.2", notes: "说明" });
  expect(apply).not.toHaveBeenCalled();
  await Promise.all([updater.install(), updater.install()]);
  expect(apply).toHaveBeenCalledTimes(1);
  expect(close).toHaveBeenCalledTimes(1);
  expect(updater.snapshot().error).toBe("invalid signature");
});

test("退出后返回的更新句柄被释放", async () => {
  const close = mock(async () => {});
  const updater = createUpdater(async () => ({ close } as unknown as Update));
  const request = updater.check(true);
  updater.dispose();
  await request;
  expect(close).toHaveBeenCalledTimes(1);
  expect(updater.snapshot().status).toBe("idle");
});
