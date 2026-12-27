import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { join, relative, resolve } from "node:path";

const out = resolve("coverage");
const rust = resolve("src-tauri");
function run(cmd: string[], cwd = process.cwd(), capture = false, env = process.env) {
  const result = Bun.spawnSync(cmd, { cwd, env, stdout: capture ? "pipe" : "inherit", stderr: "inherit" });
  if (!result.success) throw new Error(cmd[0] + " 执行失败，退出码 " + result.exitCode);
  return capture ? result.stdout.toString().trim() : "";
}

const host = run(["rustc", "-vV"], rust, true).match(/^host: (.+)$/m)?.[1];
if (!host) throw new Error("无法识别 Rust 工具链");
const bin = join(run(["rustc", "--print", "sysroot"], rust, true), "lib/rustlib", host, "bin");
function llvm(tool: string) {
  const path = join(bin, tool + (process.platform === "win32" ? ".exe" : ""));
  if (!existsSync(path)) throw new Error("请运行 rustup component add llvm-tools-preview");
  return path;
}
const profdata = llvm("llvm-profdata");
const cov = llvm("llvm-cov");
mkdirSync(out, { recursive: true });
const temp = mkdtempSync(join(out, "run-"));
try {
  run([process.execPath, "test", "--coverage", "--coverage-reporter=lcov", "--coverage-dir=" + temp]);
  const artifacts = run(["cargo", "rustc", "--locked", "--profile", "test", "--bin", "creel",
    "--message-format=json-render-diagnostics", "--", "-C", "instrument-coverage"], rust, true);
  const test = artifacts.split("\n").map(line => JSON.parse(line)).find(
    item => item.target?.name === "creel" && item.profile?.test && item.executable,
  );
  if (!test) throw new Error("未找到 Rust 测试程序");
  run([test.executable], rust, false, { ...process.env, LLVM_PROFILE_FILE: join(temp, "%p-%m.profraw") });
  const files = readdirSync(temp).filter(f => f.endsWith(".profraw")).map(f => join(temp, f));
  if (!files.length) throw new Error("没有生成插桩数据");
  const merged = join(temp, "rust.profdata");
  run([profdata, "merge", "-sparse", "-o", merged, ...files]);
  const backend = run([cov, "export", test.executable, "-instr-profile=" + merged, "-format=lcov"], rust, true);
  const frontend = await Bun.file(join(temp, "lcov.info")).text();
  const previous = Bun.file(join(out, "counts.json"));
  const baseline = new Map<string, number[]>(await previous.exists() ? await previous.json() : []);
  const snapshot = new Map<string, number[]>();
  const report = [
    "# Creel 离线测试覆盖率", "",
    "按 LCOV 计数加权。未加载文件单列，不计入分母。Rust 排除独立 tests.rs，保留内嵌测试。未统计分支及桌面验收。变化为相对本地上次成功采集的行覆盖率百分点，首次出现记为 —。", "",
  ];
  for (const [title, dir, pattern, data] of [
    ["前端", "src", "**/*.{ts,tsx}", frontend],
    ["Rust", "src-tauri/src", "**/*.rs", backend],
  ]) {
    const missing = new Set([...new Bun.Glob(pattern).scanSync(dir)]
      .map(p => p.replaceAll("\\", "/")).filter(p => !p.endsWith(".d.ts") && !/(^|\/)tests\.rs$/.test(p)));
    const rows = [];
    for (const record of data.split("end_of_record")) {
      const source = record.match(/^SF:(.+)$/m)?.[1];
      if (!source) continue;
      const name = relative(dir, source).replaceAll("\\", "/");
      if (!missing.delete(name)) continue;
      const counts = ["LH", "LF", "FNH", "FNF"].map(key => {
        const value = record.match(new RegExp("^" + key + ":(\\d+)", "m"));
        if (!value) throw new Error(name + " 缺失 " + key);
        return Number(value[1]);
      });
      rows.push({ name, counts });
    }
    if (!rows.length) throw new Error(title + " 未匹配任何源码");
    rows.sort((a,b) => (b.counts[1]-b.counts[0]) - (a.counts[1]-a.counts[0]));
    const totals = rows[0].counts.map((_, i) => rows.reduce((sum, r) => sum + r.counts[i], 0));
    report.push("## " + title, "", "未进入报告：" + ([...missing].sort().join("、") || "无"),
      "", "| 文件 | 行 | 函数 | 未命中行 | 变化 |", "|---|---:|---:|---:|---:|");
    const pct = (n: number, d: number) => d ? n + "/" + d + " (" + (100*n/d).toFixed(2) + "%)" : "—";
    for (const { name, counts: [lh, lf, fh, ff] } of [{name:"合计", counts:totals}, ...rows]) {
      const key = dir + "/" + name;
      snapshot.set(key, [lh, lf]);
      const prior = baseline.get(key);
      const delta = prior?.[1] && lf ? (100 * (lh / lf - prior[0] / prior[1])).toFixed(2) : "—";
      report.push(["", name, pct(lh, lf), pct(fh, ff), lf-lh, delta, ""].join(" | ").trim());
    }
    report.push("");
    console.log(title, "行", pct(totals[0], totals[1]), "函数", pct(totals[2], totals[3]), "未收录", missing.size);
  }
  await Bun.write(join(out, "frontend.info"), frontend);
  await Bun.write(join(out, "rust.info"), backend);
  await Bun.write(join(out, "report.md"), report.join("\n"));
  await Bun.write(previous, JSON.stringify([...snapshot]));
} finally {
  rmSync(temp, { recursive: true, force: true });
}
