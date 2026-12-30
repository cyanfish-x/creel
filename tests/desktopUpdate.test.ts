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

test("代理变更后安装会用新代理重新检查，同版本继续安装、新版本暂停待确认", async () => {
  let proxy: string | undefined = "http://127.0.0.1:7890";
  const closeOld = mock(async () => {});
  const closeNew = mock(async () => {});
  const closeNext = mock(async () => {});
  const oldUpdate = { version: "1.2.3", body: "旧", close: closeOld } as unknown as Update;
  const newUpdate = { version: "1.2.3", body: "新代理", close: closeNew } as unknown as Update;
  const nextUpdate = { version: "1.2.4", body: "新版", close: closeNext } as unknown as Update;
  const seenProxies: Array<string | undefined> = [];
  let nextResult: Update = oldUpdate;
  const probe = mock(async (p?: string) => {
    seenProxies.push(p);
    return nextResult;
  });
  const apply = mock(async () => {});
  const updater = createUpdater(probe, apply, async () => proxy);

  await updater.check(true);
  expect(updater.snapshot().status).toBe("available");
  proxy = "http://127.0.0.1:7891";
  nextResult = newUpdate;
  await updater.install();
  expect(seenProxies).toEqual(["http://127.0.0.1:7890", "http://127.0.0.1:7891"]);
  expect(closeOld).toHaveBeenCalledTimes(1);
  expect(apply).toHaveBeenCalledTimes(1);
  expect(apply.mock.calls[0][0]).toBe(newUpdate);
  expect(closeNew).toHaveBeenCalledTimes(1);

  // 若重查发现版本已变化，回到 available 让用户确认而不擅自安装
  nextResult = newUpdate;
  await updater.check(true);
  proxy = undefined;
  nextResult = nextUpdate;
  await updater.install();
  expect(apply).toHaveBeenCalledTimes(1);
  expect(updater.snapshot()).toMatchObject({ status: "available", version: "1.2.4", notes: "新版" });
  expect(closeNext).not.toHaveBeenCalled();
});
