import { useEffect, useRef, useState } from "react";
import { useStore } from "../../store";
import { isVideoMediaUrl, MEDIA_STALL_TIMEOUT_MS, perceptualVolumeGain, persistProgress, resetSavedProgress, trackTime } from "./playerUtils";

/** Root-level audio element so podcasts keep playing when browsing other views. */
export function AudioEngine() {
  const current = useStore((s) => s.current);
  const rate = useStore((s) => s.prefs.playbackRate);
  const volume = useStore((s) => s.prefs.volume);
  const muted = useStore((s) => s.prefs.muted);
  const ref = useRef<HTMLAudioElement>(null);
  const retryStateRef = useRef<{ id: string; retried: boolean; proxied: boolean }>({
    id: "",
    retried: false,
    proxied: false,
  });
  const retryTimerRef = useRef<number | undefined>(undefined);
  const carryAtRef = useRef<number | null>(null);
  const resumeAfterLoadRef = useRef(false);
  const [proxySrc, setProxySrc] = useState<{ id: string; url: string } | null>(null);

  const audio = current && !current.videoId && !isVideoMediaUrl(current.audioUrl) ? current : null;
  const loadingSince = useStore((s) => (audio && s.current?.id === audio.id ? s.loadingSince : null));
  const activeSrc = audio?.audioUrl
    ? proxySrc?.id === audio.id
      ? proxySrc.url
      : audio.audioUrl
    : undefined;

  useEffect(() => {
    window.clearTimeout(retryTimerRef.current);
    retryTimerRef.current = undefined;
    carryAtRef.current = null;
    resumeAfterLoadRef.current = false;
    retryStateRef.current = { id: audio?.id ?? "", retried: false, proxied: false };
    setProxySrc((cur) => (cur && cur.id !== audio?.id ? null : cur));
    return () => {
      window.clearTimeout(retryTimerRef.current);
    };
  }, [audio?.id]);

  useEffect(() => {
    const el = ref.current;
    if (!el || !audio) return;
    const s0 = useStore.getState();
    resetSavedProgress(s0.current?.id === audio.id ? s0.time : (audio.progress ?? 0));
    const handle = {
      episodeId: audio.id,
      seek: (t: number) => {
        const s = useStore.getState();
        if (s.current?.id === audio.id) {
          s.set({ time: t, loadingSince: el.readyState < 3 ? Date.now() : null });
        }
        el.currentTime = t;
        if (el.error) el.load();
        void el.play().catch(() => {
          if (ref.current === el && useStore.getState().current?.id === audio.id) {
            useStore.getState().clearPlaybackPending(audio.id);
          }
        });
      },
      toggle: () => {
        if (el.paused) {
          if (el.readyState < 3 && useStore.getState().current?.id === audio.id) {
            useStore.getState().set({ loadingSince: Date.now() });
          }
          if (el.error) el.load();
          void el.play().catch(() => {
            if (ref.current === el && useStore.getState().current?.id === audio.id) {
              useStore.getState().clearPlaybackPending(audio.id);
            }
          });
        } else {
          el.pause();
        }
      },
      play: () => {
        if (el.readyState < 3 && useStore.getState().current?.id === audio.id) {
          useStore.getState().set({ loadingSince: Date.now() });
        }
        if (el.error) el.load();
        void el.play().catch(() => {
          if (ref.current === el && useStore.getState().current?.id === audio.id) {
            useStore.getState().clearPlaybackPending(audio.id);
          }
        });
      },
      setRate: (r: number) => {
        el.playbackRate = r;
      },
    };
    useStore.getState().offerPlayer(handle);
    return () => {
      useStore.getState().withdrawPlayer(handle);
    };
  }, [audio?.id]);

  useEffect(() => {
    if (!audio || loadingSince == null) return;
    const remain = Math.max(0, MEDIA_STALL_TIMEOUT_MS - (Date.now() - loadingSince));
    const timer = window.setTimeout(() => {
      const s = useStore.getState();
      if (s.current?.id !== audio.id || s.loadingSince == null) return;
      const el = ref.current;
      if (el && !el.paused && el.readyState >= 3) {
        s.set({ loadingSince: null });
        return;
      }
      el?.pause();
      s.clearPlaybackPending(audio.id);
      s.notify("音频加载或缓冲超时，可能是网络或源地址异常", false, {
        label: "检查网络",
        run: () => useStore.getState().openSettings("network"),
      });
    }, remain);
    return () => window.clearTimeout(timer);
  }, [audio?.id, loadingSince]);

  useEffect(() => {
    if (ref.current) ref.current.playbackRate = rate;
  }, [rate, audio?.id]);

  useEffect(() => {
    if (!ref.current) return;
    ref.current.volume = perceptualVolumeGain(volume);
    ref.current.muted = muted;
  }, [volume, muted, audio?.id]);

  if (!audio || !activeSrc) return null;

  return (
    <audio
      ref={ref}
      src={activeSrc}
      preload="auto"
      onLoadedMetadata={(e) => {
        const el = e.currentTarget;
        retryStateRef.current.retried = false;
        el.playbackRate = useStore.getState().prefs.playbackRate;
        const s = useStore.getState();
        const startAt = carryAtRef.current ?? (s.current?.id === audio.id ? s.time : audio.progress);
        carryAtRef.current = null;
        if (startAt > 3 && (!el.duration || startAt < el.duration - 5)) {
          el.currentTime = startAt;
        }
        trackTime(audio, el.currentTime, el.duration);
        if (resumeAfterLoadRef.current) {
          resumeAfterLoadRef.current = false;
          void el.play().catch(() => {
            if (ref.current === el && useStore.getState().current?.id === audio.id) {
              useStore.getState().clearPlaybackPending(audio.id);
            }
          });
        }
      }}
      onTimeUpdate={(e) => trackTime(audio, e.currentTarget.currentTime, e.currentTarget.duration)}
      onPlay={() => {
        const s = useStore.getState();
        s.set({ playing: true, loadingSince: ref.current && ref.current.readyState < 3 ? Date.now() : null });
      }}
      onCanPlay={(e) => {
        const s = useStore.getState();
        if (!e.currentTarget.paused && s.current?.id === audio.id && s.loadingSince != null) {
          s.set({ loadingSince: null });
        }
      }}
      onWaiting={() => useStore.getState().set({ loadingSince: Date.now() })}
      onPlaying={() => useStore.getState().set({ loadingSince: null })}
      onPause={(e) => {
        useStore.getState().set({ playing: false, loadingSince: null });
        persistProgress(audio, e.currentTarget.currentTime);
      }}
      onEnded={(e) => {
        useStore.getState().set({ playing: false, loadingSince: null });
        persistProgress(audio, e.currentTarget.duration || e.currentTarget.currentTime);
      }}
      onError={(e) => {
        const el = e.currentTarget;
        const rawUrl = audio.audioUrl ?? "";
        const isRemote = /^https?:\/\//i.test(rawUrl);
        if (retryStateRef.current.id !== audio.id) {
          retryStateRef.current = { id: audio.id, retried: false, proxied: false };
        }
        const st = useStore.getState();
        if (isRemote && !retryStateRef.current.retried) {
          retryStateRef.current.retried = true;
          carryAtRef.current = st.current?.id === audio.id ? st.time : audio.progress;
          resumeAfterLoadRef.current = st.playing || !!st.loadingSince;
          window.clearTimeout(retryTimerRef.current);
          retryTimerRef.current = window.setTimeout(() => {
            if (useStore.getState().current?.id === audio.id && ref.current === el) {
              el.load();
            }
          }, 1000);
          return;
        }
        if (isRemote && !retryStateRef.current.proxied) {
          retryStateRef.current.proxied = true;
          carryAtRef.current = st.current?.id === audio.id ? st.time : audio.progress;
          resumeAfterLoadRef.current = st.playing || !!st.loadingSince;
          setProxySrc({ id: audio.id, url: `/api/episodes/${encodeURIComponent(audio.id)}/audio-stream` });
          return;
        }
        resumeAfterLoadRef.current = false;
        retryStateRef.current = { id: "", retried: false, proxied: false };
        useStore.getState().clearPlaybackPending(audio.id);
        useStore.getState().notify("音频加载失败，可能是网络、代理拦截或源地址失效", false, {
          label: "检查网络",
          run: () => useStore.getState().openSettings("network"),
        });
      }}
    />
  );
}
