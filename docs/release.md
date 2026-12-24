# Creel Windows x64 发版

## Agent 执行入口

用户明确要求“发版”时，执行下列流程。仅咨询、预检、准备发版或明确要求不发布时，止于相应范围。

1. 读 `git status -sb`、`git remote -v`、`git log origin/main..HEAD --oneline`，核对将随 main 推送的提交。检查 GitHub 最近 Release 与本地版本是否一致。未完成的发版先按下文恢复。不要夹带其他工作。
2. 查看 `git log v<当前版本>..HEAD --oneline` 及相关 diff，按实际用户可见变化整理简短中文更新日志。保存为仓库外的临时 UTF-8 文件（如 `$env:TEMP\creel-notes.md`），使用纯文本分行，供 GitHub 和应用共用。首次带公钥的版本要说明旧客户端需手动下载安装。
3. 执行预检和发布。若用户给出版本，两条命令都在 release 后追加相同的版本号（去掉 v）。省略时仅递增 alpha 序号。正式版或更换通道需明确目标。所有客户端共用一个清单，后续更高的预览版也会向正式版用户提示，分流前请重新评估。
4. 核实 GitHub Release、安装包、校验文件、main 根目录清单与远程提交。清理本次临时日志文件，汇报版本、下载链接、SHA-256、验证结果和未完成项。

```powershell
$env:Path = "$HOME\.cargo\bin;$env:Path"
bun run release --dry-run
# 只在预检通过且已获发版授权后执行
bun run release --notes-file "$env:TEMP\creel-notes.md"
```

## 前置条件

- 已安装项目依赖、MSVC Rust、Windows SDK、Git、已登录的 GitHub CLI。默认使用公开仓库 `cyanfish-x/creel` 的 main 分支。工作区应干净，本地历史包含远程 main，目标 Tag 未占用。
- 私钥 `~/.tauri/creel.key` 与同目录的 `creel.key.pub` 配对，公钥内容须与 [Tauri 配置](../src-tauri/tauri.conf.json)一致。勿打印、提交或重新生成私钥。预检只检查文件存在和公钥一致性，不验证密码、实际签名或远程分支保护。
- 若私钥有密码，使用本机安全凭据注入当前发布进程的 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。缺少时请用户在本机提供，禁止索要聊天明文、写入仓库或命令参数。未加密的密钥无需设置。签名用于应用内更新，Windows 发布者签名另行管理。

## 发布顺序与中断恢复

[发版脚本](../scripts/release.ts) 同步 package.json、Cargo.toml、Cargo.lock，执行 `bun run verify` 和 Tauri NSIS 构建。[验签程序](../src-tauri/examples/verify_update.rs) 校验安装包、签名及签名中的版本。通过后才提交版本并原子推送 main 与 Tag。GitHub Release 上传安装包和 SHA256SUMS.txt，带预发布后缀的版本标记为 Pre-release。

脚本下载公开安装包核对哈希，再提交两份 README 的下载链接和根目录 `latest.json`，推送后回读 [Raw 清单](https://raw.githubusercontent.com/cyanfish-x/creel/main/latest.json)。清单里的签名取自 .exe.sig。首次成功发布前没有清单，手动检查可能失败。独立的第二次提交避免安装包尚不可用时向用户提示更新，也允许预览版绕开 GitHub Latest 筛选。

- 版本提交前失败，检查工作区及报错，脚本会尝试还原它写入且未被改动的版本文件。修复后重新预检。
- 已有版本提交或 Tag 时，先核对本地和远程提交、Tag、Release 草稿及资产。继续同一版本缺失的步骤，禁止盲目递增、移动 Tag 或覆盖已发布安装包。沿用原始签名产物，缺失时先核对已上传文件与本地副本的 SHA-256。
- Release 已上传时，确认公开下载文件与验签通过的文件逐字节一致，再运行 `bun scripts/make-latest-json.ts "更新日志"` [生成清单](../scripts/make-latest-json.ts)，核对并提交下载链接及清单。若仅 Raw 返回旧内容，先核对远程 main 后等待缓存刷新，不重复发版。

## 客户端验收

打包的桌面端启动 10 秒后检查，每 6 小时复查。开发模式只支持手动检查。后台失败不弹窗，发现更新时设置入口和版本页导航显示红点。只有点击“更新并重启”才下载安装。使用隔离目录和测试密钥验证旧版本发现新版本、日志、错误签名拒绝和状态清理，禁止向真实 main 推送测试清单。
