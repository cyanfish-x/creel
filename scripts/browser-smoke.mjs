import assert from "node:assert/strict";
import { createServer } from "node:http";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "playwright-core";

const browser = await chromium.connectOverCDP(process.env.CREEL_CDP);
const ctx = browser.contexts()[0];
const page = ctx.pages()[0];
ctx.setDefaultTimeout(8000);
const errors = [];
page.on("pageerror", e => errors.push(e.message));
page.on("console", m => { if (m.type() === "error") errors.push(m.text()); });
let stream;
const server = createServer((req, res) => {
  if (req.url === "/updates") {
    stream = res;
    res.writeHead(200, {"Content-Type": "text/event-stream"});
    res.write("data: ready\n\n");
    return;
  }
  if (req.url === "/download") return res.writeHead(200, {
    "Content-Disposition": "attachment; filename=creel-verification.txt",
    "Content-Type": "application/octet-stream",
  }).end("test");
  if (req.url === "/redirect") return res.writeHead(302, {Location: "/home"}).end();
  if (req.url === "/external") return res.writeHead(302, {Location: "http://demo.localhost:" + server.address().port + "/remote"}).end();
  res.writeHead(req.url === "/missing" ? 404 : 200, {"Content-Type": "text/html", "X-Frame-Options": "DENY"});
  res.end(`<title>Test ${req.url}</title><body style="background:orange">
    <button onclick="history.pushState({},'', '/route')">Route</button>
    <a href="/download" download>Download</a>
    <a href="creel-verification-invalid://fixture">External</a>
    <a href="/detail" target="_blank">Detail</a>
    <form action="/submit" method="post" target="_blank"><button>Post</button></form>
    <p>Dev server</p></body>`);
});
const root = process.env.CREEL_VERIFY_DIR;
const listen = port => new Promise(resolve => server.listen(port, "127.0.0.1", resolve));
try {
  await listen(0);
  const port = server.address().port;
  const base = "http://127.0.0.1:" + port;
  await page.locator(".onboarding-close").click({timeout:30000});
  const second = join(root, "second-project");
  mkdirSync(second);
  await page.evaluate(folder => {
    localStorage.setItem("creel.settings.v1", JSON.stringify({locale:"zh-CN"}));
    localStorage.setItem("creel.workspace.v1", JSON.stringify({folders:[folder]}));
  }, second);
  await page.reload();
  await page.getByLabel("打开右侧栏", {exact:true}).click();
  const bar = page.locator(".webBar:visible");
  const address = bar.locator("input");
  const enter = async url => {await address.fill(url); await address.press("Enter");};
  const at = url => page.waitForFunction(value => [...document.querySelectorAll(".webBar input")]
    .some(el => el.offsetWidth && el.value === value), url);
  async function open() {
    await page.getByLabel("新建标签页", {exact:true}).click();
    await page.locator(".gitDock").getByText("浏览器", {exact:true}).last().click();
    await address.waitFor();
    assert(await address.evaluate(el => document.activeElement === el));
  }
  await page.evaluate(async () => {
    const api = window.__TAURI_INTERNALS__;
    await api.invoke("plugin:event|listen", {
      event: "browser-verified-download", target: {kind:"Any"},
      handler: api.transformCallback(e => { window.cancelledDownload = e.payload; }),
    });
    await api.invoke("plugin:event|listen", {
      event: "browser-verified-layout", target: {kind:"Any"},
      handler: api.transformCallback(e => {
        window.visiblePages = e.payload;
        if (e.payload.length > 1) throw new Error("multiple visible pages");
      }),
    });
  });
  const layout = shown => page.waitForFunction(visible => {
    const views = window.visiblePages;
    if (!visible) return views?.length === 0;
    const el = [...document.querySelectorAll(".webViewport")].find(el => el.offsetWidth);
    if (!el || views?.length !== 1) return false;
    const r = el.getBoundingClientRect();
    const [l,t,x,y] = [r.left,r.top,r.right,r.bottom].map(v => Math.round(v*devicePixelRatio));
    return JSON.stringify(views[0]) === JSON.stringify([el.id,l,t,x-l,y-t]);
  },shown);
  await open();
  if (process.env.CREEL_BROWSER_SHOTS) {
    await page.waitForFunction(() => !document.querySelector(".gitDock").getAnimations().length);
    await page.locator(".gitDock").screenshot({path: join(process.env.CREEL_BROWSER_SHOTS, "creel-browser-blank.png")});
  }
  await enter("https://asset.localhost");
  await page.getByText("不允许访问此地址").waitFor();
  assert.equal(ctx.pages().length, 1);
  const [first] = await Promise.all([ctx.waitForEvent("page"), enter(base.slice(7) + "/redirect")]);
  await first.getByText("Dev server").waitFor();
  await at(base+"/home");
  await page.getByText("Test /home",{exact:true}).waitFor();
  console.log("loaded", browser.version(), await first.evaluate(() => [innerWidth,innerHeight]));
  await layout(true);
  await page.keyboard.press("Control+p");
  await page.locator(".searchDialog[open]").waitFor();
  await layout(false);
  await page.keyboard.press("Escape");
  await layout(true);
  await page.locator(".sidebar-foot button").first().click();
  await page.locator(".settings-dialog").waitFor();
  await layout(false);
  await page.locator(".settings-close").click();
  await layout(true);
  for (let i=0;i<2;i++) {
    await page.locator(".dockMaxToggle").click();
    await page.waitForFunction(() => !document.querySelector(".gitDock").getAnimations().length);
    await layout(true);
  }
  await first.evaluate(() => {
    window.live = new EventSource("/updates");
    live.onmessage = event => document.querySelector("p").textContent = event.data;
  });
  await first.getByText("ready").waitFor();
  stream.write("data: hot update\n\n");
  await first.getByText("hot update").waitFor();
  await first.evaluate(() => live.close());
  assert.equal(await first.evaluate(() => new Promise(resolve => navigator.geolocation.getCurrentPosition(
    () => resolve("allowed"), e => resolve(e.code)))),1);
  assert(await first.evaluate(() => !("__TAURI_INTERNALS__" in window)));
  await first.evaluate(() => localStorage.setItem("secret", "shared"));
  const folder = join(root,"attachments");
  mkdirSync(folder,{recursive:true});
  const path = join(folder,"test.png");
  writeFileSync(path, Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=", "base64"));
  const asset = await page.evaluate(p => window.__TAURI_INTERNALS__.convertFileSrc(p), path);
  const decode = p => p.evaluate(async url => {
    const img = new Image();
    img.src = url;
    return img.decode().then(() => true, () => false);
  }, asset);
  assert(await decode(page));
  assert.equal(await decode(first),false);
  const frame = await first.evaluateHandle(url => {
    const iframe = document.createElement("iframe");
    iframe.src = url;
    document.body.append(iframe);
    return iframe;
  },asset);
  await first.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  assert(!first.frames().some(f => f.url() === asset));
  await frame.evaluate(el => el.remove());
  await first.evaluate(() => window.open("/script-popup","_blank") === null);
  await first.getByText("Route").click();
  await at(base+"/route");
  await bar.getByLabel("后退").click();
  await at(base+"/home");
  await bar.getByLabel("前进").click();
  await at(base+"/route");
  await address.fill("unfinished");
  await first.evaluate(() => history.replaceState({}, "", "/edited"));
  await address.press("Escape");
  await at(base+"/edited");
  console.log("history, address and asset isolation OK");
  await first.getByText("Post").click();
  const [child] = await Promise.all([ctx.waitForEvent("page"),first.getByText("Detail").click()]);
  await child.waitForURL(base+"/detail");
  assert.equal(await child.evaluate(() => localStorage.getItem("secret")), "shared");
  assert.equal(ctx.pages().length,3);
  await page.evaluate(() => {
    const tabs = [...document.querySelectorAll('.gitDock [role="tab"]')];
    for (let i=0;i<12;i++) tabs[i%2].click();
  });
  await layout(true);
  await page.locator('[role=tab][aria-selected=true] button').click();
  await at(base+"/edited");
  assert(child.isClosed() || await child.waitForEvent("close").then(() => true));
  const projects = page.locator(".context > button").first();
  await projects.click();
  await page.locator(".workspaceList").getByText("second-project").click();
  await bar.waitFor({state:"hidden"});
  await layout(false);
  await projects.click();
  await page.locator(".workspaceList").getByText("workspace",{exact:true}).click();
  await at(base+"/edited");
  assert(!first.isClosed());
  await layout(true);
  await enter(base+"/missing");
  await first.waitForURL(base+"/missing");
  await first.getByText("Dev server").waitFor();
  await first.getByText("Download").click();
  await page.waitForFunction(() => window.cancelledDownload !== undefined);
  assert.equal(await page.evaluate(() => window.cancelledDownload), true);
  // 被宿主取消的外部协议不会提交新文档，等待原生拒绝提示。
  await first.getByText("External").click({noWaitAfter:true});
  await page.getByText("不允许访问此地址").waitFor();
  assert.equal(first.url(), base+"/missing");
  await page.locator(".webEmpty:visible button").click();
  assert(await address.evaluate(el => el === document.activeElement && el.selectionEnd === el.value.length && el.selectionStart === 0));
  await enter(base+"/home");
  await first.waitForURL(base+"/home");
  await layout(true);
  if (process.env.CREEL_BROWSER_ONLINE) {
    await enter("example.com");
    await first.getByText("This domain is for use in documentation").waitFor({timeout:20000});
    console.log("public HTTPS OK");
    await enter("webview2 docs");
    await first.waitForURL(url => url.hostname.endsWith(".bing.com") &&
      url.searchParams.get("q") === "webview2 docs", {waitUntil:"commit", timeout:20000});
    console.log("search navigation OK");
  }
  await enter(base+"/external");
  await first.waitForURL("http://demo.localhost:" + port + "/remote");
  await first.getByText("Dev server").waitFor();
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
  await enter(base+"/retry");
  await page.getByText("无法连接到服务器").waitFor();
  if (process.env.CREEL_BROWSER_SHOTS) {
    await page.locator(".gitDock").screenshot({path: join(process.env.CREEL_BROWSER_SHOTS, "creel-browser-retry.png")});
  }
  await listen(port);
  await page.getByText("重试",{exact:true}).click();
  await first.getByText("Dev server").waitFor();
  await layout(true);
  const session = await ctx.newCDPSession(first);
  void session.send("Page.crash").catch(() => {});
  await page.getByText("网页进程已退出").waitFor();
  const [rebuilt] = await Promise.all([ctx.waitForEvent("page"), page.getByText("重试",{exact:true}).click()]);
  await rebuilt.getByText("Dev server").waitFor();
  assert.equal(rebuilt.url(), base+"/retry");
  await layout(true);
  console.log("renderer crash recovery OK");
  await page.evaluate(() => localStorage.setItem("fixture", "main"));
  await enter(new URL("/browser-fixture", page.url()).href);
  await rebuilt.getByText("same origin").waitFor();
  assert.equal(await rebuilt.evaluate(() => localStorage.getItem("fixture")), null);
  await rebuilt.evaluate(() => localStorage.setItem("fixture","guest"));
  assert.equal(await page.evaluate(() => localStorage.getItem("fixture")), "main");
  assert.equal(await decode(rebuilt), false);
  await page.reload();
  await page.locator(".agentChoices").waitFor();
  if (!rebuilt.isClosed()) await rebuilt.waitForEvent("close");
  assert.deepEqual(errors,[]);
  console.log("popup, projects, HTTP error, redirect policy, retry and cleanup OK");
} catch (e) {
  console.error(errors, await page.locator(".gitDock").innerText().catch(()=>""),ctx.pages().map(p=>p.url()));
  throw e;
} finally {
  server.closeAllConnections();
  server.close();
  await browser.close();
}
