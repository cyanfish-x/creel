import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { releaseNotes, repo } from "./changelog";
export const endpoint = `https://raw.githubusercontent.com/${repo}/main/latest.json`;

export function artifacts(version: string) {
  const dir = "src-tauri/target/release/bundle/nsis";
  const installer = join(dir, `Creel_${version}_x64-setup.exe`);
  if (!existsSync(installer) || !existsSync(installer + ".sig")) {
    throw new Error(`缺少 ${installer} 或对应签名`);
  }
  return {
    installer,
    signature: readFileSync(installer + ".sig", "utf8").trim(),
    filename: `Creel_${version}_windows_x64.exe`,
  };
}

export function manifest(version: string, notes: string, filename: string, signature: string) {
  if (!signature || !notes.trim()) throw new Error("签名及更新日志均不能为空");
  return {
    version, notes, pub_date: new Date().toISOString(),
    platforms: {
      "windows-x86_64": {
        signature,
        url: `https://github.com/${repo}/releases/download/v${version}/${filename}`,
      },
    },
  };
}

// 已上传安装包但尚未提交清单时，可单独恢复这一步。
if (import.meta.main) {
  const { version } = JSON.parse(readFileSync("package.json", "utf8"));
  const { filename, signature } = artifacts(version);
  const notes = releaseNotes(readFileSync("CHANGELOG.md", "utf8"), version);
  const json = manifest(version, notes.plain, filename, signature);
  writeFileSync("latest.json", JSON.stringify(json, null, 2) + "\n");
}
