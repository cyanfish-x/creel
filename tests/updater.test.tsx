import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nProvider } from "../src/i18n";
import { zhCN } from "../src/locales/zh-CN";
import { DEFAULT_SETTINGS } from "../src/settings";
import { SettingsDialog } from "../src/SettingsDialog";
import capabilities from "../src-tauri/capabilities/default.json";
import {
  computeDownloadPercent,
  formatUpdateDescription,
  initialUpdateState,
  isUpdaterConfigError,
  readCurrentVersion,
} from "../src/updater";

describe("updater helpers", () => {
  test("initialUpdateState defaults to idle", () => {
    expect(initialUpdateState("0.1.0-alpha.3")).toEqual({
      status: "idle",
      currentVersion: "0.1.0-alpha.3",
    });
  });

  test("computeDownloadPercent clamps and handles missing length", () => {
    expect(computeDownloadPercent(50, 200)).toBe(25);
    expect(computeDownloadPercent(300, 200)).toBe(100);
    expect(computeDownloadPercent(0, 0)).toBeUndefined();
    expect(computeDownloadPercent(100, undefined)).toBeUndefined();
  });

  test("isUpdaterConfigError matches missing pubkey but never masks invalid signatures", () => {
    expect(isUpdaterConfigError("failed to parse public key")).toBe(true);
    expect(isUpdaterConfigError("pubkey is empty")).toBe(true);
    expect(isUpdaterConfigError("updater is not configured")).toBe(true);
    expect(isUpdaterConfigError("invalid signature")).toBe(false);
    expect(isUpdaterConfigError("network timeout")).toBe(false);
  });

  test("formatUpdateDescription handles desktop, idle, progress, and errors", () => {
    const about = zhCN.settings.about;
    expect(formatUpdateDescription(initialUpdateState(), false, about)).toBe(
      about.updateDesktopOnly,
    );
    expect(formatUpdateDescription(initialUpdateState("0.1.0"), true, about)).toBe(
      about.updateIdle,
    );
    expect(
      formatUpdateDescription(
        { status: "available", currentVersion: "0.1.0", version: "0.2.0" },
        true,
        about,
      ),
    ).toBe(about.updateAvailable("0.2.0"));
    expect(
      formatUpdateDescription(
        { status: "downloading", currentVersion: "0.1.0", progress: 42 },
        true,
        about,
      ),
    ).toBe(about.updateDownloading(42));
    expect(
      formatUpdateDescription(
        { status: "error", currentVersion: "0.1.0", error: "timeout" },
        true,
        about,
      ),
    ).toBe(about.updateError("timeout"));
  });

  test("readCurrentVersion returns empty string outside Tauri", async () => {
    expect(await readCurrentVersion()).toBe("");
  });
});

describe("SettingsDialog about section", () => {
  test("renders brand card, links, and avoids repeated update labels", () => {
    const html = renderToStaticMarkup(
      <I18nProvider preference="zh-CN">
        <SettingsDialog
          open
          onClose={() => {}}
          settings={DEFAULT_SETTINGS}
          onChange={() => {}}
          initialSection="about"
        />
      </I18nProvider>,
    );
    expect(html).toContain("版本与更新");
    expect(html).toContain("Creel");
    expect(html).toContain("相关链接");
    const repo = "https://github.com/cyanfish-x/creel";
    const urls = [repo + "/releases", repo, repo + "/issues"];
    const links = Array.from(html.matchAll(/<a [^>]*href="([^"]+)"[^>]*>/g));
    expect(links.map((match) => match[1])).toEqual(urls);
    for (const [tag] of links) expect(tag).toContain('target="_blank"');
    const opener = capabilities.permissions.find(
      (permission) => typeof permission === "object" && permission.identifier === "opener:allow-open-url",
    );
    expect(opener?.allow.map(({ url }) => url).sort()).toEqual([
      ...urls,
      "https://github.com/openai/codex/releases",
      "https://antigravity.google/docs/changelog/?tab=cli",
    ].sort());
    expect(html).toContain("问题反馈");
    expect(html).not.toContain("软件更新");
  });
});
