import { describe, expect, it } from "vitest";
import type { ListenEntry } from "../api";
import { buildDigestText, buildHorizonWave, computeListeningStats } from "../stats";

function makeEntry(overrides: Partial<ListenEntry> = {}): ListenEntry {
  return {
    day: "2026-12-02",
    hour: 21,
    episodeId: "ep-1",
    showId: "show-1",
    seconds: 600,
    translated: true,
    showTitle: "Dwarkesh Podcast",
    kind: "youtube",
    cover: "https://example.com/a.jpg",
    episodeTitle: "An honest conversation",
    video: true,
    duration: 3600,
    progress: 600,
    published: 1700000000000,
    completed: false,
    ...overrides,
  };
}

describe("computeListeningStats", () => {
  const now = new Date(2026, 11, 2, 14, 0, 0); // 2026-12-02

  it("handles empty state calmly without zeros overload", () => {
    const stats = computeListeningStats([], "7d", now);
    expect(stats.totalSeconds).toBe(0);
    expect(stats.episodeCount).toBe(0);
    expect(stats.peakHour).toBeNull();
    expect(stats.rhythmDots).toHaveLength(7);
  });

  it("filters by time window, captures day memories, and builds smooth non-dipping horizon wave", () => {
    const entries: ListenEntry[] = [
      makeEntry({ day: "2026-11-20", episodeId: "ep-old", seconds: 900 }),
      makeEntry({ day: "2026-12-01", hour: 21, episodeId: "ep-1", seconds: 1800, completed: true }),
      makeEntry({ day: "2026-11-30", hour: 21, episodeId: "ep-2", seconds: 600, translated: false }),
      makeEntry({
        day: "2026-12-01",
        hour: 9,
        episodeId: "ep-single-1",
        showId: "single",
        showTitle: "单集",
        kind: "single",
        episodeTitle: "Standalone Talk",
        seconds: 1200,
        translated: true,
      }),
    ];

    const s7 = computeListeningStats(entries, "7d", now);
    expect(s7.totalSeconds).toBe(3600);
    expect(s7.episodeCount).toBe(3);
    expect(s7.completedCount).toBe(1);
    expect(s7.activeDays).toBe(2);
    expect(s7.recentStreak).toBe(2);
    expect(s7.translatedPct).toBe(83);
    expect(s7.peakHour).toBe(21);
    expect(s7.subSummary).toContain("83% 借双语字幕听懂");

    const yesterdayDot = s7.rhythmDots.find((d) => d.key === "2026-12-01");
    expect(yesterdayDot?.topTitle).toBe("An honest conversation");

    const wave = buildHorizonWave(s7.hours);
    expect(wave.points).toHaveLength(24);
    expect(wave.points[21].y).toBeLessThan(wave.baseY);
    expect(wave.points[20].y).toBeLessThan(wave.baseY);
    expect(wave.points.every((p) => p.y <= wave.baseY)).toBe(true);

    const sAll = computeListeningStats(entries, "all", now);
    expect(sAll.totalSeconds).toBe(4500);
    expect(sAll.dotMode).toBe("month");
    expect(sAll.rhythmDots).toHaveLength(12);

    const digest = buildDigestText(s7, { questionsCount: 12, firstDay: "2026-11-20" });
    expect(digest).toContain("PodDesk 声音小记 · 近 7 天");
    expect(digest).toContain("与 AI 探讨 12 次");
  });
});
