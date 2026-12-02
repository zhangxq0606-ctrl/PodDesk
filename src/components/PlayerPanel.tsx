import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  Bookmark,
  Captions,
  ExternalLink,
  FileText,
  MessageCircle,
  PanelRightClose,
  PanelRightOpen,
  ScrollText,
  Trash2,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { api, type Episode } from "../lib/api";
import { ask } from "../lib/confirm";
import { formatDuration, formatPublishDate } from "../lib/format";
import { clearEpisodeJobs, loadEpisodeTranscript, useJobs } from "../lib/jobs";
import {
  defaultAudioPanelWidth,
  PANEL,
  sortAudioTabs,
  sortVideoTabs,
  SPLIT_DEFAULT_RATIO,
  useLayout,
  type AudioTab,
  type VideoTab,
} from "../lib/layout";
import { useEpisodeTitleDisplay } from "../lib/zh";
import { episodeExternalUrl, isBilibiliEpisode, isYouTubeEpisode } from "../lib/videoSource";
import { useStore } from "../store";
import { ChatPanel, EpisodeOverviewCard, GuideTimelinePanel } from "./ChatPanel";
import { SkeletonEpisode } from "./Illustrations";
import { Controls, isVideoMediaUrl, MediaStage, warmYtStreamUrl, wasYtBlocked } from "./Players";
import { TopBar } from "./Sidebar";
import { SplitRatioDivider, Splitter } from "./Splitter";
import { TranscriptPanel } from "./TranscriptPanel";

type RightTab = "guide" | "transcript" | "chat";

