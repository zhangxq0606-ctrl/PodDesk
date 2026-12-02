import type { DeskStatsSummary, ListenEntry } from "./api";
import { formatDuration } from "./format";

export type StatsRange = "7d" | "30d" | "1y" | "all";

export interface RhythmDot {
  key: string;
  label: string;
  seconds: number;
  active: boolean;
  intensity: number; // 0..1
  topTitle?: string;
}

export interface HourSlot {
  hour: number;
  seconds: number;
  ratio: number; // 0..1
}

export interface HorizonWave {
  width: number;
  height: number;
  baseY: number;
  linePath: string;
  areaPath: string;
  points: { hour: number; x: number; y: number }[];
}

export interface ListeningStats {
  range: StatsRange;
  rangeLabel: string;
  totalSeconds: number;
  durationLabel: string;
  episodeCount: number;
  completedCount: number;
  translatedSeconds: number;
  translatedPct: number;
  activeDays: number;
  recentStreak: number;
  listenedToday: boolean;
  headlinePrefix: string;
  headlineDuration: string;
  headlineSuffix: string;
  headlineText: string;
  subSummary: string;
  dotMode: "day" | "month";
  rhythmDots: RhythmDot[];
  hours: HourSlot[];
  peakHour: number | null;
  peakObservation: string;
}

export const RANGE_META: { id: StatsRange; label: string; prose: string }[] = [
  { id: "7d", label: "近 7 天", prose: "这七天" },
  { id: "30d", label: "近 30 天", prose: "这三十天" },
  { id: "1y", label: "近一年", prose: "这一年" },
  { id: "all", label: "全部", prose: "一路以来" },
];

export function toLocalDayKey(d: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function rangeSinceDay(range: StatsRange, now = new Date()): string {
  if (range === "all") return "";
  const days = range === "7d" ? 6 : range === "30d" ? 29 : 364;
  const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - days);
  return toLocalDayKey(d);
}

function addLocalDays(d: Date, delta: number): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + delta);
}

