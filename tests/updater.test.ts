import { describe, expect, test } from "bun:test";
import {
  computeDownloadPercent,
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

  test("isUpdaterConfigError detects missing or invalid signing key errors", () => {
    expect(isUpdaterConfigError("failed to parse public key")).toBe(true);
    expect(isUpdaterConfigError("pubkey is empty")).toBe(true);
    expect(isUpdaterConfigError("network timeout")).toBe(false);
  });

  test("readCurrentVersion returns empty string outside Tauri", async () => {
    expect(await readCurrentVersion()).toBe("");
  });
});
