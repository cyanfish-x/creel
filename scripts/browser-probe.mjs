import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "playwright-core";

const deadline = setTimeout(() => { console.error("probe timeout"); process.exit(1); }, 45000);
const browser = await chromium.connectOverCDP(process.env.CREEL_CDP);
const server = createServer((_, res) => {
  res.writeHead(200, { "Content-Type": "text/html", "X-Frame-Options": "DENY" });
  res.end("<body style='background:orange'>other origin</body>");
});
try {
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const ctx = browser.contexts()[0];
  const page = ctx.pages()[0];
  ctx.setDefaultTimeout(10000);
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  await page.locator(".onboarding-close").click({ timeout: 30000 });
  await page.locator(".overviewTrigger").click();
  await page.locator(".overviewNavItem").first().click();
  const host = page.locator(".gitDock > div:has(> [role=tabpanel])");
  await host.waitFor();
  const session = await browser.newBrowserCDPSession();
  async function resources(stage) {
    const { processInfo } = await session.send("SystemInfo.getProcessInfo");
    const ids = processInfo.map(p => Number(p.id)).filter(id => Number.isInteger(id) && id > 0);
    assert(ids.length);
    const bytes = execFileSync("powershell.exe", ["-NoProfile", "-Command",
      `(Get-Process -Id ${ids.join(",")} -ErrorAction SilentlyContinue | Measure-Object PrivateMemorySize64 -Sum).Sum`,
    ], { windowsHide: true, encoding: "utf8" });
    console.log(stage, processInfo.map(p => p.type), Math.round(Number(bytes) / 1048576), "MiB private");
  }
  await resources("初始");
  async function rect() {
    return host.evaluate(el => {
      const { x, y, width, height } = el.getBoundingClientRect();
      return [x, y + 40, width, height - 40].map(v => Math.round(v * devicePixelRatio));
    });
  }
  const call = async (id, action, bounds = [0, 0, 1, 1]) => page.evaluate(
    args => window.__TAURI_INTERNALS__.invoke("browser_probe", args),
    { id, action, bounds, port: id === 1 ? server.address().port : Number(new URL(page.url()).port) },
  );
  async function layout(id) {
    await page.waitForFunction(() => !document.querySelector(".gitDock").getAnimations().length);
    const bounds = await rect();
    assert(bounds[2] > 100 && bounds[3] > 100);
    await call(id, "layout", bounds);
    assert.deepEqual(await call(id, "query"), bounds);
    console.log("physical bounds", bounds);
    return bounds;
  }
  async function open(id) {
    const bounds = await rect();
    const [child] = await Promise.all([ctx.waitForEvent("page"), call(id, "create", bounds)]);
    await child.locator("body").getByText(id === 1 ? "other origin" : "same origin").waitFor();
    await layout(id);
    assert(await child.evaluate(() => !("__TAURI_INTERNALS__" in window) && !("__TAURI__" in window)));
    console.log(id, "未注入 Tauri 桥");
    return child;
  }
  const first = await open(1);
  const folder = join(process.env.CREEL_VERIFY_DIR, "attachments");
  mkdirSync(folder, { recursive: true });
  const fixture = join(folder, "probe.png");
  writeFileSync(fixture, Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=", "base64"));
  const asset = await page.evaluate(path => window.__TAURI_INTERNALS__.convertFileSrc(path), fixture);
  const imageAccess = target => target.evaluate(async url => {
    const img = new Image();
    img.src = url;
    return img.decode().then(() => true, () => false);
  }, asset);
  assert(await imageAccess(page));
  assert.equal(await imageAccess(first), false);
  await page.evaluate(async () => {
    const api = window.__TAURI_INTERNALS__;
    await api.invoke("plugin:event|listen", {
      event: "probe-popup", target: { kind: "Any" },
      handler: api.transformCallback(e => window.popupRequest = e.payload),
    });
  });
  const pages = ctx.pages().length;
  await first.evaluate(() => window.open("/detail", "_blank") === null);
  await page.waitForFunction(() => window.popupRequest);
  assert.deepEqual(await page.evaluate(() => window.popupRequest), [1, new URL("/detail", first.url()).href]);
  assert.equal(ctx.pages().length, pages);
  await resources("打开");
  await page.evaluate(async () => {
    const invoke = window.__TAURI_INTERNALS__.invoke;
    await invoke("theme", { dark: false, background: [255, 255, 255] });
    await invoke("initial_folder");
    await invoke("plugin:window|is_maximized");
  });
  const before = await rect();
  const grip = page.locator(".gitDock .gGrip");
  await grip.hover();
  const box = await grip.boundingBox();
  await page.mouse.down();
  await page.mouse.move(box.x - 105, box.y + 40, { steps: 5 });
  await page.mouse.up();
  assert((await layout(1))[2] > before[2]);
  await first.evaluate(() => window.marker = 42);
  await call(1, "hide");
  await resources("隐藏");
  console.log("隐藏后 document.hidden", await first.evaluate(() => document.hidden));
  const second = await open(2);
  await resources("两页");
  const write = (p, value) => p.evaluate(v => {
    localStorage.setItem("probe-storage", v);
    document.cookie = "fixture=" + v + "; Path=/";
    document.cookie = "persist=" + v + "; Max-Age=3600; Path=/";
  }, value);
  const read = p => p.evaluate(() => [localStorage.getItem("probe-storage"), document.cookie.split("; ").sort().join(";")]);
  assert.equal(await imageAccess(second), false);
  await write(page, "main");
  assert.deepEqual(await read(second), [null, ""]);
  await write(second, "browser");
  await call(2, "hide");
  const third = await open(3);
  // Tauri 广播枚举注册的 WebView，网页必须始终不在接收者集合中。
  const registered = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke("plugin:webview|get_all_webviews"));
  assert.deepEqual(registered.map(view => view.label), ["main"]);
  assert.deepEqual(await read(third), ["browser", "fixture=browser;persist=browser"]);
  assert.deepEqual(await read(page), ["main", "fixture=main;persist=main"]);
  await Promise.all([third.waitForEvent("close"), call(3, "close")]);
  await call(2, "show");
  assert.equal(await first.evaluate(() => localStorage.getItem("probe-storage")), null);
  await page.locator(".dockMaxToggle").click();
  await layout(2);
  await page.locator(".dockMaxToggle").click();
  await layout(2);
  await Promise.all([second.waitForEvent("close"), call(2, "close")]);

  assert(second.isClosed());
  assert.equal(await call(2, "query"), null);
  await call(1, "show");
  assert.equal(await first.evaluate(() => window.marker), 42);
  await layout(1);
  const cdp = await ctx.newCDPSession(page);
  await cdp.send("Emulation.setDeviceMetricsOverride", {
    width: 1000, height: 680, deviceScaleFactor: 1, mobile: false,
  });
  await page.waitForFunction(() => innerWidth === 1000);
  await layout(1);
  await cdp.send("Emulation.clearDeviceMetricsOverride");
  await Promise.all([first.waitForEvent("close"), call(1, "close")]);
  await resources("关闭两页");
  const reopened = await open(1);
  assert.equal(await reopened.evaluate(() => window.marker), undefined);
  await Promise.all([reopened.waitForEvent("close"), call(1, "close")]);
  const restored = await open(2);
  const [storage, cookies] = await read(restored);
  assert.equal(storage, "browser");
  assert(cookies.split(";").includes("persist=browser"));
  await Promise.all([restored.waitForEvent("close"), call(2, "close")]);
  assert.deepEqual(errors, []);
  console.log("浏览器子视图实验通过");
} finally {
  server.close();
  server.closeAllConnections();
  await browser.close();
  clearTimeout(deadline);
}