function extractSingleAuthor(ep: Episode): string | null {
  if (ep.showId !== "single" || !ep.videoId || !ep.notes) return null;
  const first = ep.notes.split("\n\n")[0]?.trim() ?? "";
  if (!first || first.length > 60 || first.includes("\n") || /^https?:\/\//i.test(first)) return null;
  return first;
}

function renderRightPane(kind: RightTab, ep: Episode) {
  if (kind === "guide") return <GuideTimelinePanel ep={ep} />;
  if (kind === "transcript") return <TranscriptPanel ep={ep} />;
  return <ChatPanel ep={ep} />;
}

export function EpisodeView({ id }: { id: string }) {
  const { cached, load, deleteEpisode, toggleEpisodeStarred } = useStore(
    useShallow((s) => ({
      cached: s.episodeCache[id],
      load: s.load,
      deleteEpisode: s.deleteEpisode,
      toggleEpisodeStarred: s.toggleEpisodeStarred,
    })),
  );
  const { panel, audioPanel, audioTabs, videoTabs, panelOpen, splitRatio, put } = useLayout(
    useShallow((l) => ({
      panel: l.panel,
      audioPanel: l.audioPanel,
      audioTabs: l.audioTabs,
      videoTabs: l.videoTabs,
      panelOpen: l.panelOpen,
      splitRatio: l.splitRatio,
      put: l.put,
    })),
  );
  const draftAsk = useJobs((s) => s.draftAsk);

  const [ep, setEp] = useState<Episode | null>(cached ?? null);
  const [preferAudio, setPreferAudio] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [fsHudOpen, setFsHudOpen] = useState(false);
  const splitRef = useRef<HTMLDivElement>(null);
  const videoWrapRef = useRef<HTMLDivElement>(null);
  const fsHideTimerRef = useRef<number | undefined>(undefined);

  useEffect(() => {
    setPreferAudio(false);
  }, [id]);

  useEffect(() => {
    const clearFsHide = () => {
      window.clearTimeout(fsHideTimerRef.current);
      fsHideTimerRef.current = undefined;
    };
    const onFs = () => {
      const active = !!document.fullscreenElement && document.fullscreenElement === videoWrapRef.current;
      setIsFullscreen(active);
      if (!active) {
        clearFsHide();
        setFsHudOpen(false);
      }
    };
    const onToggle = () => {
      const wrap = videoWrapRef.current;
      if (!wrap) return;
      if (document.fullscreenElement === wrap) {
        void document.exitFullscreen().catch(() => {});
      } else if (!document.fullscreenElement) {
        void wrap.requestFullscreen?.().catch(() => {});
      }
    };
    document.addEventListener("fullscreenchange", onFs);
    window.addEventListener("poddesk:toggle-fullscreen", onToggle);
    return () => {
      clearFsHide();
      document.removeEventListener("fullscreenchange", onFs);
      window.removeEventListener("poddesk:toggle-fullscreen", onToggle);
    };
  }, []);

  useEffect(() => {
    let alive = true;
    let warmedForEpisode = false;
    let warmAbort: AbortController | null = null;
    const maybeWarmBlocked = (target: Episode) => {
      if (warmedForEpisode || !isYouTubeEpisode(target) || !target.videoId || !wasYtBlocked(target.videoId)) return;
      warmedForEpisode = true;
      warmAbort = new AbortController();
      void warmYtStreamUrl(target.id, warmAbort.signal).catch(() => {});
    };

    const hit = useStore.getState().episodeCache[id];
    if (hit) {
      void loadEpisodeTranscript(hit);
      maybeWarmBlocked(hit);
    }
    void api
      .getEpisode(id)
      .then((full) => {
        if (!alive) return;
        setEp(full);
        useStore.getState().touchEpisodeLocal(full);
        void loadEpisodeTranscript(full);
        maybeWarmBlocked(full);
        const st = useStore.getState();
        if (st.current?.id !== full.id && !st.playing) {
          load(full);
        }
      })
      .catch(() => {
        /* fallback to cached if any */
      });
    return () => {
      alive = false;
      warmAbort?.abort();
    };
  }, [id, load]);

  useEffect(() => {
    if (!draftAsk || draftAsk.episodeId !== id) return;
    if (!panelOpen) put({ panelOpen: true });
    const hasVid = !!(ep?.videoId || isVideoMediaUrl(ep?.audioUrl));
    const both = !!(ep?.videoId && ep?.audioUrl && !isVideoMediaUrl(ep?.audioUrl));
    const isVidMode = hasVid && !(both && preferAudio);
    if (isVidMode) {
      const cur = sortVideoTabs(useLayout.getState().videoTabs);
      if (!cur.includes("chat")) {
        put({ videoTabs: sortVideoTabs([...cur, "chat"]) });
      }
    } else {
      const cur = sortAudioTabs(useLayout.getState().audioTabs);
      if (!cur.includes("chat")) {
        put({ audioTabs: cur.length >= 2 ? ["transcript", "chat"] : sortAudioTabs([...cur, "chat"]) });
      }
    }
  }, [draftAsk, id, ep?.videoId, ep?.audioUrl, preferAudio, panelOpen, put]);

  const epTitle = useEpisodeTitleDisplay(ep?.title);

  if (!ep) {
    return (
      <div className="episode">
        <TopBar />
        <SkeletonEpisode />
      </div>
    );
  }

  const isStarred = !!(cached?.starred ?? ep.starred);
  const hasVideo = !!(ep.videoId || isVideoMediaUrl(ep.audioUrl));
  const hasBothSources = !!(ep.videoId && ep.audioUrl && !isVideoMediaUrl(ep.audioUrl));
  const showVideo = hasVideo && !(hasBothSources && preferAudio);
  const hasMedia = !!(ep.audioUrl || ep.videoId);
  const stageEp: Episode = hasBothSources && preferAudio ? { ...ep, videoId: undefined } : ep;
  const orderedVideoTabs = sortVideoTabs(videoTabs);
  const orderedAudioTabs = sortAudioTabs(audioTabs);
  const activeTabs: RightTab[] = showVideo ? orderedVideoTabs : orderedAudioTabs;
  const isSplit = activeTabs.length === 2;
  const effectivePanelW = showVideo ? panel : audioPanel;
  const maxPanelW = showVideo
    ? 960
    : typeof window !== "undefined"
      ? Math.max(960, Math.round(window.innerWidth * 0.72))
      : 1080;

  const switchMediaMode = (toAudio: boolean) => {
    const st = useStore.getState();
    const t = st.current?.id === ep.id ? st.time : ep.progress;
    const wasPlaying = st.current?.id === ep.id && (st.playing || !!st.loadingSince);
    setPreferAudio(toAudio);
    if (st.current?.id !== ep.id) return;
    const nextCurrent = toAudio ? { ...ep, videoId: undefined, progress: t } : { ...ep, progress: t };
    useStore.setState({ current: nextCurrent, time: t, player: null, playing: false, loadingSince: null });
    if (wasPlaying) st.playSoon(ep.id);
  };

  const handleDelete = () => {
    void ask({
      title: `删除「${ep.title}」？`,
      message: "将移除该单集的本地字幕、翻译、问答记录与上传的本地媒体文件。",
      ok: "删除",
      danger: true,
    }).then((yes) => {
      if (yes) {
        clearEpisodeJobs(ep.id);
        void deleteEpisode(ep.id);
      }
    });
  };

  const origHref = episodeExternalUrl(ep);

  const toggleTab = (target: RightTab) => {
    if (showVideo) {
      const t = target as VideoTab;
      if (orderedVideoTabs.includes(t)) {
        if (orderedVideoTabs.length <= 1) return;
        put({ videoTabs: orderedVideoTabs.filter((x) => x !== t) });
        return;
      }
      put({ videoTabs: sortVideoTabs([...orderedVideoTabs, t]) });
      return;
    }
    const t = target as AudioTab;
    if (orderedAudioTabs.includes(t)) {
      if (orderedAudioTabs.length <= 1) return;
      put({ audioTabs: orderedAudioTabs.filter((x) => x !== t) });
      return;
    }
    if (orderedAudioTabs.length >= 2) {
      useStore.getState().notify("最多同时打开两栏，点已选标签可取消");
      return;
    }
    put({ audioTabs: sortAudioTabs([...orderedAudioTabs, t]) });
  };

  const tabMeta: { id: RightTab; label: string; icon: ReactNode }[] = showVideo
    ? [
        { id: "guide", label: "导读", icon: <ScrollText size={15} /> },
        { id: "chat", label: "问答", icon: <MessageCircle size={15} /> },
      ]
    : [
        { id: "transcript", label: hasMedia ? "字幕" : "文稿", icon: hasMedia ? <Captions size={15} /> : <FileText size={15} /> },
        { id: "guide", label: "导读", icon: <ScrollText size={15} /> },
        { id: "chat", label: "问答", icon: <MessageCircle size={15} /> },
      ];

  return (
    <div className="episode">
      <div
        className={`ep-body ${panelOpen ? "" : "panel-collapsed"} ${isSplit && panelOpen ? "split-mode" : ""}`}
        style={{ "--panel-w": `${panelOpen ? effectivePanelW : 0}px` } as React.CSSProperties}
      >
        <div className="ep-leftcol">
          <TopBar
            rightExtra={
              !panelOpen ? (
                <button
                  type="button"
                  className="icon-btn pane-toggle"
                  aria-label="展开工作栏 (Ctrl+\)"
                  onClick={() => put({ panelOpen: true })}
                >
                  <PanelRightOpen size={16} />
                </button>
              ) : undefined
            }
          />
          <section className="ep-left">
            <div className="ep-title-block">
              <div className="ep-title">
                <h1>{epTitle.primary}</h1>
                {epTitle.secondary && <p className="ep-title-orig">{epTitle.secondary}</p>}
                <p className="meta-line">
                  <span>
                    {ep.showTitle ||
                      extractSingleAuthor(ep) ||
                      (isBilibiliEpisode(ep)
                        ? "B站单集"
                        : ep.videoId
                          ? "YouTube 单集"
                          : ep.audioUrl
                            ? "本地/单集音频"
                            : "导入文稿")}
                  </span>
                  {ep.published ? <span>· {formatPublishDate(ep.published)}</span> : null}
                  {ep.duration ? <span>· {formatDuration(ep.duration)}</span> : null}
                </p>
              </div>

              <div className="row-tight">
                <button
                  type="button"
                  className={`round-btn ${isStarred ? "is-starred" : ""}`}
                  title={isStarred ? "取消收藏" : "收藏这一集"}
                  aria-label={isStarred ? "取消收藏" : "收藏这一集"}
                  aria-pressed={isStarred}
                  onClick={() => void toggleEpisodeStarred({ ...ep, starred: isStarred }, !isStarred)}
                >
                  <Bookmark size={15} fill={isStarred ? "currentColor" : "none"} />
                </button>
                {origHref && (
                  <a
                    className="round-btn"
                    href={origHref}
                    target="_blank"
                    rel="noreferrer"
                    title="在原网页打开"
                    onClick={(e) => {
                      if (!ep.videoId) return;
                      const st = useStore.getState();
                      const t = st.current?.id === ep.id ? st.time : ep.progress;
                      const nextHref = episodeExternalUrl(ep, t);
                      if (nextHref) e.currentTarget.href = nextHref;
                    }}
                  >
                    <ExternalLink size={15} />
                  </a>
                )}
                <button type="button" className="round-btn" title="删除这一集" onClick={handleDelete}>
                  <Trash2 size={15} />
                </button>
              </div>
            </div>

            {hasBothSources && (
              <div className="media-switch-row">
                <div className="seg-control" role="radiogroup" aria-label="播放形态">
                  <button
                    type="button"
                    role="radio"
                    aria-checked={!preferAudio}
                    className={!preferAudio ? "on" : ""}
                    onClick={() => preferAudio && switchMediaMode(false)}
                  >
                    视频
                  </button>
                  <button
                    type="button"
                    role="radio"
                    aria-checked={preferAudio}
                    className={preferAudio ? "on" : ""}
                    onClick={() => !preferAudio && switchMediaMode(true)}
                  >
                    仅音频
                  </button>
                </div>
              </div>
            )}

            <div className={`stage-body ${hasMedia ? "" : "is-text"}`}>
              {showVideo ? (
                <div
                  className={`stage-video-wrap ${isFullscreen && fsHudOpen ? "fs-hud-open" : ""}`}
                  ref={videoWrapRef}
                  onMouseMove={(e) => {
                    if (!isFullscreen) return;
                    const rect = e.currentTarget.getBoundingClientRect();
                    const zoneHalfW = Math.min(840, Math.max(280, rect.width - 32)) / 2;
                    const inBottomZone =
                      rect.bottom - e.clientY <= 104 &&
                      Math.abs(e.clientX - (rect.left + rect.width / 2)) <= zoneHalfW;
                    const inControls = e.target instanceof Element && !!e.target.closest(".controls");
                    if (inBottomZone || inControls) {
                      window.clearTimeout(fsHideTimerRef.current);
                      fsHideTimerRef.current = undefined;
                      if (!fsHudOpen) setFsHudOpen(true);
                    } else if (fsHudOpen && fsHideTimerRef.current === undefined) {
                      fsHideTimerRef.current = window.setTimeout(() => {
                        fsHideTimerRef.current = undefined;
                        setFsHudOpen(false);
                      }, 200);
                    }
                  }}
                  onMouseLeave={() => {
                    window.clearTimeout(fsHideTimerRef.current);
                    fsHideTimerRef.current = undefined;
                    if (fsHudOpen) setFsHudOpen(false);
                  }}
                >
                  <MediaStage
                    ep={stageEp}
                    isFullscreen={isFullscreen}
                    onFullscreen={() => window.dispatchEvent(new CustomEvent("poddesk:toggle-fullscreen"))}
                  />
                  <div className="video-deck">
                    <Controls
                      ep={stageEp}
                      isFullscreen={isFullscreen}
                      onFullscreen={() => window.dispatchEvent(new CustomEvent("poddesk:toggle-fullscreen"))}
                    />
                    <EpisodeOverviewCard ep={ep} showEmptyCta={false} />
                  </div>
                </div>
              ) : hasMedia ? (
                <div className="stage-audio-wrap">
                  <MediaStage ep={stageEp} />
                  <Controls ep={stageEp} />
                </div>
              ) : (
                <MediaStage ep={stageEp} />
              )}
            </div>

            {!showVideo && <EpisodeOverviewCard ep={ep} showEmptyCta />}
          </section>
        </div>

        {panelOpen && (
          <Splitter
            value={effectivePanelW}
            min={PANEL.min}
            max={maxPanelW}
            def={showVideo ? PANEL.def : defaultAudioPanelWidth()}
            snap={PANEL.snap}
            edge="left"
            label="右侧工作栏宽度"
            onChange={(w) => put(showVideo ? { panel: w } : { audioPanel: w })}
            onCollapse={() => put({ panelOpen: false })}
          />
        )}

        {panelOpen && (
          <section className="ep-right">
            <div className="tabs" role="tablist">
              {tabMeta.map((item) => {
                const selected = activeTabs.includes(item.id);
                const atLimit = !selected && activeTabs.length >= 2;
                const tip = selected
                  ? activeTabs.length >= 2
                    ? "点击取消该栏"
                    : "当前显示（再选一项可并排双栏）"
                  : atLimit
                    ? "最多同时打开两栏，点已选标签可取消"
                    : "点击并排打开";
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="tab"
                    aria-selected={selected}
                    className={selected ? "on" : atLimit ? "at-limit" : ""}
                    title={tip}
                    onClick={() => toggleTab(item.id)}
                  >
                    {item.icon}
                    <span>{item.label}</span>
                  </button>
                );
              })}

              <span className="spacer" />

              <button
                type="button"
                className="icon-btn pane-toggle"
                aria-label="收起工作栏 (Ctrl+\)"
                onClick={() => put({ panelOpen: false })}
              >
                <PanelRightClose size={16} />
              </button>
            </div>

            <div className="tab-body">
              {activeTabs.length === 2 ? (
                <div
                  className="split-panels"
                  ref={splitRef}
                  style={{ "--split-left": `${splitRatio * 100}%` } as React.CSSProperties}
                >
                  <div className="split-col">{renderRightPane(activeTabs[0], ep)}</div>
                  <SplitRatioDivider
                    containerRef={splitRef}
                    ratio={splitRatio}
                    defaultRatio={SPLIT_DEFAULT_RATIO}
                    thresholdPx={180}
                    onChange={(r) => put({ splitRatio: r })}
                    onCollapseLeft={() =>
                      showVideo
                        ? put({ videoTabs: [activeTabs[1] as VideoTab] })
                        : put({ audioTabs: [activeTabs[1] as AudioTab] })
                    }
                    onCollapseRight={() =>
                      showVideo
                        ? put({ videoTabs: [activeTabs[0] as VideoTab] })
                        : put({ audioTabs: [activeTabs[0] as AudioTab] })
                    }
                  />
                  <div className="split-col">{renderRightPane(activeTabs[1], ep)}</div>
                </div>
              ) : (
                renderRightPane(activeTabs[0], ep)
              )}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}
