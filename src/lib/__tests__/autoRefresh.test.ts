import { describe, expect, it } from "vitest";
import {
  AUTO_REFRESH_STARTUP_COOLDOWN_MS,
  formatAutoRefreshStatus,
  parseAutoRefreshTimestamp,
  shouldRunStartupAutoRefresh,
  summarizeAutoRefresh,
} from "../autoRefresh";

describe("autoRefresh helpers", () => {
  it("parses shared timestamps defensively", () => {
    expect(parseAutoRefreshTimestamp("1735000000000")).toBe(1735000000000);
    expect(parseAutoRefreshTimestamp(undefined)).toBe(0);
    expect(parseAutoRefreshTimestamp("")).toBe(0);
    expect(parseAutoRefreshTimestamp("abc")).toBe(0);
    expect(parseAutoRefreshTimestamp("-5")).toBe(0);
    expect(parseAutoRefreshTimestamp("Infinity")).toBe(0);
  });

  it("only runs on startup when enabled, subscribed, online and outside cooldown", () => {
    const nowMs = 1_700_000_000_000;
    const base = { enabled: true, hasShows: true, nowMs, online: true, lastAttemptAt: 0 };
    expect(shouldRunStartupAutoRefresh(base)).toBe(true);
    expect(shouldRunStartupAutoRefresh({ ...base, enabled: false })).toBe(false);
    expect(shouldRunStartupAutoRefresh({ ...base, hasShows: false })).toBe(false);
    expect(shouldRunStartupAutoRefresh({ ...base, online: false })).toBe(false);
    // 10-minute shared cooldown blocks F5 / multi-tab startup storms (and future clock skew)
    expect(
      shouldRunStartupAutoRefresh({ ...base, lastAttemptAt: nowMs - (AUTO_REFRESH_STARTUP_COOLDOWN_MS - 1000) }),
    ).toBe(false);
    expect(
      shouldRunStartupAutoRefresh({ ...base, lastAttemptAt: nowMs - AUTO_REFRESH_STARTUP_COOLDOWN_MS }),
    ).toBe(true);
    expect(shouldRunStartupAutoRefresh({ ...base, lastAttemptAt: nowMs + 60_000 })).toBe(false);
  });

  it("summarizes backend outcomes including partial and total failures", () => {
    expect(summarizeAutoRefresh({ shows: 5, newEpisodes: 3 })).toEqual({
      success: true,
      text: "发现 3 个新单集",
    });
    expect(summarizeAutoRefresh({ shows: 5, newEpisodes: 0, failed: 1 })).toEqual({
      success: true,
      text: "已是最新（1 个源暂不可用）",
    });
    expect(summarizeAutoRefresh({ shows: 0, newEpisodes: 0, failed: 5 }).success).toBe(false);
    expect(summarizeAutoRefresh({ shows: 0, newEpisodes: 0, skipped: true }).text).toContain("已跳过");
  });

  it("formats status line with local HH:MM", () => {
    const at = new Date(2026, 11, 27, 9, 5).getTime();
    expect(formatAutoRefreshStatus(at, "已是最新")).toBe("09:05 · 已是最新");
  });
});