export function formatHourWindow(hour: number): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(hour)}:00–${pad((hour + 1) % 24)}:00`;
}

function hourObservation(hour: number): string {
  if (hour >= 5 && hour <= 8) return "清晨五到八点，你常伴着早间声音醒来";
  if (hour >= 9 && hour <= 11) return "上午时段，你的书桌最常亮起声音";
  if (hour >= 12 && hour <= 14) return "午间小憩前后，是你常听一会儿的时候";
  if (hour >= 15 && hour <= 17) return "下午三到五点，长内容陪你度过不少时光";
  if (hour >= 18 && hour <= 20) return "傍晚六到八点，是你最常戴上耳机的时候";
  if (hour >= 21 && hour <= 23) return "夜晚九点以后，声音最常在书桌旁亮起";
  return "夜深人静时，偶尔还有一期好内容陪着你";
}

function computeRecentStreak(activeDaySet: Set<string>, now: Date): number {
  const todayKey = toLocalDayKey(now);
  const yesterdayKey = toLocalDayKey(addLocalDays(now, -1));
  let cursor = activeDaySet.has(todayKey)
    ? new Date(now.getFullYear(), now.getMonth(), now.getDate())
    : activeDaySet.has(yesterdayKey)
      ? addLocalDays(now, -1)
      : null;
  if (!cursor) return 0;
  let streak = 0;
  while (activeDaySet.has(toLocalDayKey(cursor))) {
    streak += 1;
    cursor = addLocalDays(cursor, -1);
  }
  return streak;
}

function pickTopTitle(bucket: Map<string, number> | undefined): string | undefined {
  if (!bucket || bucket.size === 0) return undefined;
  let bestTitle: string | undefined;
  let bestSec = -1;
  for (const [title, sec] of bucket.entries()) {
    if (sec > bestSec) {
      bestSec = sec;
      bestTitle = title;
    }
  }
  return bestTitle;
}

export function buildHorizonWave(hours: HourSlot[], width = 760, height = 84): HorizonWave {
  const padX = 12;
  const baseY = height - 10;
  const amp = Math.max(18, Math.min(44, height - 26));
  const smooth = new Array<number>(24).fill(0);
  const kernel = [1, 0.72, 0.36, 0.12];

  for (let h = 0; h < 24; h++) {
    let sum = 0;
    for (let d = -3; d <= 3; d++) {
      const idx = h + d;
      if (idx >= 0 && idx < 24) {
        sum += (hours[idx]?.ratio ?? 0) * kernel[Math.abs(d)];
      }
    }
    smooth[h] = sum;
  }

  const maxSmooth = Math.max(...smooth);
  const stepX = (width - padX * 2) / 23;
  const points = smooth.map((val, hour) => {
    const norm = maxSmooth > 0 ? val / maxSmooth : 0;
    const x = Number((padX + hour * stepX).toFixed(2));
    const y = Number((baseY - norm * amp).toFixed(2));
    return { hour, x, y };
  });

  if (points.length === 0) {
    return { width, height, baseY, linePath: "", areaPath: "", points: [] };
  }

  let d = `M ${points[0].x} ${points[0].y}`;
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[Math.max(0, i - 1)];
    const p1 = points[i];
    const p2 = points[i + 1];
    const p3 = points[Math.min(points.length - 1, i + 2)];

    const cp1x = p1.x + (p2.x - p0.x) / 6;
    const cp1y = Math.min(baseY, Math.max(6, p1.y + (p2.y - p0.y) / 6));
    const cp2x = p2.x - (p3.x - p1.x) / 6;
    const cp2y = Math.min(baseY, Math.max(6, p2.y - (p3.y - p1.y) / 6));
    d += ` C ${cp1x.toFixed(2)} ${cp1y.toFixed(2)}, ${cp2x.toFixed(2)} ${cp2y.toFixed(2)}, ${p2.x} ${p2.y}`;
  }

  const last = points[points.length - 1];
  const areaPath = `${d} L ${last.x} ${baseY} L ${points[0].x} ${baseY} Z`;
  return { width, height, baseY, linePath: d, areaPath, points };
}

export function computeListeningStats(
  entries: ListenEntry[],
  range: StatsRange,
  now = new Date(),
): ListeningStats {
  const meta = RANGE_META.find((r) => r.id === range) ?? RANGE_META[0];
  const since = rangeSinceDay(range, now);
  const filtered = entries.filter((e) => e.seconds > 0 && (!since || e.day >= since));

  let totalSeconds = 0;
  let translatedSeconds = 0;
  const episodeSet = new Set<string>();
  const completedSet = new Set<string>();
  const dayTotals = new Map<string, number>();
  const dayTitles = new Map<string, Map<string, number>>();
  const monthTotals = new Map<string, number>();
  const monthTitles = new Map<string, Map<string, number>>();
  const hourBuckets = new Array<number>(24).fill(0);

  for (const row of filtered) {
    totalSeconds += row.seconds;
    if (row.translated) translatedSeconds += row.seconds;
    episodeSet.add(row.episodeId);
    if (row.completed) completedSet.add(row.episodeId);

    const isStandalone = !row.showTitle.trim() || row.kind === "single" || row.showId === "single";
    const epTitle = row.episodeTitle || row.showTitle || "未命名单集";

    dayTotals.set(row.day, (dayTotals.get(row.day) ?? 0) + row.seconds);
    let dTitles = dayTitles.get(row.day);
    if (!dTitles) {
      dTitles = new Map();
      dayTitles.set(row.day, dTitles);
    }
    dTitles.set(epTitle, (dTitles.get(epTitle) ?? 0) + row.seconds);

    const monthKey = row.day.slice(0, 7);
    if (monthKey.length === 7) {
      monthTotals.set(monthKey, (monthTotals.get(monthKey) ?? 0) + row.seconds);
      let mTitles = monthTitles.get(monthKey);
      if (!mTitles) {
        mTitles = new Map();
        monthTitles.set(monthKey, mTitles);
      }
      const mLabel = isStandalone ? epTitle : row.showTitle;
      mTitles.set(mLabel, (mTitles.get(mLabel) ?? 0) + row.seconds);
    }

    if (row.hour >= 0 && row.hour < 24) {
      hourBuckets[row.hour] += row.seconds;
    }
  }

  const activeDaySet = new Set(dayTotals.keys());
  const activeDays = activeDaySet.size;
  const listenedToday = activeDaySet.has(toLocalDayKey(now));
  const recentStreak = computeRecentStreak(activeDaySet, now);
  const episodeCount = episodeSet.size;
  const completedCount = completedSet.size;
  const translatedPct = totalSeconds > 0 ? Math.round((translatedSeconds / totalSeconds) * 100) : 0;

  const durationLabel =
    totalSeconds <= 0
      ? "0 分钟"
      : totalSeconds < 60
        ? `${Math.max(1, Math.round(totalSeconds))} 秒`
        : formatDuration(totalSeconds);

  const maxHourSec = Math.max(...hourBuckets);
  const peakHour = totalSeconds > 0 && maxHourSec > 0 ? hourBuckets.indexOf(maxHourSec) : null;
  const hours: HourSlot[] = hourBuckets.map((sec, hour) => ({
    hour,
    seconds: sec,
    ratio: maxHourSec > 0 ? sec / maxHourSec : 0,
  }));

  const dotMode: "day" | "month" = range === "7d" || range === "30d" ? "day" : "month";
  const rhythmDots: RhythmDot[] = [];
  if (dotMode === "day") {
    const count = range === "7d" ? 7 : 30;
    const rawDots: { key: string; label: string; seconds: number; topTitle?: string }[] = [];
    for (let i = count - 1; i >= 0; i--) {
      const d = addLocalDays(now, -i);
      const key = toLocalDayKey(d);
      const label = i === 0 ? "今天" : i === 1 ? "昨天" : `${d.getMonth() + 1}月${d.getDate()}日`;
      rawDots.push({
        key,
        label,
        seconds: dayTotals.get(key) ?? 0,
        topTitle: pickTopTitle(dayTitles.get(key)),
      });
    }
    const maxDay = Math.max(1, ...rawDots.map((d) => d.seconds));
    for (const d of rawDots) {
      rhythmDots.push({
        key: d.key,
        label: d.label,
        seconds: d.seconds,
        active: d.seconds > 0,
        intensity: d.seconds > 0 ? Math.max(0.28, d.seconds / maxDay) : 0,
        topTitle: d.topTitle,
      });
    }
  } else {
    const rawMonths: { key: string; label: string; seconds: number; topTitle?: string }[] = [];
    for (let i = 11; i >= 0; i--) {
      const d = new Date(now.getFullYear(), now.getMonth() - i, 1);
      const key = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}`;
      const label = `${d.getFullYear()} 年 ${d.getMonth() + 1} 月`;
      rawMonths.push({
        key,
        label,
        seconds: monthTotals.get(key) ?? 0,
        topTitle: pickTopTitle(monthTitles.get(key)),
      });
    }
    const maxMonth = Math.max(1, ...rawMonths.map((m) => m.seconds));
    for (const m of rawMonths) {
      rhythmDots.push({
        key: m.key,
        label: m.label,
        seconds: m.seconds,
        active: m.seconds > 0,
        intensity: m.seconds > 0 ? Math.max(0.28, m.seconds / maxMonth) : 0,
        topTitle: m.topTitle,
      });
    }
  }

  const headlinePrefix = totalSeconds > 0 ? `${meta.prose}，把` : "";
  const headlineDuration = totalSeconds > 0 ? durationLabel : "";
  const headlineSuffix = totalSeconds > 0 ? "留给了好内容" : "";
  const headlineText =
    totalSeconds > 0
      ? `${meta.prose}，把 ${durationLabel} 留给了好内容`
      : "书桌已备好，放一期喜欢的声音开始吧";

  let subSummary: string;
  if (totalSeconds <= 0) {
    subSummary = "点击播放任意音频或视频，这里会悄悄为你记下陪伴的时光";
  } else {
    const basePart =
      completedCount > 0
        ? `听过 ${episodeCount} 期内容，其中 ${completedCount} 期已完整听完`
        : `静静听过 ${episodeCount} 期内容`;
    const subPart =
      translatedSeconds > 0 && translatedPct >= 20 ? ` · ${translatedPct}% 借双语字幕听懂` : "";
    subSummary = `${basePart}${subPart}`;
  }

  const peakObservation =
    peakHour !== null ? hourObservation(peakHour) : "还没有明显的偏好时段，随时想听就听";

  return {
    range,
    rangeLabel: meta.label,
    totalSeconds,
    durationLabel,
    episodeCount,
    completedCount,
    translatedSeconds,
    translatedPct,
    activeDays,
    recentStreak,
    listenedToday,
    headlinePrefix,
    headlineDuration,
    headlineSuffix,
    headlineText,
    subSummary,
    dotMode,
    rhythmDots,
    hours,
    peakHour,
    peakObservation,
  };
}

export function formatSlotDuration(seconds: number): string {
  if (seconds <= 0) return "0 分钟";
  if (seconds < 60) return `${Math.max(1, Math.round(seconds))} 秒`;
  return formatDuration(seconds);
}

export function buildDigestText(stats: ListeningStats, desk?: DeskStatsSummary | null): string {
  const parts = [
    `累计收听 ${stats.durationLabel}`,
    `听过 ${stats.episodeCount} 期${stats.completedCount > 0 ? `（听完 ${stats.completedCount} 期）` : ""}`,
  ];
  if (desk && desk.questionsCount > 0) {
    parts.push(`与 AI 探讨 ${desk.questionsCount} 次`);
  }
  return [`PodDesk 声音小记 · ${stats.rangeLabel}`, parts.join(" · ")].join("\n");
}
