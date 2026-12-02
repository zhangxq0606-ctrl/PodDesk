import { useEffect, useId, useMemo, useState } from "react";
import { Check, Copy } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { api, type DeskStatsSummary, type ListenEntry } from "../lib/api";
import {
  buildDigestText,
  buildHorizonWave,
  computeListeningStats,
  formatHourWindow,
  formatSlotDuration,
  RANGE_META,
  type StatsRange,
} from "../lib/stats";
import { getCachedTitleZh } from "../lib/zh";
import { useStore } from "../store";

function EmptyWaveArt() {
  return (
    <svg className="stats-empty-wave" viewBox="0 0 210 46" fill="none" aria-hidden="true">
      <line x1="6" y1="36" x2="204" y2="36" stroke="currentColor" strokeWidth="1" opacity="0.55" />
      <path
        d="M 10 36 C 42 36, 58 26, 78 21 C 96 17, 110 10, 128 16 C 146 22, 166 36, 200 36"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        opacity="0.72"
      />
    </svg>
  );
}

export function StatsView() {
  const { go, starredCount, notify, titleDisplayMode } = useStore(
    useShallow((s) => ({
      go: s.go,
      starredCount: s.starredEpisodes.length,
      notify: s.notify,
      titleDisplayMode: s.prefs.titleDisplayMode,
    })),
  );

  const gradId = useId();
  const [entries, setEntries] = useState<ListenEntry[] | null>(null);
  const [desk, setDesk] = useState<DeskStatsSummary | null>(null);
  const [range, setRange] = useState<StatsRange>("7d");
  const [hoveredHour, setHoveredHour] = useState<number | null>(null);
  const [hoveredDotIdx, setHoveredDotIdx] = useState<number | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    let alive = true;
    void api
      .getListens("")
      .then((res) => {
        if (!alive) return;
        setEntries(res.items);
        setDesk(res.desk ?? null);
      })
      .catch(() => {
        if (alive) setEntries([]);
      });
    return () => {
      alive = false;
    };
  }, []);

  const stats = useMemo(() => computeListeningStats(entries ?? [], range), [entries, range]);
  const wave = useMemo(() => buildHorizonWave(stats.hours, 760, 86), [stats.hours]);

  const translateTitles = titleDisplayMode !== "orig-only";
  const activeHour = hoveredHour ?? stats.peakHour;
  const activePoint = activeHour !== null ? wave.points[activeHour] : null;
  const showDotCaps = range === "7d";

  const activeTunerReadout = useMemo(() => {
    if (hoveredHour !== null) {
      const slot = stats.hours[hoveredHour];
      const minsText = slot && slot.seconds > 0 ? formatSlotDuration(slot.seconds) : "未收听";
      return `${formatHourWindow(hoveredHour)} · ${minsText}`;
    }
    if (stats.peakHour !== null) {
      return `最常亮起 ${formatHourWindow(stats.peakHour)}`;
    }
    return "昼夜节律";
  }, [hoveredHour, stats.hours, stats.peakHour]);

  const activeDotReadout = useMemo(() => {
    if (hoveredDotIdx === null) {
      return stats.dotMode === "day"
        ? `${stats.activeDays} 天有声相伴`
        : `${stats.rhythmDots.filter((d) => d.active).length} 个月有声相伴`;
    }
    const dot = stats.rhythmDots[hoveredDotIdx];
    if (!dot) return "";
    if (dot.seconds <= 0) return `${dot.label} · 未收听`;
    const title = dot.topTitle
      ? translateTitles
        ? (getCachedTitleZh(dot.topTitle) ?? dot.topTitle)
        : dot.topTitle
      : "";
    return title
      ? `${dot.label} · ${formatSlotDuration(dot.seconds)} ·《${title}》`
      : `${dot.label} · ${formatSlotDuration(dot.seconds)}`;
  }, [hoveredDotIdx, stats.activeDays, stats.dotMode, stats.rhythmDots, translateTitles]);

  const middleMetric = useMemo(() => {
    if (desk && desk.questionsCount > 0) {
      return {
        label: "书桌问答",
        value: `${desk.questionsCount} 次`,
        sub: "累计与 AI 探讨",
      };
    }
    if (starredCount > 0) {
      return {
        label: "书桌收藏",
        value: `${starredCount} 期`,
        sub: "留待随时重温",
      };
    }
    return {
      label: "双语陪伴",
      value: `${stats.translatedPct}%`,
      sub: stats.translatedSeconds > 0 ? "借双语字幕听懂" : "纯享原声收听",
    };
  }, [desk, starredCount, stats.translatedPct, stats.translatedSeconds]);

  const handleCopyDigest = async () => {
    try {
      await navigator.clipboard.writeText(buildDigestText(stats, desk));
      setCopied(true);
      notify("已复制声音小记");
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      notify("复制小记失败", false);
    }
  };

  return (
    <div className="page">
      <div className="page-inner">
        <header className="stats-head">
          <h1 className="home-title">收听统计</h1>
          <div className="seg-control" role="tablist" aria-label="统计时间范围">
            {RANGE_META.map((item) => (
              <button
                key={item.id}
                type="button"
                role="tab"
                aria-selected={range === item.id}
                className={range === item.id ? "on" : ""}
                onClick={() => {
                  setRange(item.id);
                  setHoveredHour(null);
                  setHoveredDotIdx(null);
                }}
              >
                {item.label}
              </button>
            ))}
          </div>
        </header>

        {entries === null ? (
          <div className="stats-empty">
            <EmptyWaveArt />
            <p className="muted small">正在翻阅你的声音手账...</p>
          </div>
        ) : stats.totalSeconds <= 0 ? (
          <div className="stats-empty">
            <EmptyWaveArt />
            <h2>{stats.headlineText}</h2>
            <p className="muted small">
              {entries.length > 0
                ? `${stats.rangeLabel}暂无收听记录，可以切换到更长的时间范围看看，或随时放一期新节目。`
                : "点击播放任意音频或视频，这里会悄悄为你记下陪伴的时光；不打卡、不催促，按自己的节奏慢慢吸收。"}
            </p>
            <button type="button" className="btn sm primary" onClick={() => go({ kind: "home" })}>
              回到首页与最近
            </button>
          </div>
        ) : (
          <>
            <section className="stats-masthead" aria-label="收听总览">
              <div className="stats-masthead-top">
                <div>
                  <p className="stats-kicker">声音手账 · {stats.rangeLabel}</p>
                  <h2 className="stats-headline">
                    {stats.headlinePrefix}
                    <span className="stats-headline-accent"> {stats.headlineDuration} </span>
                    {stats.headlineSuffix}
                  </h2>
                  <p className="stats-sub">{stats.subSummary}</p>
                </div>
                <button
                  type="button"
                  className="btn sm ghost stats-copy-btn"
                  onClick={() => void handleCopyDigest()}
                  title="复制这段时间的文字小记"
                >
                  {copied ? <Check size={13} /> : <Copy size={13} />}
                  <span>{copied ? "已复制" : "复制小记"}</span>
                </button>
              </div>
            </section>

            <section className="stats-metrics" aria-label="核心收获">
              <div className="stats-metric">
                <p className="stats-metric-label">听过与完听</p>
                <p className="stats-metric-val">{stats.episodeCount} 期</p>
                <p className="stats-metric-sub">
                  {stats.completedCount > 0 ? `完整听完 ${stats.completedCount} 期` : "从容消化中"}
                </p>
              </div>
              <div className="stats-metric">
                <p className="stats-metric-label">{middleMetric.label}</p>
                <p className="stats-metric-val">{middleMetric.value}</p>
                <p className="stats-metric-sub">{middleMetric.sub}</p>
              </div>
              <div className="stats-metric">
                <p className="stats-metric-label">相伴的日子</p>
                <p className="stats-metric-val">{stats.activeDays} 天</p>
                <p className="stats-metric-sub">
                  {stats.recentStreak >= 2
                    ? `近期连听 ${stats.recentStreak} 天`
                    : stats.listenedToday
                      ? "今天也有听一会儿"
                      : "累计打开过声音"}
                </p>
              </div>
            </section>

            <section className="stats-section" aria-label={stats.dotMode === "day" ? "每日足迹" : "月度节律"}>
              <div className="stats-row-head">
                <span className="stats-row-title">{stats.dotMode === "day" ? "每日足迹" : "月度节律"}</span>
                <span className="stats-row-readout">{activeDotReadout}</span>
              </div>
              <div
                className={`stats-dots ${stats.rhythmDots.length <= 12 ? "is-sparse" : ""}`}
                onMouseLeave={() => setHoveredDotIdx(null)}
              >
                {stats.rhythmDots.map((dot, idx) => (
                  <button
                    key={dot.key}
                    type="button"
                    className="stats-dot-btn"
                    aria-label={`${dot.label}${dot.seconds > 0 ? ` ${formatSlotDuration(dot.seconds)}` : ""}`}
                    onMouseEnter={() => setHoveredDotIdx(idx)}
                    onFocus={() => setHoveredDotIdx(idx)}
                  >
                    <span className="stats-dot-track">
                      <span
                        className={`stats-dot ${dot.active ? "active" : ""}`}
                        style={{ "--dot-i": dot.intensity } as React.CSSProperties}
                      />
                    </span>
                    {showDotCaps && (
                      <span className={`stats-dot-cap ${dot.active ? "active" : ""}`}>{dot.label}</span>
                    )}
                  </button>
                ))}
              </div>
            </section>

            <section className="stats-section" aria-label="收听节律">
              <div className="stats-row-head">
                <span className="stats-row-title">收听节律</span>
                <span className="stats-row-readout">{activeTunerReadout}</span>
              </div>

              <div
                className="stats-horizon-wrap"
                onMouseLeave={() => setHoveredHour(null)}
                role="group"
                aria-label="24 小时收听曲线"
              >
                <svg
                  className="stats-horizon-svg"
                  viewBox={`0 0 ${wave.width} ${wave.height}`}
                  preserveAspectRatio="none"
                  aria-hidden="true"
                >
                  <defs>
                    <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor="var(--accent)" stopOpacity="0.16" />
                      <stop offset="100%" stopColor="var(--accent)" stopOpacity="0" />
                    </linearGradient>
                  </defs>
                  <line
                    x1="12"
                    y1={wave.baseY}
                    x2={wave.width - 12}
                    y2={wave.baseY}
                    stroke="var(--line)"
                    strokeWidth="1"
                    vectorEffect="non-scaling-stroke"
                  />
                  <path d={wave.areaPath} fill={`url(#${gradId})`} />
                  <path
                    d={wave.linePath}
                    fill="none"
                    stroke="var(--accent)"
                    strokeWidth="1.6"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    vectorEffect="non-scaling-stroke"
                  />
                  {activePoint && (
                    <line
                      x1={activePoint.x}
                      y1={activePoint.y}
                      x2={activePoint.x}
                      y2={wave.baseY}
                      stroke="var(--accent)"
                      strokeWidth="1"
                      strokeDasharray="2 2"
                      vectorEffect="non-scaling-stroke"
                      opacity={hoveredHour !== null ? 0.55 : 0.28}
                    />
                  )}
                </svg>
                {activePoint && (
                  <span
                    className={`stats-horizon-dot ${hoveredHour !== null ? "active" : ""}`}
                    style={{
                      left: `${(activePoint.x / wave.width) * 100}%`,
                      top: `${(activePoint.y / wave.height) * 100}%`,
                    }}
                    aria-hidden="true"
                  />
                )}
                <div className="stats-horizon-hit">
                  {stats.hours.map((slot) => (
                    <button
                      key={slot.hour}
                      type="button"
                      aria-label={`${formatHourWindow(slot.hour)} ${slot.seconds > 0 ? formatSlotDuration(slot.seconds) : "未收听"}`}
                      onMouseEnter={() => setHoveredHour(slot.hour)}
                      onFocus={() => setHoveredHour(slot.hour)}
                    />
                  ))}
                </div>
              </div>
              <div className="stats-horizon-axis" aria-hidden="true">
                <span>深夜</span>
                <span>清晨</span>
                <span>正午</span>
                <span>傍晚</span>
                <span>夜晚</span>
              </div>

              <p className="stats-rhythm-note">{stats.peakObservation}</p>
            </section>

            <p className="stats-colophon">
              PodDesk 声音手账{desk?.firstDay ? ` · 始记于 ${desk.firstDay}` : ""} · 全部足迹仅存本机
            </p>
          </>
        )}
      </div>
    </div>
  );
}
