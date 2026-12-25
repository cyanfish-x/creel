import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { artifacts, endpoint, manifest } from "./make-latest-json";
import { prependRelease, releaseNotes, repo } from "./changelog";

const read = (path: string) => readFileSync(path, "utf8");
const bun = process.execPath;
const cargoArgs = ["--locked", "--manifest-path", "src-tauri/Cargo.toml"];
const versions = ["package.json", "src-tauri/Cargo.toml", "src-tauri/Cargo.lock"];

// 只把签名凭据传给 Tauri 构建，避免 Git、gh 和测试进程继承。
const environment = { ...process.env };
delete environment.TAURI_SIGNING_PRIVATE_KEY;
delete environment.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;

function run(cmd: string[], inherit = false, env = environment) {
  const result = Bun.spawnSync(cmd, { env, stdout: inherit ? "inherit" : "pipe", stderr: "inherit" });
  if (!result.success) throw new Error(`命令失败：${cmd.join(" ")}`);
  return result.stdout?.toString().trim() ?? "";
}
const git = (...args: string[]) => run(["git", ...args]);
const gh = (...args: string[]) => run(["gh", ...args]);

export function nextVersion(current: string, requested?: string) {
  const alpha = /^(\d+\.\d+\.\d+-alpha\.)(\d+)$/.exec(current);
  const version = requested ?? (alpha && alpha[1] + (Number(alpha[2]) + 1));
  if (!version || !/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-(?:alpha|beta|rc)\.(0|[1-9]\d*))?$/.test(version)
      || Bun.semver.order(version, current) <= 0) {
    throw new Error("请指定更高的版本，如 0.1.0-alpha.4 或 0.1.0");
  }
  return version;
}

export function parseArgs(args: string[]) {
  let requested, notesFile;
  let dry = false;
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (arg === "--dry-run") dry = true;
    else if (arg === "--notes-file" && args[i + 1] && !args[i + 1].startsWith("-")) notesFile = args[++i];
    else if (!arg.startsWith("-") && !requested) requested = arg;
    else throw new Error(`无效参数：${arg}`);
  }
  return { requested, notesFile, dry };
}

export function bump(files: string[], current: string, version: string) {
  const markers = [`"version": "${current}"`, `version = "${current}"`, `name = "creel"\nversion = "${current}"`];
  return files.map((file, i) => {
    const marker = markers[i].replace("\n", file.includes("\r\n") ? "\r\n" : "\n");
    if (!file.includes(marker)) throw new Error(`版本不一致：${versions[i]}`);
    return file.replace(marker, marker.replace(current, version));
  });
}

function commit(paths: string[], message: string) {
  git("add", "--", ...paths);
  const staged = git("diff", "--cached", "--name-only").split(/\r?\n/);
  console.log("暂存文件", staged);
  if (staged.sort().join() !== [...paths].sort().join()) throw new Error("暂存文件与预期不符");
  git("diff", "--cached", "--check");
  git("commit", "-m", message);
}

function preflight(tag: string, key: string) {
  if (process.platform !== "win32" || process.arch !== "x64") throw new Error("仅支持 Windows x64 发版");
  if (git("branch", "--show-current") !== "main" || git("status", "--porcelain")) throw new Error("请先确认 main 分支工作区干净");
  for (const args of [["origin"], ["--push", "origin"]]) {
    const remote = git("remote", "get-url", ...args).replace(/\.git$/, "");
    if (![`git@github.com:${repo}`, `https://github.com/${repo}`].includes(remote)) throw new Error("origin 地址不符");
  }
  const remote = git("ls-remote", "origin", "refs/heads/main", "refs/tags/" + tag);
  if (remote.includes("refs/tags/") || git("tag", "--list", tag)) throw new Error("Tag 已存在");
  const head = remote.match(/^([0-9a-f]+)\s+refs\/heads\/main$/m)?.[1];
  if (!head) throw new Error("未找到远程 main");
  git("merge-base", "--is-ancestor", head, "HEAD");
  const info = JSON.parse(gh("api", "repos/" + repo));
  if (info.private || !info.permissions.push) throw new Error("需要公开仓库及写权限");
  const config = JSON.parse(read("src-tauri/tauri.conf.json")).plugins.updater;
  if (!config.requireSignedVersion || !existsSync(key) || !config.pubkey || read(key + ".pub").trim() !== config.pubkey || config.endpoints[0] !== endpoint)
    throw new Error("检查本地密钥路径、内置公钥和更新地址");
  run(["cargo", "metadata", ...cargoArgs, "--format-version", "1", "--no-deps"]);
}

