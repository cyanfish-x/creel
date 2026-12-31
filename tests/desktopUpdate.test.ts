import { expect, mock, test } from "bun:test";
import type { Update } from "@tauri-apps/plugin-updater";
import { createUpdater, scheduleChecks, STALE_CHECK_MS } from "../src/desktopUpdate";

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

test("发现更新只保存元数据并立即释放句柄，安装前重新检查并避免并发安装", async () => {
  const close = mock(async () => {});
  const update = { version: "1.2.3", body: "说明", close } as unknown as Update;
  const apply = mock(async () => { throw new Error("invalid signature"); });
  const probe = mock(async () => update);
  const updater = createUpdater(probe, apply);
  updater.setVersion("1.2.2");
  await updater.check(true);
  expect(updater.snapshot()).toMatchObject({ status: "available", currentVersion: "1.2.2", notes: "说明" });
  expect(close).toHaveBeenCalledTimes(1);
  expect(apply).not.toHaveBeenCalled();
  await Promise.all([updater.install(), updater.install()]);
  expect(probe).toHaveBeenCalledTimes(2);
  expect(apply).toHaveBeenCalledTimes(1);
  expect(close).toHaveBeenCalledTimes(2);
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

test("安装前总是用当前代理重查：同版本继续安装、新版刷新待确认、无更新切回最新", async () => {
  let proxy: string | undefined = "http://127.0.0.1:7890";
  const closeOld = mock(async () => {});
  const closeNew = mock(async () => {});
  const closeNext = mock(async () => {});
  const oldUpdate = { version: "1.2.3", body: "旧", close: closeOld } as unknown as Update;
  const newUpdate = { version: "1.2.3", body: "同版", close: closeNew } as unknown as Update;
  const nextUpdate = { version: "1.2.4", body: "新版", close: closeNext } as unknown as Update;
  const seenProxies: Array<string | undefined> = [];
  let nextResult: Update | null = oldUpdate;
  const probe = mock(async (p?: string) => {
    seenProxies.push(p);
    return nextResult;
  });
  const apply = mock(async () => {});
  const updater = createUpdater(probe, apply, async () => proxy);
  const statuses: string[] = [];
  updater.subscribe(() => statuses.push(updater.snapshot().status));

  await updater.check(true);
  expect(closeOld).toHaveBeenCalledTimes(1);
  expect(updater.snapshot().status).toBe("available");

  // 即使代理未变化，安装前仍会重新核验清单，且核验阶段显示 checking 而非提前报 downloading
  statuses.length = 0;
  nextResult = newUpdate;
  await updater.install();
  expect(seenProxies).toEqual(["http://127.0.0.1:7890", "http://127.0.0.1:7890"]);
  expect(statuses).toEqual(["checking", "downloading"]);
  expect(apply).toHaveBeenCalledTimes(1);
  expect(apply.mock.calls[0][0]).toBe(newUpdate);
  expect(closeNew).toHaveBeenCalledTimes(1);

  // 若远端已发布更新版本（即使代理不变），刷新为新版并要求再次确认，且不进入 downloading
  statuses.length = 0;
  nextResult = oldUpdate;
  await updater.check(true);
  statuses.length = 0;
  proxy = undefined;
  nextResult = nextUpdate;
  await updater.install();
  expect(statuses).toEqual(["checking", "available"]);
  expect(apply).toHaveBeenCalledTimes(1);
  expect(updater.snapshot()).toMatchObject({
    status: "available",
    version: "1.2.4",
    notes: "新版",
    versionChanged: true,
  });
  expect(closeNext).toHaveBeenCalledTimes(1);

  // 若安装前重查发现已无更新，切回 up_to_date
  nextResult = null;
  await updater.install();
  expect(apply).toHaveBeenCalledTimes(1);
  expect(updater.snapshot().status).toBe("up_to_date");
});

test("按冷却时间静默复查，失败不进入冷却，并发与 dispose 边界正确", async () => {
  let time = 1_000;
  let shouldFail = true;
  const update = { version: "1.2.3", body: "说明", close: mock(async () => {}) } as unknown as Update;
  const probe = mock(async () => {
    if (shouldFail) throw new Error("offline");
    return update;
  });
  const updater = createUpdater(probe, async () => {}, async () => undefined, () => time);

  await updater.checkIfStale();
  expect(probe).toHaveBeenCalledTimes(1);
  expect(updater.snapshot().status).toBe("idle");

  // 失败后不进入冷却，立即重试应继续请求
  shouldFail = false;
  await updater.checkIfStale();
  expect(probe).toHaveBeenCalledTimes(2);
  expect(updater.snapshot()).toMatchObject({ status: "available", version: "1.2.3" });

  // 冷却期内跳过
  time += STALE_CHECK_MS - 1;
  await updater.checkIfStale();
  expect(probe).toHaveBeenCalledTimes(2);

  // 刚好超过冷却期时重新静默检查
  time += 1;
  await updater.checkIfStale();
  expect(probe).toHaveBeenCalledTimes(3);

  // 超过冷却期重新静默检查，进行中重复调用 checkIfStale 会跳过，
  // 且 checking 期间点击 install 若查到新版会中止而不误装旧版
  let finish!: () => void;
  let started!: () => void;
  const probeStarted = new Promise<void>(resolve => { started = resolve; });
  let calls = 0;
  const racedProbe = mock(async () => {
    calls += 1;
    if (calls === 1) return update;
    if (calls === 2) {
      started();
      await new Promise<void>(resolve => { finish = resolve; });
    }
    return { version: "1.2.4", body: "新版", close: mock(async () => {}) } as unknown as Update;
  });
  const apply = mock(async () => {});
  const racedUpdater = createUpdater(racedProbe, apply, async () => undefined, () => time);
  await racedUpdater.check(true);
  time += STALE_CHECK_MS;
  const pendingCheck = racedUpdater.checkIfStale();
  expect(racedUpdater.checkIfStale()).toBeUndefined();
  const pendingInstall = racedUpdater.install();
  await probeStarted;
  finish();
  await Promise.all([pendingCheck, pendingInstall]);
  expect(apply).not.toHaveBeenCalled();
  expect(racedUpdater.snapshot()).toMatchObject({ status: "available", version: "1.2.4" });

  // dispose 会重置冷却时间
  racedUpdater.dispose();
  expect(racedUpdater.snapshot().status).toBe("idle");
  await racedUpdater.checkIfStale();
  expect(racedProbe).toHaveBeenCalledTimes(3);
});
