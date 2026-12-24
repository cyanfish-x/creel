import { readdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { resolve, join } from "node:path";

const ROOT = resolve(import.meta.dir, "..");
const REPO = "cyanfish-x/creel";
const NSIS_DIR = join(ROOT, "src-tauri", "target", "release", "bundle", "nsis");
const OUT_FILE = join(ROOT, "latest.json");

const pkg = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8")) as {
  version: string;
};
const version = pkg.version;
const tag = `v${version}`;

if (!existsSync(NSIS_DIR)) {
  console.error(`未找到 NSIS 构建目录：${NSIS_DIR}`);
  console.error("请先配置签名私钥并运行：bun tauri build");
  process.exit(1);
}

const files = readdirSync(NSIS_DIR);
const matches = files.filter((f) => f.endsWith(".exe.sig") && f.includes(version));
if (matches.length === 0) {
  console.error(`在 ${NSIS_DIR} 中未找到匹配版本 ${version} 的 .exe.sig 签名文件。`);
  console.error("请确认 tauri.conf.json 已填入 pubkey，且构建时已设置 TAURI_SIGNING_PRIVATE_KEY。");
  process.exit(1);
}
if (matches.length > 1) {
  console.error(`在 ${NSIS_DIR} 中找到多个匹配版本 ${version} 的签名文件：${matches.join(", ")}`);
  console.error("请清理旧的构建产物后重试。");
  process.exit(1);
}
const sigFile = matches[0];

const installerFile = sigFile.slice(0, -4);
if (!files.includes(installerFile)) {
  console.error(`找到签名文件 ${sigFile}，但缺少对应安装包 ${installerFile}。`);
  process.exit(1);
}

const signature = readFileSync(join(NSIS_DIR, sigFile), "utf8").trim();
const notes = process.argv.slice(2).join(" ").trim() || `Creel ${tag}`;
const url = `https://github.com/${REPO}/releases/download/${tag}/${encodeURIComponent(installerFile)}`;

const manifest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: {
    "windows-x86_64": {
      signature,
      url,
    },
  },
};

writeFileSync(OUT_FILE, JSON.stringify(manifest, null, 2) + "\n", "utf8");
console.log(`已生成 ${OUT_FILE}`);
console.log(`- 版本: ${tag}`);
console.log(`- 安装包: ${join(NSIS_DIR, installerFile)}`);
console.log(`- 下一步: 将安装包与 latest.json 一并上传至 GitHub Release ${tag}（注意勾选为 Latest 而非 Pre-release，/releases/latest/download/latest.json 才会生效）。`);
