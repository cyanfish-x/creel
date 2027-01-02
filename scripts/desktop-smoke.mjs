import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "playwright-core";

const { CREEL_CDP, CREEL_VERIFY_DIR } = process.env;
assert(CREEL_CDP && CREEL_VERIFY_DIR, "请通过 bun run test:desktop 启动");
assert(existsSync(join(CREEL_VERIFY_DIR, "desktop-codex.exe")), "Missing Codex fixture");
const browser = await chromium.connectOverCDP(CREEL_CDP, { timeout: 10000 });
try {
  const page = browser.contexts()[0].pages()[0];
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  page.on("console", m => {
    if (m.type() === "error") errors.push(m.text() + " " + m.location().url);
  });
  // The first-run dialog waits for all CLI probes before opening.
  await page.locator(".onboarding-close").waitFor({timeout: 30000});
  const desktopInstalled = existsSync(join(process.env.LOCALAPPDATA, "Programs/Antigravity/Antigravity.exe"));
  if (desktopInstalled) {
    assert.match(await page.locator('[data-onboarding-agent="agy"]').innerText(), /Antigravity CLI/);
  }
  await page.locator(".onboarding-close").click();
  const second = join(CREEL_VERIFY_DIR, "second-project");
  mkdirSync(second);
  await page.evaluate(folder => {
    const settings = JSON.parse(localStorage.getItem("creel.settings.v1") ?? "{}");
    localStorage.setItem("creel.settings.v1", JSON.stringify({...settings, locale: "zh-CN"}));
    localStorage.setItem("creel.workspace.v1", JSON.stringify({folders:[folder]}));
  }, second);
  await page.reload();
  const choices = page.locator(".agentChoices");
  await choices.waitFor();
  const zcode = choices.getByRole("button", { name: "ZCode", exact: true });
  if (!(await zcode.isVisible())) await choices.locator(".agentOverflow > button").click();
  await zcode.click();
  await choices.locator('button[aria-pressed="true"]').filter({ hasText: "ZCode" }).waitFor();
  const zcodeMode = page.locator('button[aria-label="权限模式"]');
  await zcodeMode.getByText("自主模式", {exact:true}).waitFor();
  const editor = page.locator(".composerEditor [role=textbox]");
  async function checkImage() {
    // 仅向编辑器派发事件，图片由浏览器生成，不接触系统剪贴板。
    await editor.evaluate(async el => {
      const canvas = document.createElement("canvas");
      const png = await new Promise(resolve => canvas.toBlob(resolve));
      const clipboardData = new DataTransfer();
      clipboardData.items.add(new File([png], "smoke.png", {type: "image/png"}));
      el.dispatchEvent(new ClipboardEvent("paste", {clipboardData, bubbles:true, cancelable:true}));
    });
    const thumb = page.locator(".attThumbBtn");
    await thumb.click();
    await page.locator(".imgLightbox img").evaluate(img => img.decode());
    await page.locator(".imgLightbox img").click({button:"right"});
    await page.locator(".imageContextMenu.elevated").waitFor();
    await page.keyboard.press("Escape");
    await page.locator(".imageContextMenu").waitFor({state:"hidden"});
    assert(await page.locator(".imgLightbox").isVisible());
    await page.keyboard.press("Escape");
    await page.locator(".imgLightbox").waitFor({state:"hidden"});
    await thumb.hover();
    await page.locator(".attRemove").click();
    await thumb.waitFor({state:"detached"});
  }
  await checkImage();
  await choices.getByRole("button", { name: "Codex", exact: true }).click();

  await editor.click();
  await page.keyboard.insertText("未发送的草稿");
  for (let i = 0; i < 2; i++) await page.locator("button.new").click();
  assert.equal(await editor.innerText(), "未发送的草稿");
  assert.equal(await page.locator(".thread").count(), 0);

  const projects = page.locator(".context > button").first();
  await projects.click();
  await page.locator(".workspaceList").getByText("second-project").click();
  await projects.getByText("second-project").waitFor();
  await editor.locator(".cm-placeholder").waitFor();
  await editor.click();
  await page.keyboard.insertText("独立草稿");
  await projects.click();
  await page.locator(".workspaceList").getByText("workspace", {exact:true}).click();
  await projects.getByText("workspace").waitFor();
  assert.equal(await editor.innerText(), "未发送的草稿");

  await checkImage();

  await page.locator(".sidebar-foot button").first().click();
  const settings = page.locator(".settings-dialog");
  await settings.getByText("AI 助手", {exact:true}).first().click();
  if (desktopInstalled) await settings.getByText(/已检测到桌面端/).waitFor();
  await settings.getByText(/会话来源 · CLI/).first().waitFor();
  const codexRow = settings.locator('[data-cli-agent="codex"]');
  await codexRow.locator(".agent-runtime-toggle").click();
  await codexRow.getByText("其他来源，请通过原安装渠道更新").waitFor();
  assert.doesNotMatch(await codexRow.innerText(), /npm install|有新版本/);
  await settings.getByText("Token 统计", {exact:true}).first().click();
  const source = settings.locator('button[aria-label="数据来源筛选"]');
  await source.click();
  await page.getByRole("option").filter({hasText:"ZCode"}).click();
  await source.getByText("ZCode", {exact:true}).waitFor();
  await settings.getByText("权限", {exact:true}).first().click();
  const permission = settings.locator('button[aria-label="ZCode 默认权限"][aria-haspopup]');
  await permission.getByText("自主模式", {exact:true}).waitFor();
  for (const name of ["完全访问", "自主模式", "变更前确认"]) {
    await permission.click();
    assert.deepEqual(await page.locator(".ui-select-option.risky strong").allTextContents(), ["完全访问"]);
    await page.getByRole("option").filter({hasText:name}).click();
    await permission.getByText(name, {exact:true}).waitFor();
  }
  await settings.getByText("存储管理", {exact:true}).first().click();
  await page.locator(".storage-refresh").click();
  const dir = join(CREEL_VERIFY_DIR, "attachments");
  await page.locator(".storage-path-row").getByText(dir, {exact:true}).waitFor();
  await settings.getByText("外观", {exact:true}).first().click();
  const alternative = page.locator('.themeModes button[aria-pressed="false"]');
  const next = await alternative.innerText();
  const panelMatchesRoot = () => page.waitForFunction(() =>
    getComputedStyle(document.documentElement).backgroundColor ===
    getComputedStyle(document.querySelector(".app")).backgroundColor);
  await panelMatchesRoot();
  await alternative.click();
  await page.waitForFunction(label =>
    document.querySelector('.themeModes button[aria-pressed="true"]')?.innerText === label, next);
  await panelMatchesRoot();
  await page.locator(".settings-close").click();
  assert.equal(await editor.innerText(), "未发送的草稿");
  const cwd = join(CREEL_VERIFY_DIR, "workspace");
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^GIT_/i.test(k)));
  const runGit = (dir, ...args) => execFileSync("git", [
    "-c", "user.name=Creel", "-c", "user.email=test@example.invalid", "-c", "commit.gpgSign=false", ...args,
  ], { cwd:dir, env, windowsHide:true, encoding:"utf8" }).trim();
  const remote = join(CREEL_VERIFY_DIR, "remote");
  mkdirSync(remote);
  runGit(remote, "init", "-q", "-b", "main");
  for (let i=0; i<8; i++) runGit(remote, "commit", "--allow-empty", "-qm", `history-${i}`);
  const conflict = "conflict.txt";
  writeFileSync(join(remote, conflict), "base");
  runGit(remote, "add", conflict);
  runGit(remote, "commit", "-qm", "initial");
  runGit(cwd, "init", "-q", "-b", "main");
  runGit(cwd, "remote", "add", "origin", remote);
  runGit(cwd, "fetch", "-q", "origin");
  runGit(cwd, "checkout", "-qB", "main", "--track", "origin/main");
  const before = runGit(cwd, "rev-parse", "HEAD");
  writeFileSync(join(remote, conflict), "remote");
  runGit(remote, "commit", "-qam", "incoming");
  writeFileSync(join(cwd, "sample.txt"), "creel-preview-check");
  await page.reload();
  await editor.getByText("未发送的草稿", {exact:true}).waitFor();
  await page.locator(".sidebar-foot button").first().click();
  await settings.getByText("权限", {exact:true}).first().click();
  await permission.getByText("变更前确认", {exact:true}).waitFor();
  await settings.getByText("外观", {exact:true}).first().click();
  assert.equal(await page.locator('.themeModes button[aria-pressed="true"]').innerText(), next);
  await page.locator(".settings-close").click();
  assert.equal(await editor.innerText(), "未发送的草稿");
  await page.locator(".folderRow").first().click({button:"right"});
  await page.locator(".threadMenu").waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".threadMenu").waitFor({state:"hidden"});
  await page.locator(".overviewTrigger").click();
  await page.locator(".overviewNavItem").first().click();
  await page.locator(".gSync").getByText("1↓", {exact:true}).waitFor();
  assert.equal(runGit(cwd, "rev-parse", "HEAD"), before);
  assert.equal(readFileSync(join(cwd, "sample.txt"), "utf8"), "creel-preview-check");
  const gitSample = page.locator(".gFile").getByText("sample.txt", {exact:true}).first();
  await gitSample.waitFor();
  const historyHead = page.getByRole("button", {name:"提交历史", exact:true});
  await historyHead.click();
  await page.getByText("history-0", {exact:true}).waitFor();
  const historySearch = page.locator('input[aria-label="搜索提交信息或哈希"]');
  await historySearch.fill("history-3");
  await historySearch.press("Enter");
  await page.getByText("history-3", {exact:true}).waitFor();
  await page.getByText("history-0", {exact:true}).waitFor({state:"hidden"});
  await page.locator('button[aria-label="清空搜索"]').click();
  await page.getByText("history-0", {exact:true}).waitFor();
  const authorTrigger = page.locator('button[aria-label="按作者筛选提交"]');
  await authorTrigger.click();
  await page.getByRole("option").filter({hasText:"Creel"}).click();
  await authorTrigger.getByText("Creel", {exact:true}).waitFor();
  await authorTrigger.click();
  await page.getByRole("option").filter({hasText:"全部作者"}).click();
  await authorTrigger.getByText("作者", {exact:true}).waitFor();
  const {heights,scrollBefore,scrollAfter} = await historyHead.evaluate(async head => {
    const pane = head.closest("section");
    const settle = () => Promise.all(pane.getAnimations().map(a => a.finished));
    await settle();
    const timeline = head.parentElement.nextElementSibling.firstElementChild;
    timeline.scrollTop = 80;
    const scrollBefore = timeline.scrollTop;
    const samples = [pane.offsetHeight];
    head.click();
    do {
      await new Promise(requestAnimationFrame);
      samples.push(pane.offsetHeight);
    } while (pane.getAnimations().length);
    head.click();
    await new Promise(requestAnimationFrame);
    await settle();
    return {heights:samples,scrollBefore,scrollAfter:timeline.scrollTop};
  });
  assert.ok(scrollBefore > 0);
  assert.equal(scrollAfter, scrollBefore);
  await historyHead.click();
  assert.ok(heights[0] > heights.at(-1) && heights.every((h,i) => !i || h <= heights[i-1]), heights.join(","));
  console.log("Git history collapse", heights);
  const probe = join(cwd, "watch.txt");
  const row = page.locator('.gFile button[title="watch.txt"]');
  writeFileSync(probe, "external edit");
  await row.getByText("U", {exact:true}).waitFor({timeout:5000});
  runGit(cwd, "add", "watch.txt");
  await row.getByText("A", {exact:true}).waitFor({timeout:5000});
  runGit(cwd, "rm", "-qf", "watch.txt");
  await row.waitFor({state:"hidden", timeout:5000});
  console.log("Git watcher: external create, stage and remove passed");
  runGit(cwd, "switch", "-qc", "test-merge");
  writeFileSync(join(cwd, conflict), "local");
  runGit(cwd, "commit", "-qam", "local");
  assert.throws(()=>runGit(cwd, "merge", "origin/main"), error=>error.status===1);
  const conflictRow = page.locator('.gFile button[title="conflict.txt"]');
  const unresolved = conflictRow.getByText("UU", {exact:true});
  await unresolved.waitFor({timeout:5000});
  writeFileSync(join(cwd, conflict), "resolved");
  runGit(cwd, "add", conflict);
  await conflictRow.getByText("M", {exact:true}).waitFor({timeout:5000});
  assert.equal(await unresolved.count(), 0);
  runGit(cwd, "merge", "--abort");
  runGit(cwd, "switch", "-q", "main");
  await conflictRow.waitFor({state:"hidden", timeout:5000});
  console.log("Git watcher: merge conflict UU, resolved M and abort passed");
  await gitSample.click({button:"right"});
  const gitMenu = page.locator(".fileContextMenu");
  await gitMenu.waitFor();
  assert.equal(await gitMenu.locator("button").count(), 5);
  await gitMenu.locator("button").first().click();
  const activeTab = page.locator('[role="tab"][aria-selected="true"]');
  await activeTab.getByText("sample.txt", {exact:true}).waitFor();
  await page.getByText("creel-preview-check", {exact:true}).first().waitFor();
  await activeTab.getByRole("button", {name:"关闭 sample.txt"}).click();
  await activeTab.getByText("Git", {exact:true}).waitFor();
  await page.locator(".overviewTrigger").click();
  await page.locator(".overviewNavItem").nth(1).click();
  const sample = page.locator(".fvTreeList").getByText("sample.txt");
  const toggleTree = page.locator(".fvTreeToggle");
  const tree = page.locator(".fvBody > .fvTree");
  async function showTree() {
    if (await toggleTree.getAttribute("aria-pressed") === "false") await toggleTree.click();
    await sample.waitFor();
    await tree.evaluate(el => Promise.all(el.getAnimations().map(a => a.finished)));
  }
  await showTree();
  await page.locator(".fvTreeRow[title='sample.txt'] .treeIcon").waitFor();
  const directory = page.locator(".fvTreeRow[aria-expanded]").first();
  await directory.click({button:"right"});
  await page.locator(".fileContextMenu").waitFor();
  assert.equal(await page.locator(".fileContextMenu button").count(), 3);
  await page.keyboard.press("Escape");
  await sample.click({button:"right"});
  const fileMenu = page.locator(".fileContextMenu");
  await fileMenu.waitFor();
  assert.equal(await fileMenu.locator("button").count(), 5);
  assert(await fileMenu.evaluate(el => el.getBoundingClientRect().right <= innerWidth));
  // Capture the app's writes without replacing the user's clipboard.
  await page.evaluate(() => {
    Object.defineProperty(navigator.clipboard, "writeText", {
      configurable: true, value: async value => { window.copiedPath = value; },
    });
  });
  for (const [index, expected] of [[2, "sample.txt"], [3, join(cwd, "sample.txt")]]) {
    await fileMenu.locator("button").nth(index).click();
    assert.equal(await page.evaluate(() => window.copiedPath), expected);
    await sample.click({button:"right"});
  }
  await page.evaluate(() => { delete navigator.clipboard.writeText; });
  const focusedItem = () => fileMenu.evaluate(el =>
    [...el.querySelectorAll("button")].indexOf(document.activeElement));
  assert.equal(await focusedItem(), 0);
  await page.keyboard.press("ArrowUp");
  assert.equal(await focusedItem(), 4);
  await page.keyboard.press("ArrowDown");
  assert.equal(await focusedItem(), 0);
  await page.keyboard.press("End");
  await page.keyboard.press("Enter");
  await editor.locator(".mentionPill").getByText("sample.txt").waitFor();
  assert((await editor.innerText()).includes("未发送的草稿"));
  await fileMenu.waitFor({state:"hidden"});
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setDeviceMetricsOverride", {
    width: 1280, height: 800, deviceScaleFactor: 1, mobile: false,
  });
  {
    const left = await page.locator(".workspaceShell > aside").evaluate(el => el.offsetWidth);
    const right = page.locator(".gitDock");
    assert.equal(await right.evaluate(el => el.offsetWidth), left);
    const grip = right.locator(".gGrip");
    await grip.hover();
    const box = await grip.boundingBox();
    await page.mouse.down();
    await page.mouse.move(box.x - (400 - left), box.y + 40, {steps: 5});
    await page.mouse.up();
    assert(await right.evaluate(el => el.offsetWidth) > left);
    await page.locator(".fvBody:not(.treeOverlay) .fvTreeGrip").waitFor();
    const emptyButton = page.locator(".fvEmptyOpenBtn");
    const room = await emptyButton.evaluate(el => el.parentElement.clientWidth - el.offsetWidth);
    assert(room >= 40);
    await grip.dblclick();
    await page.waitForFunction(w => document.querySelector(".gitDock").offsetWidth === w, left);
    await page.locator(".fvBody.treeOverlay").waitFor();
  }
  await cdp.send("Emulation.clearDeviceMetricsOverride");
  await showTree();
  await sample.click();
  await page.getByText("creel-preview-check", {exact:true}).first().waitFor();
  await page.locator(".fvBody.treeOverlay").waitFor();
  const viewer = page.locator(".fvViewer");
  const width = await viewer.evaluate(el => el.clientWidth);
  await showTree();
  await tree.evaluate(el => Promise.all(el.getAnimations().map(a => a.finished)));
  assert.equal(await viewer.evaluate(el => el.clientWidth), width);
  assert((await tree.boundingBox()).width <= width * 0.8 + 1);
  await sample.click({button:"right"});
  await fileMenu.waitFor();
  await page.keyboard.press("Escape");
  assert(await sample.evaluate(el => el.closest("button") === document.activeElement));
  await fileMenu.waitFor({state:"hidden"});
  assert.equal(await toggleTree.getAttribute("aria-pressed"), "true");
  await page.keyboard.press("Escape");
  await tree.waitFor({state:"hidden"});
  await showTree();
  await viewer.click({position:{x:5,y:10}});
  await tree.waitFor({state:"hidden"});
  await showTree();
  await page.locator(".fvTreeRow.active").click();
  await tree.waitFor({state:"hidden"});
  await showTree();
  await page.locator(".fvTreeRow.active").click({button:"right"});
  await fileMenu.waitFor();
  await fileMenu.locator("button").first().click();
  await fileMenu.waitFor({state:"hidden"});
  await tree.waitFor({state:"hidden"});
  await page.locator(".dockMaxToggle").click();
  const treeGrip = page.locator(".fvTreeGrip");
  await treeGrip.waitFor();
  await page.waitForFunction(() =>
    [".gitDock", ".fvTree"].every(selector => !document.querySelector(selector).getAnimations().length));
  const initialWidth = await tree.evaluate(el => el.offsetWidth);
  for (const event of ["pointercancel", "lostpointercapture"]) {
    await treeGrip.hover();
    const box = await treeGrip.boundingBox();
    await page.mouse.down();
    await page.mouse.move(box.x - 45, box.y + 20);
    await page.waitForFunction(w => document.querySelector(".fvTree").offsetWidth > w, initialWidth);
    await treeGrip.dispatchEvent(event);
    await page.mouse.up();
    await page.waitForFunction(w => document.querySelector(".fvTree").offsetWidth === w, initialWidth);
  }
  await toggleTree.click();
  await tree.waitFor({state:"hidden"});
  await page.getByText("creel-preview-check", {exact:true}).first().waitFor();
  await page.locator(".dockChatTab").click();
  await page.locator(".fvBody.treeOverlay").waitFor();
  await page.locator(".dockMaxToggle").click();
  await page.locator(".fvBody:not(.treeOverlay)").waitFor();
  assert.equal(await toggleTree.getAttribute("aria-pressed"), "false");
  await toggleTree.click();
  await treeGrip.waitFor();
  await page.locator(".dockChatTab").click();
  await cdp.send("Emulation.setDeviceMetricsOverride", {
    width: 1000, height: 720, deviceScaleFactor: 1, mobile: false,
  });
  await page.locator(".overviewTrigger").click();
  const overview = page.locator(".overviewPopover.open");
  await overview.waitFor();
  await overview.evaluate(el => Promise.all(el.getAnimations().map(a => a.finished)));
  const bounds = await overview.boundingBox();
  const dock = await page.locator(".gitDock").boundingBox();
  assert(bounds && bounds.x >= -1 && bounds.x + bounds.width <= (dock?.x ?? 1000) + 1,
    JSON.stringify({bounds, dock}));
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await cdp.send("Emulation.setDeviceMetricsOverride", {width: 1600, height: 920, deviceScaleFactor: 1, mobile: false});
  await page.reload();
  await choices.waitFor();
  await page.locator(".workspaceShell.dockClosed").waitFor();
  async function checkTurn(name, expected) {
    const path = join(CREEL_VERIFY_DIR, name);
    const deadline = Date.now() + 8000;
    while (!existsSync(path)) {
      if (Date.now() >= deadline) assert.fail("Missing turn: " + name + " " + await page.locator("main").innerText());
      await new Promise(resolve => setTimeout(resolve, 25));
    }
    assert.deepEqual(JSON.parse(readFileSync(path, "utf8")), expected);
  }
  const finish = name => writeFileSync(join(CREEL_VERIFY_DIR, name + ".finish"), "");
  const mode = page.locator('button[aria-label="权限模式"]');
  await mode.getByText("只读", {exact:true}).waitFor();
  await editor.click();
  await page.keyboard.press("Control+a");
  await page.keyboard.insertText("first");
  await page.locator("button.send").click();
  await checkTurn("first", ["thread/start", "desktop-permissions", "readOnly", "on-request"]);
  for (const [previous, next, label, sandbox, policy] of [
    ["first", "second", "完全访问权限", "dangerFullAccess", "never"],
    ["second", "third", "只读", "readOnly", "on-request"],
  ]) {
    await editor.click();
    await page.keyboard.insertText(next);
    await page.locator(".followActions button.send").click();
    await editor.locator(".cm-placeholder").waitFor();
    await mode.click();
    await page.getByRole("option").filter({hasText:label}).click();
    await mode.getByText(label, {exact:true}).waitFor();
    await page.getByText("权限变更将在下一轮生效").waitFor();
    finish(previous);
    await checkTurn(next, ["thread/resume", "desktop-permissions", sandbox, policy]);
    await page.locator("main footer [role=status]").waitFor({ state: "hidden" });
  }
  // 在 third 运行期间验证排队区「引导」与「立即发送」交互。
  const queue = page.locator(".followQueue");
  await editor.click();
  await page.keyboard.insertText("steer-me");
  await page.locator(".followActions button.send").click();
  await queue.getByRole("button", { name: "引导", exact: true }).waitFor();
  await queue.getByRole("button", { name: "立即发送", exact: true }).waitFor();
  await queue.getByRole("button", { name: "引导", exact: true }).click();
  await checkTurn("steer", ["third", "steer-me"]);
  await queue.waitFor({ state: "hidden" });
  await page.locator(".question").filter({ hasText: "steer-me" }).waitFor();

  // 含图片排队项不应显示「引导」，仅显示「立即发送」。
  await editor.evaluate(async el => {
    const canvas = document.createElement("canvas");
    const png = await new Promise(resolve => canvas.toBlob(resolve));
    const clipboardData = new DataTransfer();
    clipboardData.items.add(new File([png], "queued.png", { type: "image/png" }));
    el.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  });
  await page.locator(".attThumbBtn").waitFor();
  await page.locator(".followActions button.send").click();
  await queue.getByRole("button", { name: "立即发送", exact: true }).waitFor();
  assert.equal(await queue.getByRole("button", { name: "引导", exact: true }).count(), 0);
  await queue.locator(".followQueueRemove").click();
  await queue.waitFor({ state: "hidden" });

  await editor.click();
  await page.keyboard.insertText("later");
  await page.locator(".followActions button.send").click();
  await editor.click();
  await page.keyboard.insertText("jump-now");
  await page.locator(".followActions button.send").click();
  await queue.locator("> div").nth(1).getByRole("button", { name: "立即发送", exact: true }).click();
  await checkTurn("interrupt", ["third"]);
  await checkTurn("jump-now", ["thread/resume", "desktop-permissions", "readOnly", "on-request"]);
  await queue.getByText("later", { exact: true }).waitFor();
  finish("jump-now");
  await checkTurn("later", ["thread/resume", "desktop-permissions", "readOnly", "on-request"]);
  finish("later");
  await page.locator("button.send:disabled").waitFor();

  // 验证概览面板打开子 Agent 右栏标签页、实时流式渲染与只读边界。
  await editor.click();
  await page.keyboard.insertText("subagent-demo");
  await page.locator("button.send").click();
  await checkTurn("subagent-demo", ["thread/resume", "desktop-permissions", "readOnly", "on-request"]);
  await page.locator(".overviewTrigger").click();
  const subOverview = page.locator(".overviewPopover.open");
  await subOverview.waitFor();
  const inspectBtn = subOverview.locator('button[aria-label="查看过程"]').first();
  await inspectBtn.waitFor();
  await inspectBtn.click();
  const dockEl = page.locator(".gitDock");
  await dockEl.getByRole("tab", { name: /worker/ }).waitFor();
  const activePane = dockEl.locator('[role="tabpanel"]:not([hidden])');
  await activePane.getByText("只读", { exact: true }).waitFor();
  await activePane.getByText("gpt-6.3-astra · medium", { exact: true }).waitFor();
  await activePane.getByText("Step 1:").waitFor();
  assert.equal(await activePane.locator('[role="textbox"]').count(), 0);
  writeFileSync(join(CREEL_VERIFY_DIR, "subagent-demo.child-finish"), "");
  await activePane.getByText("Step 1: all verified!").waitFor();
  await activePane.getByText("已完成", { exact: true }).first().waitFor();
  await dockEl.locator('button[aria-label="关闭 worker"]').click();
  await dockEl.getByRole("tab", { name: /worker/ }).waitFor({ state: "detached" });
  finish("subagent-demo");
  await page.locator("button.send:disabled").waitFor();

  // 验证多步骤与多后台任务同时展开时，概览面板分区不重叠且可完整滚动到底部。
  await editor.click();
  await page.keyboard.insertText("overview-overflow");
  await page.locator("button.send").click();
  await checkTurn("overview-overflow", ["thread/resume", "desktop-permissions", "readOnly", "on-request"]);
  const overflowOverview = page.locator(".overviewPopover.open");
  await overflowOverview.waitFor();
  await overflowOverview.evaluate(el => Promise.all(el.getAnimations().map(a => a.finished)));
  const stepsToggle = overflowOverview.locator('button[aria-expanded]').filter({ hasText: "步骤" });
  const tasksToggle = overflowOverview.locator('button[aria-expanded]').filter({ hasText: "后台任务" });
  await stepsToggle.waitFor();
  await tasksToggle.waitFor();
  if ((await tasksToggle.getAttribute("aria-expanded")) !== "true") {
    await tasksToggle.click();
  }
  await overflowOverview.getByText("推进 P9 阶段核心重构、边界兼容与全量回归验证").waitFor();
  await overflowOverview.getByText("P10-Worker-Long-Title-Engine").waitFor();
  await overflowOverview.evaluate(el =>
    Promise.allSettled(
      el.getAnimations({ subtree: true })
        .filter(a => a.effect?.getTiming().iterations !== Infinity)
        .map(a => a.finished),
    ),
  );
  const layoutCheck = await overflowOverview.evaluate(pop => {
    const body = pop.querySelector(".overviewBody");
    const stepItems = pop.querySelectorAll("ol li");
    const lastStep = stepItems[stepItems.length - 1];
    const buttons = Array.from(pop.querySelectorAll("button[aria-expanded]"));
    const tasksBtn = buttons.find(b => b.textContent?.includes("后台任务"));
    const lastStepRect = lastStep.getBoundingClientRect();
    const tasksBtnRect = tasksBtn.getBoundingClientRect();
    const scrollable = body.scrollHeight > body.clientHeight;
    body.scrollTop = body.scrollHeight;
    const popRect = pop.getBoundingClientRect();
    const allTasks = Array.from(pop.querySelectorAll("button[aria-expanded]"))
      .filter(b => b.textContent?.includes("Worker-Long-Title-Engine") || b.textContent?.includes("worker"));
    const lastTask = allTasks[allTasks.length - 1];
    const lastTaskRect = lastTask.getBoundingClientRect();
    return {
      stepCount: stepItems.length,
      taskCount: allTasks.length,
      stepBottom: lastStepRect.bottom,
      tasksTop: tasksBtnRect.top,
      scrollable,
      scrollHeight: body.scrollHeight,
      clientHeight: body.clientHeight,
      lastTaskBottom: lastTaskRect.bottom,
      popBottom: popRect.bottom,
      horizontalOverflow: body.scrollWidth > body.clientWidth + 1,
    };
  });
  assert.equal(layoutCheck.stepCount, 8);
  assert(layoutCheck.taskCount >= 10, `应渲染至少 10 个后台任务: ${JSON.stringify(layoutCheck)}`);
  assert(
    layoutCheck.stepBottom <= layoutCheck.tasksTop + 1,
    `步骤区与后台任务区重叠: ${JSON.stringify(layoutCheck)}`,
  );
  assert(layoutCheck.scrollable, `概览主体应可滚动: ${JSON.stringify(layoutCheck)}`);
  assert(
    layoutCheck.lastTaskBottom <= layoutCheck.popBottom + 1,
    `滚到底部后末条后台任务仍被裁切: ${JSON.stringify(layoutCheck)}`,
  );
  assert(!layoutCheck.horizontalOverflow, `概览主体出现横向溢出: ${JSON.stringify(layoutCheck)}`);
  await page.keyboard.press("Escape");
  await overflowOverview.waitFor({ state: "hidden" });
  finish("overview-overflow");
  await page.locator("button.send:disabled").waitFor();

  await page.locator(".thread").first().click({button:"right"});
  await page.locator(".threadMenu").waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".threadMenu").waitFor({state:"hidden"});
  assert.deepEqual(errors, []);
  console.log("草稿隔离与恢复、图片预览与移除、存储 IPC、主题、Git、文件预览、窄窗概览、队列权限切换、引导/立即发送与子 Agent 右栏流式观察通过");
} finally {
  await browser.close();
}