function build(key: string) {
  run([bun, "run", "verify"], true);
  run([bun, "tauri", "build", "--ci"], true, {
    ...environment,
    TAURI_SIGNING_PRIVATE_KEY: key,
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? "",
  });
}

async function download(url: string) {
  const response = await fetch(url, { signal: AbortSignal.timeout(90_000) });
  if (!response.ok) throw new Error(`${url} HTTP ${response.status}`);
  return Buffer.from(await response.arrayBuffer());
}

async function release() {
  const { dry, requested, notesFile } = parseArgs(process.argv.slice(2));
  const current = JSON.parse(read("package.json")).version;
  const version = nextVersion(current, requested);
  const tag = "v" + version;
  const key = join(homedir(), ".tauri", "creel.key");
  const original = versions.map(read);
  const updated = bump(original, current, version);
  const docs = ["README.md", "README.en.md"];
  const originals = docs.map(read);
  if (originals.some(s => !s.includes(`Creel_${current}_windows_x64.exe`))) {
    throw new Error("中英文 README 下载版本与当前版本不符，请先核对上一版发布状态");
  }
  const paths = [...versions, "CHANGELOG.md"];
  const history = read("CHANGELOG.md");
  let notes;
  if (notesFile) {
    const log = prependRelease(history, current, version, read(notesFile));
    original.push(history);
    updated.push(log);
    notes = releaseNotes(log, version);
    console.log(notes.markdown);
  }
  console.log(`${dry ? "预检" : "发布"} ${repo} ${current} → ${tag}`);
  preflight(tag, key);
  if (dry) return console.log("预检通过，未签名或发布。实际发版需要 --notes-file 和可用的签名密码（如有）。");
  if (!notes) throw new Error("请用 --notes-file 指定更新日志");
  const dir = mkdtempSync(join(tmpdir(), "creel-release-"));
  try {
    const releaseFile = join(dir, "notes.md");
    writeFileSync(releaseFile, notes.markdown);
    if (paths.some((file, i) => read(file) !== original[i])) throw new Error("预检期间版本或更新日志已变动");
    let output;
    try {
      updated.forEach((data, i) => writeFileSync(paths[i], data));
      build(key);
      output = artifacts(version);
      run(["cargo", "run", ...cargoArgs, "--example", "verify_update", "--", output.installer], true);
    } catch (error) {
      // 仅回收仍与脚本写入内容相同的版本变更，保留并发编辑。
      paths.forEach((file, i) => {
        if (read(file) === updated[i]) writeFileSync(file, original[i]);
      });
      throw error;
    }
    const { installer, filename, signature } = output;
    const json = manifest(version, notes.plain, filename, signature);
    const exe = join(dir, filename);
    const sums = join(dir, "SHA256SUMS.txt");
    copyFileSync(installer, exe);
    const digest = (data: Uint8Array) => new Bun.CryptoHasher("sha256").update(data).digest("hex");
    const hash = digest(readFileSync(exe));
    writeFileSync(sums, hash + "  " + filename + "\n");
    if (paths.some((file, i) => read(file) !== updated[i])) throw new Error("发版期间版本或更新日志已变动");
    commit(paths, `chore(release): 升级版本至 ${version}`);
    git("tag", tag);
    git("push", "--atomic", "origin", "main", "refs/tags/" + tag);
    console.log(gh("release", "create", tag, exe, sums, "--repo", repo, "--verify-tag",
      "--title", "Creel " + tag, "--notes-file", releaseFile, ...(version.includes("-") ? ["--prerelease"] : [])));
    if (digest(await download(json.platforms["windows-x86_64"].url)) !== hash)
      throw new Error("线上安装包校验失败，未更新清单");
    if (docs.some((file, i) => read(file) !== originals[i])) throw new Error("发版期间 README 已变动");
    docs.forEach((file, i) => writeFileSync(file, originals[i].replaceAll(current, version)));
    const content = JSON.stringify(json, null, 2) + "\n";
    writeFileSync("latest.json", content);
    commit(["latest.json", ...docs], `chore(updater): 发布 ${version} 更新清单和下载链接`);
    git("push", "origin", "main");
    const live = JSON.parse((await download(endpoint + "?v=" + version)).toString());
    if (JSON.stringify(live) !== JSON.stringify(json)) throw new Error("清单已推送，线上内容待复核");
    console.log("已验证", endpoint, hash);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

if (import.meta.main) {
  await release().catch(error => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
