import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { DEFAULT_SETTINGS } from "../src/settings";
import { SettingsDialog } from "../src/SettingsDialog";
import {
  formatBytes,
  formatCleanupFeedback,
  formatStorageSummary,
  limitToSelectValue,
  parseOptionalLimit,
  type StorageStats,
} from "../src/storage";

const sampleStats: StorageStats = {
  dir: "D:\\creel-attachments",
  isDefault: false,
  totalBytes: 128 * 1024 * 1024,
  fileCount: 214,
  orphanBytes: 2 * 1024 * 1024,
  orphanCount: 3,
  maxTotalBytes: 500 * 1024 * 1024,
  maxAgeDays: 30,
};

describe("storage helpers", () => {
  test("formats byte sizes and summaries clearly", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(128 * 1024 * 1024)).toBe("128 MB");
    expect(formatBytes(1.5 * 1024 * 1024 * 1024)).toBe("1.5 GB");

    expect(formatStorageSummary(sampleStats)).toContain("128 MB · 214 张图片");
    expect(formatStorageSummary(sampleStats)).toContain("3 个可清理");
    expect(formatStorageSummary({ ...sampleStats, orphanCount: 0 })).toBe(
      "128 MB · 214 张图片",
    );
  });

  test("converts optional policy limits safely", () => {
    expect(limitToSelectValue(null)).toBe("unlimited");
    expect(limitToSelectValue(30)).toBe("30");
    expect(parseOptionalLimit("unlimited")).toBeNull();
    expect(parseOptionalLimit("7")).toBe(7);
    expect(parseOptionalLimit("0")).toBeNull();
  });

  test("formats cleanup feedback messages", () => {
    expect(
      formatCleanupFeedback(
        { removedFiles: 0, freedBytes: 0, stats: sampleStats },
        "expired",
      ),
    ).toBe("没有发现可清理的过期或临时图片");
    expect(
      formatCleanupFeedback(
        { removedFiles: 4, freedBytes: 3 * 1024 * 1024, stats: sampleStats },
        "expired",
      ),
    ).toBe("已清理 4 个文件，释放 3.0 MB");
    expect(
      formatCleanupFeedback(
        { removedFiles: 10, freedBytes: 12 * 1024 * 1024, stats: sampleStats },
        "all",
      ),
    ).toBe("已清空 10 个文件，释放 12.0 MB");
  });
});

describe("SettingsDialog storage section", () => {
  test("renders storage overview, policy, manual cleanup cards and custom dir controls", () => {
    const html = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="storage"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        storageStats={sampleStats}
        storageNotice="已清理 3 个文件，释放 2.0 MB"
        onPickStorageDir={() => {}}
        onResetStorageDir={() => {}}
        onOpenStorageDir={() => {}}
        onUpdateStoragePolicy={() => {}}
        onCleanupStorage={() => {}}
      />,
    );

    expect(html).toContain("数据与存储");
    expect(html).toContain("存储管理");
    expect(html).toContain("占用概览");
    expect(html).toContain("128 MB · 214 张图片");
    expect(html).toContain("D:\\creel-attachments");
    expect(html).toContain("自定义");
    expect(html).toContain("更改位置…");
    expect(html).toContain("打开文件夹");
    expect(html).toContain("恢复默认");
    expect(html).toContain("自动清理策略");
    expect(html).toContain("空间上限");
    expect(html).toContain("保留时长");
    expect(html).toContain("手动释放空间");
    expect(html).toContain("清理过期与临时图片");
    expect(html).toContain("清空全部图片附件");
    expect(html).toContain("已清理 3 个文件，释放 2.0 MB");
  });

  test("hides reset button for default directory and renders error cleanly", () => {
    const html = renderToStaticMarkup(
      <SettingsDialog
        open={true}
        initialSection="storage"
        onClose={() => {}}
        settings={DEFAULT_SETTINGS}
        onChange={() => {}}
        storageStats={{ ...sampleStats, isDefault: true, orphanCount: 0 }}
        storageError="不能直接选择磁盘根目录"
      />,
    );

    expect(html).toContain("默认");
    expect(html).not.toContain("恢复默认");
    expect(html).toContain("不能直接选择磁盘根目录");
  });
});
