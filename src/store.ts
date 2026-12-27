import { create } from "zustand";
import {
  api,
  type AsrModelsStatus,
  type Episode,
  type FoundAgent,
  type HealthInfo,
  type ProviderConfig,
  type Show,
  type UpdateInfo,
} from "./lib/api";
import { AGENT_META, buildProviders, CLOUD_ASR_PRESETS, type ProviderOverride } from "./lib/providers";
import {
  DEFAULT_DARK_THEME,
  DEFAULT_LIGHT_THEME,
  normalizeDarkTheme,
  normalizeLightTheme,
  type DarkThemeId,
  type LightThemeId,
} from "./lib/themes";
import { upsertRecentTop } from "./lib/recent";
import { flushListen } from "./lib/listen";
import {
  formatAutoRefreshStatus,
  parseAutoRefreshTimestamp,
  shouldRunStartupAutoRefresh,
  summarizeAutoRefresh,
} from "./lib/autoRefresh";

export type View =
  | { kind: "home" }
  | { kind: "starred" }
  | { kind: "stats" }
  | { kind: "settings" }
  | { kind: "show"; id: string }
  | { kind: "episode"; id: string };

export type SubtitleMode = "bilingual" | "translation" | "original" | "off";
export type SubtitleOrder = "zh-first" | "orig-first";
export type SubtitleSize = "s" | "m" | "l";
export type ChatSize = "m" | "l";
export type ThemeMode = "system" | "light" | "dark";
export type TitleDisplayMode = "zh-only" | "orig-only";
export type SettingsSection = "appearance" | "subtitle" | "ai" | "asr" | "network" | "about";

export interface UpdateDownloadState {
  status: "idle" | "downloading" | "ready" | "error";
  version?: string;
  stage?: string;
  pct?: number;
  received?: number;
  total?: number;
  fileName?: string;
  error?: string;
}

export function resolveTitleDisplayMode(raw: {
  titleDisplayMode?: unknown;
  autoTranslateTitles?: unknown;
}): TitleDisplayMode {
  if (raw.titleDisplayMode === "zh-only" || raw.titleDisplayMode === "zh-first") {
    return "zh-only";
  }
  if (raw.titleDisplayMode === "orig-only" || raw.titleDisplayMode === "orig-first") {
    return "orig-only";
  }
  return raw.autoTranslateTitles === false ? "orig-only" : "zh-only";
}

export interface PlayerHandle {
  episodeId: string;
  seek: (seconds: number) => void;
  toggle: () => void;
  play: () => void;
  setRate: (rate: number) => void;
  maxRate?: number;
}

export interface Prefs {
  subtitleMode: SubtitleMode;
  subtitleOrder: SubtitleOrder;
  subtitleSize: SubtitleSize;
  chatSize: ChatSize;
  theme: ThemeMode;
  lightTheme: LightThemeId;
  darkTheme: DarkThemeId;
  audioNextLine: boolean;
  audioStageSub: boolean;
  autoTranslateTitles: boolean;
  titleDisplayMode: TitleDisplayMode;
  playbackRate: number;
  volume: number;
  muted: boolean;
  translateEngine: "llm";
  translateProviderId: string; // "follow" or specific provider id
  translateModel: string;
  translateQuality: "fast" | "best";
  autoTranslateOnTranscript: boolean;
  guideWithTranslate: boolean;
  asrChoice: string;
  asrLang: string;
  chatInstruction: string;
  chatInstructionEnabled: boolean;
  autoRefreshOnLaunch: boolean;
}

const PREFS_KEY = "podcast-desk-prefs";
const NET_ERR_RE = /网络|超时|代理|连接|proxy|timeout|failed|fetch|yt-dlp|cookie|403|429|502|503|504/i;

const DEFAULT_PREFS: Prefs = {
  subtitleMode: "bilingual",
  subtitleOrder: "zh-first",
  subtitleSize: "m",
  chatSize: "m",
  theme: "light",
  lightTheme: DEFAULT_LIGHT_THEME,
  darkTheme: DEFAULT_DARK_THEME,
  audioNextLine: true,
  audioStageSub: true,
  autoTranslateTitles: true,
  titleDisplayMode: "zh-only",
  playbackRate: 1,
  volume: 1,
  muted: false,
  translateEngine: "llm",
  translateProviderId: "follow",
  translateModel: "",
  translateQuality: "fast",
  autoTranslateOnTranscript: false,
  guideWithTranslate: true,
  asrChoice: "qwen3",
  asrLang: "auto",
  chatInstruction: "",
  chatInstructionEnabled: true,
  autoRefreshOnLaunch: true,
};

export function resolveLocalModelId(choice: string, status: AsrModelsStatus | null): string {
  if (choice.startsWith("local:")) {
    const id = choice.slice(6).trim();
    if (id) return id;
  }
  if (choice === "qwen3" || choice === "qwen3-asr") {
    const installedRec = status?.models.find((m) => m.recommended && m.installed);
    if (installedRec) return installedRec.id;
    const anyInstalled = status?.models.find((m) => m.installed);
    if (anyInstalled) return anyInstalled.id;
    return status?.hardware?.recommendedModel || status?.modelId || "qwen3-0.6b";
  }
  return status?.hardware?.recommendedModel || status?.modelId || "qwen3-0.6b";
}

function normalizeAsrChoice(raw: string | undefined, status: AsrModelsStatus | null): string {
  if (!raw || raw === "qwen3" || raw === "qwen3-asr") {
    const id = resolveLocalModelId("qwen3", status);
    return `local:${id}`;
  }
  return raw;
}

function readPrefs(): Prefs {
  try {
    const raw = JSON.parse(localStorage.getItem(PREFS_KEY) ?? "{}") as Partial<Prefs>;
    const titleDisplayMode = resolveTitleDisplayMode(raw);
    const subtitleOrder: SubtitleOrder = raw.subtitleOrder === "orig-first" ? "orig-first" : "zh-first";
    return {
      ...DEFAULT_PREFS,
      ...raw,
      subtitleOrder,
      chatSize: "m",
      audioNextLine: true,
      translateEngine: "llm",
      titleDisplayMode,
      autoTranslateTitles: titleDisplayMode !== "orig-only",
      autoRefreshOnLaunch: raw.autoRefreshOnLaunch !== false,
      lightTheme: normalizeLightTheme(raw.lightTheme),
      darkTheme: normalizeDarkTheme(raw.darkTheme),
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

function savePrefsLocal(p: Prefs): void {
  try {
    localStorage.setItem(PREFS_KEY, JSON.stringify(p));
  } catch {
    /* ignore storage error */
  }
}

function parseJsonSafe<T>(raw: string | undefined | null, fallback: T): T {
  if (!raw) return fallback;
  try {
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

interface AppStore {
  ready: boolean;
  health: HealthInfo | null;
  shows: Show[];
  recentEpisodes: Episode[];
  starredEpisodes: Episode[];
  latestEpisodes: Episode[];
  showEpisodes: Record<string, Episode[]>;
  showHasMore: Record<string, boolean>;
  episodeCache: Record<string, Episode>;
  refreshingAll: boolean;
  autoRefreshStatus: string;

  view: View;
  history: View[];

  // Unified playback state (persists across pages)
  current: Episode | null;
  playing: boolean;
  time: number;
  length: number;
  loadingSince: number | null;
  player: PlayerHandle | null;
  playWhenReady: string | null;
  seekWhenReady: { id: string; at: number } | null;

  // Providers & keys
  agents: FoundAgent[];
  chatProviderId: string;
  chatModel: string;
  verifiedAgents: Record<string, FoundAgent["login"]>;
  providerOverrides: Record<string, ProviderOverride>;
  keyStatus: Record<string, boolean>;
  asrKeyStatus: Record<string, boolean>;
  asrStatus: AsrModelsStatus | null;
  hasCookies: boolean;

  prefs: Prefs;
  settingsOpen: boolean;
  settingsSection: SettingsSection;
  settingsTargetId: string | null;
  networkDiagSeq: number;
  importOpen: boolean;
  subscribeOpen: boolean;
  updateInfo: UpdateInfo | null;
  updateModalOpen: boolean;
  checkingUpdate: boolean;
  updateError: string | null;
  updateDownload: UpdateDownloadState;
  installingUpdate: boolean;
  notice: { ok: boolean; text: string; action?: { label: string; run: () => void } } | null;

  set: (patch: Partial<AppStore>) => void;
  setNotice: (notice: { ok: boolean; text: string; action?: { label: string; run: () => void } } | null) => void;
  notify: (text: string, ok?: boolean, action?: { label: string; run: () => void }) => void;
  openSettings: (section?: SettingsSection, targetId?: string | null) => void;
  openNetworkDiagnostics: () => void;
  closeSettings: () => void;
  setImportOpen: (open: boolean) => void;
  setSubscribeOpen: (open: boolean) => void;
  setUpdateModalOpen: (open: boolean) => void;
  checkUpdate: (force?: boolean) => Promise<UpdateInfo | null>;
  startUpdateDownload: () => Promise<void>;
  cancelUpdateDownload: () => void;
  installDownloadedUpdate: () => Promise<void>;

  go: (v: View) => void;
  back: () => void;
  openEpisode: (ep: Episode) => void;

  load: (ep: Episode) => void;
  offerPlayer: (handle: PlayerHandle, meta?: { length?: number }) => void;
  withdrawPlayer: (handle: PlayerHandle) => void;
  seekToEpisode: (ep: Episode, seconds: number) => void;
  playSoon: (id: string) => void;
  clearPlaybackPending: (episodeId?: string) => void;
  closeMiniPlayer: () => void;

  savePrefs: (patch: Partial<Prefs>) => void;
  bootstrap: (opts?: { deferHeavy?: boolean }) => Promise<void>;
  refreshLibrary: () => Promise<void>;
  loadShowEpisodes: (showId: string) => Promise<Episode[]>;
  addSubscription: (input: string) => Promise<void>;
  refreshShow: (id: string) => Promise<void>;
  refreshAllShows: () => Promise<void>;
  runStartupAutoRefresh: () => Promise<void>;
  openHomeUpdates: () => void;
  loadMoreShow: (id: string) => Promise<{ added: number; hasMore: boolean }>;
  markShowAllCompleted: (id: string, isVideo?: boolean) => Promise<void>;
  deleteShow: (id: string) => Promise<void>;
  deleteEpisode: (id: string) => Promise<void>;
  deleteEpisodes: (ids: string[]) => Promise<number>;
  toggleEpisodeCompleted: (ep: Episode, next?: boolean) => Promise<void>;
  toggleEpisodeStarred: (ep: Episode, next?: boolean) => Promise<void>;
  touchEpisodeLocal: (ep: Episode) => void;
  syncEpisodeDurationLocal: (id: string, duration: number) => void;
  syncProgressLocal: (id: string, seconds: number, completed?: boolean, epHint?: Episode) => void;
  importText: (opts: { title?: string; text: string; format?: "auto" | "srt" | "vtt" | "txt" }) => Promise<void>;
  importMedia: (file: File, title?: string) => Promise<void>;
  markHasTranscript: (episodeId: string) => void;

  refreshAgents: () => Promise<void>;
  refreshAsrStatus: () => Promise<void>;
  setAgentLoginState: (kind: string, login: FoundAgent["login"]) => Promise<void>;
  selectChatProvider: (id: string) => Promise<void>;
  selectChatModel: (providerId: string, model: string) => Promise<void>;
  saveProviderOverride: (id: string, patch: ProviderOverride) => Promise<void>;
  saveApiKey: (id: string, key: string) => Promise<void>;
  saveAsrKey: (id: string, key: string) => Promise<void>;
  saveCookies: (text: string) => Promise<boolean>;

  getAllProviders: () => ProviderConfig[];
  getChatProvider: () => ProviderConfig | undefined;
  getTranslateProvider: () => ProviderConfig | undefined;
  isProviderReady: (p?: ProviderConfig) => boolean;
}

function sameView(a: View, b: View): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === "show" && b.kind === "show") return a.id === b.id;
  if (a.kind === "episode" && b.kind === "episode") return a.id === b.id;
  return true;
}

function patchEpisodeAcrossLists(
  s: AppStore,
  id: string,
  patchFn: (e: Episode) => Episode,
): Pick<AppStore, "recentEpisodes" | "starredEpisodes" | "latestEpisodes" | "showEpisodes" | "episodeCache" | "current"> {
  const patchList = (list: Episode[]) => list.map((e) => (e.id === id ? patchFn(e) : e));
  const nextShowEps: Record<string, Episode[]> = {};
  for (const [k, list] of Object.entries(s.showEpisodes)) {
    nextShowEps[k] = patchList(list);
  }
  const cached = s.episodeCache[id];
  return {
    recentEpisodes: patchList(s.recentEpisodes),
    starredEpisodes: patchList(s.starredEpisodes),
    latestEpisodes: patchList(s.latestEpisodes),
    showEpisodes: nextShowEps,
    current: s.current?.id === id ? patchFn(s.current) : s.current,
    episodeCache: cached ? { ...s.episodeCache, [id]: patchFn(cached) } : s.episodeCache,
  };
}

function pruneEpisodesLocal(s: AppStore, idSet: Set<string>): Partial<AppStore> {
  const nextCache = { ...s.episodeCache };
  for (const id of idSet) delete nextCache[id];
  const nextShowEps: Record<string, Episode[]> = {};
  for (const [k, list] of Object.entries(s.showEpisodes)) {
    nextShowEps[k] = list.filter((e) => !idSet.has(e.id));
  }
  const isCur = !!(s.current && idSet.has(s.current.id));
  const inEp = s.view.kind === "episode" && idSet.has(s.view.id);
  return {
    recentEpisodes: s.recentEpisodes.filter((e) => !idSet.has(e.id)),
    starredEpisodes: s.starredEpisodes.filter((e) => !idSet.has(e.id)),
    latestEpisodes: s.latestEpisodes.filter((e) => !idSet.has(e.id)),
    episodeCache: nextCache,
    showEpisodes: nextShowEps,
    ...(isCur
      ? {
          current: null,
          playing: false,
          player: null,
          time: 0,
          length: 0,
          loadingSince: null,
          playWhenReady: null,
          seekWhenReady: null,
        }
      : {}),
    ...(inEp ? { view: { kind: "home" as const } } : {}),
  };
}

function mergeAgents(
  rawAgents: FoundAgent[],
  verified: Record<string, FoundAgent["login"]>,
): FoundAgent[] {
  return rawAgents
    .filter((a) => a.kind in AGENT_META)
    .map((a) => {
      const v = verified[a.kind];
      const login =
        a.login === "ready"
          ? "ready"
          : a.login === "unknown" && (v === "ready" || v === "needsLogin")
            ? v
            : a.login;
      return { ...a, login };
    });
}

let updateDownloadCtrl: AbortController | null = null;

type RefreshAllResponse = { shows: number; newEpisodes: number; failed?: number; skipped?: boolean };

let inFlightRefreshAll: Promise<RefreshAllResponse> | null = null;

const LAST_AUTO_ATTEMPT_KEY = "autoRefreshLastAttemptAt";
const LAST_AUTO_STATUS_KEY = "autoRefreshLastStatus";

let lastAttemptAtLocal = 0;
try {
  lastAttemptAtLocal = parseAutoRefreshTimestamp(localStorage.getItem(LAST_AUTO_ATTEMPT_KEY));
} catch {
  /* ignore */
}

function readLastAttemptShared(): number {
  try {
    const ls = parseAutoRefreshTimestamp(localStorage.getItem(LAST_AUTO_ATTEMPT_KEY));
    return Math.max(lastAttemptAtLocal, ls);
  } catch {
    return lastAttemptAtLocal;
  }
}

function writeLastAttemptShared(nowMs: number): void {
  lastAttemptAtLocal = nowMs;
  try {
    localStorage.setItem(LAST_AUTO_ATTEMPT_KEY, String(nowMs));
  } catch {
    /* ignore */
  }
}

function persistAutoRefreshStatus(atMs: number, text: string): void {
  const formatted = formatAutoRefreshStatus(atMs, text);
  useStore.setState({ autoRefreshStatus: formatted });
  try {
    localStorage.setItem(LAST_AUTO_STATUS_KEY, formatted);
  } catch {
    /* ignore */
  }
  void api.saveSettings({ [LAST_AUTO_STATUS_KEY]: formatted }).catch(() => {});
}

function readAutoRefreshStatusLocal(): string {
  try {
    return localStorage.getItem(LAST_AUTO_STATUS_KEY)?.trim() || "尚未自动刷新";
  } catch {
    return "尚未自动刷新";
  }
}

export const useStore = create<AppStore>((set, get) => ({
  ready: false,
  health: null,
  shows: [],
  recentEpisodes: [],
  starredEpisodes: [],
  latestEpisodes: [],
  showEpisodes: {},
  showHasMore: {},
  episodeCache: {},
  refreshingAll: false,
  autoRefreshStatus: readAutoRefreshStatusLocal(),

  view: { kind: "home" },
  history: [],

  current: null,
  playing: false,
  time: 0,
  length: 0,
  loadingSince: null,
  player: null,
  playWhenReady: null,
  seekWhenReady: null,

  agents: [],
  chatProviderId: "deepseek",
  chatModel: "",
  verifiedAgents: {},
  providerOverrides: {},
  keyStatus: {},
  asrKeyStatus: {},
  asrStatus: null,
  hasCookies: false,

  prefs: readPrefs(),
  settingsOpen: false,
  settingsSection: "appearance",
  settingsTargetId: null,
  networkDiagSeq: 0,
  importOpen: false,
  subscribeOpen: false,
  updateInfo: null,
  updateModalOpen: false,
  checkingUpdate: false,
  updateError: null,
  updateDownload: { status: "idle" },
  installingUpdate: false,
  notice: null,

  set: (patch) => set(patch),
  setNotice: (notice) => set({ notice }),
  notify: (text, ok = true, action) => set({ notice: { ok, text, action } }),
  openSettings: (section = "appearance", targetId = null) => {
    set({ settingsOpen: true, settingsSection: section, settingsTargetId: targetId ?? null });
    get().go({ kind: "settings" });
  },
  openNetworkDiagnostics: () => {
    set((s) => ({
      settingsOpen: true,
      settingsSection: "network",
      settingsTargetId: null,
      networkDiagSeq: s.networkDiagSeq + 1,
    }));
    get().go({ kind: "settings" });
  },
  closeSettings: () => {
    set({ settingsOpen: false, settingsTargetId: null });
    if (get().view.kind === "settings") {
      if (get().history.length > 0) get().back();
      else set({ view: { kind: "home" } });
    }
  },
  setImportOpen: (open) => set({ importOpen: open }),
  setSubscribeOpen: (open) => set({ subscribeOpen: open }),
  setUpdateModalOpen: (open) => set({ updateModalOpen: open }),

  checkUpdate: async (force = false) => {
    set({ checkingUpdate: true, updateError: null });
    try {
      const info = await api.checkUpdate(force);
      set((s) => {
        const staleReady =
          s.updateDownload.status !== "downloading" &&
          s.updateDownload.version &&
          s.updateDownload.version !== info.latestVersion;
        return {
          updateInfo: info,
          checkingUpdate: false,
          updateError: null,
          ...(staleReady ? { updateDownload: { status: "idle" } } : {}),
        };
      });
      return info;
    } catch (err) {
      const msg = err instanceof Error ? err.message : "检查更新失败，请检查本机网络或代理设置";
      set({ checkingUpdate: false, updateError: msg });
      return null;
    }
  },

  startUpdateDownload: async () => {
    const { updateInfo, updateDownload } = get();
    if (!updateInfo?.hasUpdate || updateDownload.status === "downloading") return;
    updateDownloadCtrl?.abort();
    const ctrl = new AbortController();
    updateDownloadCtrl = ctrl;
    const requestId = `upd-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
    const version = updateInfo.latestVersion;
    set({
      updateDownload: {
        status: "downloading",
        version,
        stage: "正在连接下载通道...",
        pct: 0,
      },
    });
    try {
      const res = await api.downloadUpdate({
        requestId,
        tagName: updateInfo.tagName,
        signal: ctrl.signal,
        onProgress: (p) => {
          if (updateDownloadCtrl !== ctrl) return;
          set((s) => ({
            updateDownload: {
              ...s.updateDownload,
              status: "downloading",
              version,
              stage: p.stage,
              pct: p.pct ?? s.updateDownload.pct,
              received: p.received ?? s.updateDownload.received,
              total: p.total ?? s.updateDownload.total,
            },
          }));
        },
      });
      if (updateDownloadCtrl !== ctrl) return;
      updateDownloadCtrl = null;
      set({
        updateDownload: {
          status: "ready",
          version,
          fileName: res.fileName,
          pct: 1,
          received: res.size,
          total: res.size,
        },
      });
      if (!get().updateModalOpen) {
        get().notify(`PodDesk v${version} 安装包已下载并校验完成`, true, {
          label: "去安装",
          run: () => get().setUpdateModalOpen(true),
        });
      }
    } catch (err) {
      if (updateDownloadCtrl !== ctrl) return;
      updateDownloadCtrl = null;
      if (ctrl.signal.aborted || (err instanceof DOMException && err.name === "AbortError")) {
        set({ updateDownload: { status: "idle" } });
        return;
      }
      const msg = err instanceof Error ? err.message : "下载安装包失败";
      set({ updateDownload: { status: "error", version, error: msg } });
    }
  },

  cancelUpdateDownload: () => {
    updateDownloadCtrl?.abort();
    updateDownloadCtrl = null;
    set({ updateDownload: { status: "idle" } });
  },

  installDownloadedUpdate: async () => {
    const { updateDownload, installingUpdate } = get();
    if (installingUpdate || updateDownload.status !== "ready" || !updateDownload.fileName) return;
    set({ installingUpdate: true });
    try {
      const res = await api.installUpdate(updateDownload.fileName);
      if (res.willQuit) {
        get().notify("已启动安装向导，PodDesk 即将自动退出以完成更新");
      } else {
        get().notify("已打开安装包，请按提示完成安装覆盖");
      }
    } catch (err) {
      get().notify(err instanceof Error ? err.message : "打开安装包失败", false);
    } finally {
      set({ installingUpdate: false });
    }
  },

  go: (v) => {
    const cur = get().view;
    if (sameView(cur, v)) return;
    const s = get();
    if (s.view.kind === "episode" && s.current && s.time > 0) {
      const playingEp = s.current;
      const changed = Math.abs(s.time - (playingEp.progress ?? 0)) >= 1;
      const missingFromRecent = s.time > 5 && !s.recentEpisodes.some((e) => e.id === playingEp.id && e.progress > 5);
      if (changed || missingFromRecent) {
        s.syncProgressLocal(playingEp.id, s.time, undefined, playingEp);
        void api.setProgress(playingEp.id, s.time).catch(() => {});
      }
    }
    set((prev) => ({
      view: v,
      settingsOpen: v.kind === "settings",
      history: [...prev.history.slice(-30), cur],
    }));
  },

  back: () => {
    const hist = get().history;
    if (!hist.length) return;
    const s = get();
    if (s.view.kind === "episode" && s.current && s.time > 0) {
      const playingEp = s.current;
      const changed = Math.abs(s.time - (playingEp.progress ?? 0)) >= 1;
      const missingFromRecent = s.time > 5 && !s.recentEpisodes.some((e) => e.id === playingEp.id && e.progress > 5);
      if (changed || missingFromRecent) {
        s.syncProgressLocal(playingEp.id, s.time, undefined, playingEp);
        void api.setProgress(playingEp.id, s.time).catch(() => {});
      }
    }
    const prev = hist[hist.length - 1];
    set({ view: prev, settingsOpen: prev.kind === "settings", history: hist.slice(0, -1) });
  },

  openEpisode: (ep) => {
    set((s) => ({
      episodeCache: { ...s.episodeCache, [ep.id]: ep },
    }));
    get().go({ kind: "episode", id: ep.id });
  },

  load: (ep) => {
    const cur = get().current;
    if (cur?.id === ep.id && cur.videoId === ep.videoId) return;
    if (cur) flushListen(cur.id);
    set((s) => ({
      current: ep,
      playing: false,
      time: ep.progress ?? 0,
      length: ep.duration ?? 0,
      loadingSince: null,
      player: null,
      playWhenReady: s.playWhenReady === ep.id ? s.playWhenReady : null,
      seekWhenReady: s.seekWhenReady?.id === ep.id ? s.seekWhenReady : null,
    }));
  },

  offerPlayer: (handle, meta) => {
    const s = get();
    if (s.current?.id !== handle.episodeId) return;
    set({
      player: handle,
      ...(meta?.length ? { length: meta.length } : {}),
    });
    if (s.seekWhenReady && s.seekWhenReady.id === handle.episodeId) {
      const at = s.seekWhenReady.at;
      set({ seekWhenReady: null, playWhenReady: null });
      window.setTimeout(() => handle.seek(at), 0);
    } else if (s.playWhenReady === handle.episodeId) {
      set({ playWhenReady: null });
      window.setTimeout(() => handle.play(), 0);
    }
  },

  withdrawPlayer: (handle) => {
    if (get().player === handle) {
      set({ player: null, playing: false, loadingSince: null });
    }
  },

  seekToEpisode: (ep, seconds) => {
    const s = get();
    const target = Math.max(0, seconds);
    if (s.current?.id === ep.id) {
      set({ time: target });
      if (s.player) {
        s.player.seek(target);
      } else {
        set({ seekWhenReady: { id: ep.id, at: target }, playWhenReady: null, loadingSince: Date.now() });
      }
      return;
    }
    set({
      current: { ...ep, progress: target },
      time: target,
      length: ep.duration ?? 0,
      playing: false,
      player: null,
      seekWhenReady: { id: ep.id, at: target },
      playWhenReady: null,
      loadingSince: Date.now(),
    });
  },

  playSoon: (id) => {
    const s = get();
    set({
      loadingSince: Date.now(),
      seekWhenReady: s.seekWhenReady?.id === id ? s.seekWhenReady : null,
    });
    if (s.current?.id === id && s.player) {
      s.player.play();
      return;
    }
    set({ playWhenReady: id });
  },

  clearPlaybackPending: (episodeId) => {
    const s = get();
    if (episodeId && s.current?.id !== episodeId) return;
    set({
      loadingSince: null,
      playing: false,
      playWhenReady: null,
      seekWhenReady: null,
    });
  },

  closeMiniPlayer: () => {
    const s = get();
    const cur = s.current;
    if (cur) flushListen(cur.id);
    const savedAt = cur && s.time > 0 ? Math.floor(s.time) : null;
    if (cur && savedAt && savedAt > 0) {
      s.syncProgressLocal(cur.id, savedAt, undefined, cur);
      void api.setProgress(cur.id, savedAt).catch(() => {});
    }
    set({
      current: null,
      playing: false,
      time: 0,
      length: 0,
      loadingSince: null,
      player: null,
      playWhenReady: null,
      seekWhenReady: null,
    });
  },

  savePrefs: (patch) => {
    const prev = get().prefs;
    const synced: Partial<Prefs> = { ...patch };
    if (patch.titleDisplayMode && patch.autoTranslateTitles === undefined) {
      synced.autoTranslateTitles = patch.titleDisplayMode !== "orig-only";
    } else if (patch.autoTranslateTitles !== undefined && patch.titleDisplayMode === undefined) {
      synced.titleDisplayMode = patch.autoTranslateTitles ? "zh-only" : "orig-only";
    }
    const next = { ...prev, ...synced };
    set({ prefs: next });
    savePrefsLocal(next);
  },

  getAllProviders: () => buildProviders(get().agents, get().providerOverrides, get().verifiedAgents),

  getChatProvider: () => {
    const all = get().getAllProviders();
    const id = get().chatProviderId;
    const base = all.find((p) => p.id === id) ?? all[0];
    if (!base) return undefined;
    const m = get().chatModel;
    return m ? { ...base, model: m } : base;
  },

  getTranslateProvider: () => {
    const all = get().getAllProviders();
    const { translateProviderId, translateModel } = get().prefs;
    if (translateProviderId && translateProviderId !== "follow") {
      const hit = all.find((p) => p.id === translateProviderId);
      if (hit) return translateModel ? { ...hit, model: translateModel } : hit;
    }
    const id = get().chatProviderId;
    const base = all.find((p) => p.id === id) ?? all[0];
    if (!base) return undefined;
    const m = get().chatModel;
    return m ? { ...base, model: m } : base;
  },

  isProviderReady: (p) => {
    if (!p) return false;
    if (p.protocol === "cli") return p.login === "ready";
    if (!p.needsKey) return !!(p.baseUrl && p.model);
    return !!(p.baseUrl && p.model && get().keyStatus[p.id]);
  },

  bootstrap: async (opts) => {
    const [health, settings, shows, recent, starred, latest] = await Promise.all([
      api.health(),
      api.getSettings(),
      api.listShows(),
      api.recentEpisodes(),
      api.starredEpisodes().catch(() => [] as Episode[]),
      api.listEpisodes(undefined, 200).catch(() => [] as Episode[]),
    ]);

    const overrides = parseJsonSafe<Record<string, ProviderOverride>>(settings.providerOverrides, {});
    const verifiedAgents = parseJsonSafe<Record<string, FoundAgent["login"]>>(settings.verifiedAgents, {});
    const savedChat = settings.chatProvider;
    const initialProvider =
      savedChat && savedChat !== "gemini" && savedChat !== "qwen" ? savedChat : "deepseek";
    const chatModel = savedChat === initialProvider ? (settings.chatModel ?? "") : "";

    const cacheEntries: Record<string, Episode> = {};
    for (const e of latest) cacheEntries[e.id] = e;
    for (const e of starred) cacheEntries[e.id] = e;
    for (const e of recent) cacheEntries[e.id] = e;

    const autoRefreshStatus = settings.autoRefreshLastStatus?.trim();
    set((s) => ({
      ready: true,
      health,
      shows,
      recentEpisodes: recent,
      starredEpisodes: starred,
      latestEpisodes: latest,
      episodeCache: { ...s.episodeCache, ...cacheEntries },
      providerOverrides: overrides,
      verifiedAgents,
      chatProviderId: initialProvider,
      chatModel,
      ...(autoRefreshStatus ? { autoRefreshStatus } : {}),
    }));

    const runHeavyHydration = async () => {
      const [rawAgents, asrStatus, cookiesRes] = await Promise.all([
        api.detectAgents().catch(() => [] as FoundAgent[]),
        api.getAsrModels().catch(() => null),
        api.getCookiesStatus().catch(() => ({ hasCookies: false })),
      ]);

      const agents = mergeAgents(rawAgents, verifiedAgents);
      const readyAgent = agents.find((a) => a.login === "ready");
      const resolvedChat =
        savedChat && savedChat !== "gemini" && savedChat !== "qwen"
          ? savedChat
          : readyAgent?.kind || "deepseek";

      set((s) => {
        const nextChoice = normalizeAsrChoice(s.prefs.asrChoice, asrStatus);
        const nextPrefs = nextChoice !== s.prefs.asrChoice ? { ...s.prefs, asrChoice: nextChoice } : s.prefs;
        if (nextChoice !== s.prefs.asrChoice) savePrefsLocal(nextPrefs);
        return {
          agents,
          asrStatus,
          prefs: nextPrefs,
          hasCookies: cookiesRes.hasCookies,
          chatProviderId:
            s.chatProviderId === initialProvider ? resolvedChat : s.chatProviderId,
        };
      });

      const presets = buildProviders(agents, overrides, verifiedAgents).filter((p) => p.needsKey);
      const [keyEntries, asrKeyEntries] = await Promise.all([
        Promise.all(
          presets.map(async (p) => {
            const res = await api.hasKey(p.id).catch(() => ({ hasKey: false }));
            return [p.id, res.hasKey] as const;
          }),
        ),
        Promise.all(
          CLOUD_ASR_PRESETS.filter((p) => p.needsKey).map(async (p) => {
            const res = await api.hasKey(`asr.${p.id}`).catch(() => ({ hasKey: false }));
            return [p.id, res.hasKey] as const;
          }),
        ),
      ]);
      set({
        keyStatus: Object.fromEntries(keyEntries),
        asrKeyStatus: Object.fromEntries(asrKeyEntries),
      });

      if (readyAgent) {
        void api.warmAgent(readyAgent.kind).catch(() => {});
      }
      void get().checkUpdate(false).catch(() => {});
    };

    if (opts?.deferHeavy) {
      window.setTimeout(() => void runHeavyHydration(), 2100);
    } else {
      await runHeavyHydration();
    }
  },

  refreshLibrary: async () => {
    const [shows, recent, starred, latest] = await Promise.all([
      api.listShows(),
      api.recentEpisodes(),
      api.starredEpisodes().catch(() => [] as Episode[]),
      api.listEpisodes(undefined, 200).catch(() => [] as Episode[]),
    ]);
    set((s) => {
      const nextCache = { ...s.episodeCache };
      for (const e of latest) nextCache[e.id] = e;
      for (const e of starred) nextCache[e.id] = e;
      for (const e of recent) nextCache[e.id] = e;
      return { shows, recentEpisodes: recent, starredEpisodes: starred, latestEpisodes: latest, episodeCache: nextCache };
    });
  },

  loadShowEpisodes: async (showId) => {
    const eps = await api.listEpisodes(showId, 500);
    set((s) => {
      const nextCache = { ...s.episodeCache };
      for (const e of eps) nextCache[e.id] = e;
      return {
        showEpisodes: { ...s.showEpisodes, [showId]: eps },
        episodeCache: nextCache,
      };
    });
    return eps;
  },

  addSubscription: async (input) => {
    const res = await api.addSubscription(input);
    await get().refreshLibrary();
    if (res.episode) {
      get().openEpisode(res.episode);
      get().notify(`已打开单集：${res.episode.title}`);
    } else if (res.show) {
      const showId = res.show.id;
      if (typeof res.hasMore === "boolean") {
        const more = res.hasMore;
        set((s) => ({
          showHasMore: { ...s.showHasMore, [showId]: more },
        }));
      }
      await get().loadShowEpisodes(showId);
      get().go({ kind: "show", id: showId });
      get().notify(`已订阅「${res.show.title}」（${res.episodesCount ?? 0} 集）`);
    }
  },

  refreshShow: async (id) => {
    let res: { show: Show; episodesCount: number; newEpisodes?: number };
    try {
      res = await api.refreshShow(id);
    } catch (err) {
      const msg = err instanceof Error ? err.message : "刷新失败，请检查网络或代理";
      get().notify(
        msg,
        false,
        NET_ERR_RE.test(msg) ? { label: "检查网络", run: () => get().openSettings("network") } : undefined,
      );
      return;
    }
    try {
      await Promise.all([get().refreshLibrary(), get().loadShowEpisodes(id)]);
    } catch {
      /* ignore secondary reload error after backend refresh succeeded */
    }
    const added = res.newEpisodes ?? 0;
    if (added > 0) {
      get().notify(`已刷新「${res.show.title}」，新增 ${added} 集`);
    } else if (typeof res.newEpisodes === "number") {
      get().notify(`已刷新「${res.show.title}」，已是最新`);
    } else {
      get().notify(`已刷新「${res.show.title}」（${res.episodesCount} 集）`);
    }
  },

  refreshAllShows: async () => {
    if (get().refreshingAll) return;
    set({ refreshingAll: true });
    const wasAutoRunning = inFlightRefreshAll !== null;
    try {
      if (!inFlightRefreshAll) {
        inFlightRefreshAll = api.refreshAllShows().finally(() => {
          inFlightRefreshAll = null;
        });
      }
      const res = await inFlightRefreshAll;
      writeLastAttemptShared(Date.now());
      if (res.skipped) {
        get().notify(
          wasAutoRunning ? "订阅仍在后台刷新中，请稍候" : "其他窗口正在刷新订阅，请稍候",
        );
        return;
      }
      const v = get().view;
      await Promise.all([
        get().refreshLibrary(),
        v.kind === "show" ? get().loadShowEpisodes(v.id) : Promise.resolve(),
      ]);
      const failed = res.failed ?? 0;
      const netAction = { label: "检查网络", run: () => get().openSettings("network") };
      if (failed > 0 && res.shows === 0) {
        get().notify(`刷新失败（${failed} 个订阅暂不可用，请检查网络或代理）`, false, netAction);
        persistAutoRefreshStatus(Date.now(), `${failed} 个源暂不可用`);
      } else if (failed > 0) {
        const addedPart = res.newEpisodes > 0 ? `，新增 ${res.newEpisodes} 集` : "";
        get().notify(`已刷新 ${res.shows} 个订阅${addedPart}（${failed} 个失败）`, false, netAction);
        persistAutoRefreshStatus(Date.now(), `新增 ${res.newEpisodes} 集（${failed} 个失败）`);
      } else if (res.newEpisodes > 0) {
        get().notify(`已刷新 ${res.shows} 个订阅，新增 ${res.newEpisodes} 集`);
        persistAutoRefreshStatus(Date.now(), `新增 ${res.newEpisodes} 集`);
      } else {
        get().notify(`已刷新 ${res.shows} 个订阅，已是最新`);
        persistAutoRefreshStatus(Date.now(), "已是最新");
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : "全部刷新失败";
      get().notify(
        msg,
        false,
        NET_ERR_RE.test(msg) ? { label: "检查网络", run: () => get().openSettings("network") } : undefined,
      );
      persistAutoRefreshStatus(Date.now(), "刷新失败");
    } finally {
      set({ refreshingAll: false });
    }
  },

  runStartupAutoRefresh: async () => {
    if (!get().prefs.autoRefreshOnLaunch) return;
    let lastAttemptAt = readLastAttemptShared();
    try {
      const s = await api.getSettings();
      const dbAttempt = parseAutoRefreshTimestamp(s[LAST_AUTO_ATTEMPT_KEY]);
      if (dbAttempt > lastAttemptAt) lastAttemptAt = dbAttempt;
      const savedStatus = s[LAST_AUTO_STATUS_KEY];
      if (savedStatus) set({ autoRefreshStatus: savedStatus });
    } catch {
      /* offline settings read: fall back to local attempt timestamp */
    }
    const nowMs = Date.now();
    if (
      !shouldRunStartupAutoRefresh({
        enabled: get().prefs.autoRefreshOnLaunch,
        hasShows: get().shows.length > 0,
        nowMs,
        lastAttemptAt,
        online: typeof navigator === "undefined" ? true : navigator.onLine !== false,
      })
    ) {
      return;
    }
    writeLastAttemptShared(nowMs);
    void api.saveSettings({ [LAST_AUTO_ATTEMPT_KEY]: String(nowMs) }).catch(() => {});

    let p: Promise<RefreshAllResponse> | null = null;
    try {
      p = api.refreshAllShows();
      inFlightRefreshAll = p;
      const res = await p;
      if (inFlightRefreshAll === p) inFlightRefreshAll = null;

      // Manual refresh took over this same in-flight promise: let it handle UI feedback.
      if (get().refreshingAll) return;
      if (res.skipped) return;

      const summary = summarizeAutoRefresh(res);
      persistAutoRefreshStatus(Date.now(), summary.text);

      if (res.newEpisodes > 0) {
        await get().refreshLibrary();
        // Do not overwrite an existing toast such as update-ready or an error notice.
        if (!get().notice && document.visibilityState !== "hidden") {
          get().notify(`为你找到 ${res.newEpisodes} 个新单集`, true, {
            label: "查看",
            run: () => get().openHomeUpdates(),
          });
        }
      }
    } catch (err) {
      if (inFlightRefreshAll && inFlightRefreshAll === p) inFlightRefreshAll = null;
      if (!get().refreshingAll) {
        console.warn("[PodDesk] 启动自动刷新未完成：", err);
        persistAutoRefreshStatus(Date.now(), "网络暂不可用");
      }
    }
  },

  openHomeUpdates: () => {
    try {
      localStorage.setItem("podcast-desk-home-tab", "updates");
    } catch {
      /* ignore */
    }
    get().go({ kind: "home" });
    window.dispatchEvent(new CustomEvent("poddesk:show-updates-tab"));
  },

  loadMoreShow: async (id) => {
    const res = await api.loadMoreShow(id);
    set((s) => ({
      showHasMore: { ...s.showHasMore, [id]: res.hasMore },
    }));
    await Promise.all([get().loadShowEpisodes(id), get().refreshLibrary()]);
    if (res.added > 0) {
      get().notify(`已加载 ${res.added} 集更早单集`);
    } else if (!res.hasMore) {
      get().notify("已加载全部公开单集");
    }
    return { added: res.added, hasMore: res.hasMore };
  },

  markShowAllCompleted: async (id, isVideo) => {
    const res = await api.markShowAllCompleted(id);
    await Promise.all([get().loadShowEpisodes(id), get().refreshLibrary()]);
    get().notify(
      res.updated > 0
        ? `已将本频道 ${res.updated} 集标为${isVideo ? "已看" : "已听"}`
        : "当前没有未看单集",
    );
  },

  deleteShow: async (id) => {
    await api.removeShow(id);
    const v = get().view;
    if (v.kind === "show" && v.id === id) {
      set({ view: { kind: "home" } });
    }
    set((s) => {
      const next = { ...s.showEpisodes };
      delete next[id];
      const nextMore = { ...s.showHasMore };
      delete nextMore[id];
      return { showEpisodes: next, showHasMore: nextMore };
    });
    await get().refreshLibrary();
    get().notify("已取消订阅");
  },

  deleteEpisode: async (id) => {
    await api.removeEpisode(id);
    set((s) => pruneEpisodesLocal(s, new Set([id])));
    await get().refreshLibrary();
    get().notify("已删除该单集及关联本地数据");
  },

  deleteEpisodes: async (ids) => {
    const unique = Array.from(new Set(ids.map((id) => id.trim()).filter(Boolean)));
    if (unique.length === 0) return 0;
    const res = await api.removeEpisodes(unique);
    set((s) => pruneEpisodesLocal(s, new Set(unique)));
    await get().refreshLibrary();
    const count = res.deleted || unique.length;
    get().notify(`已删除 ${count} 条记录及关联本地数据`);
    return count;
  },

  toggleEpisodeCompleted: async (ep, next) => {
    const target = next ?? !ep.completed;
    const res = await api.setCompleted(ep.id, target);
    const updated = res.episode;
    set((s) => ({
      ...patchEpisodeAcrossLists(s, ep.id, () => updated),
      episodeCache: { ...s.episodeCache, [ep.id]: updated },
    }));
    void Promise.all([api.listShows(), api.recentEpisodes()])
      .then(([shows, recent]) => {
        set({ shows, recentEpisodes: recent });
      })
      .catch(() => {});
    get().notify(
      target ? (ep.videoId ? "已标为已看" : "已标为已听") : ep.videoId ? "已标为未看" : "已标为未听",
    );
  },

  toggleEpisodeStarred: async (ep, next) => {
    const target = next ?? !ep.starred;
    const res = await api.setStarred(ep.id, target);
    const updated = res.episode;
    set((s) => {
      const patched = patchEpisodeAcrossLists(s, ep.id, () => updated);
      const nextStarred = target
        ? [updated, ...s.starredEpisodes.filter((e) => e.id !== ep.id)]
        : s.starredEpisodes.filter((e) => e.id !== ep.id);
      return {
        ...patched,
        starredEpisodes: nextStarred,
        episodeCache: { ...s.episodeCache, [ep.id]: updated },
      };
    });
    get().notify(target ? "已收藏该单集" : "已取消收藏");
  },

  touchEpisodeLocal: (ep) => {
    set((s) => {
      const touched: Episode = { ...ep, touchedAt: Math.max(ep.touchedAt ?? 0, Date.now()) };
      const qualifies =
        touched.progress > 0 ||
        touched.hasTranscript ||
        touched.showId === "single" ||
        s.recentEpisodes.some((e) => e.id === touched.id);
      return {
        episodeCache: { ...s.episodeCache, [touched.id]: touched },
        ...(qualifies ? { recentEpisodes: upsertRecentTop(s.recentEpisodes, touched) } : {}),
      };
    });
  },

  syncEpisodeDurationLocal: (id, duration) => {
    if (!Number.isFinite(duration) || duration <= 0) return;
    set((s) => {
      const patch = (e: Episode): Episode => (e.id === id && (!e.duration || e.duration <= 0) ? { ...e, duration } : e);
      return {
        ...patchEpisodeAcrossLists(s, id, patch),
        length: s.current?.id === id && (!s.length || s.length <= 0) ? duration : s.length,
      };
    });
  },

  syncProgressLocal: (id, seconds, completed, epHint) => {
    const prevDone = !!(get().episodeCache[id]?.completed || (get().current?.id === id && get().current?.completed));
    const newlyCompleted = completed === true && !prevDone;
    const nextSec = Math.max(0, seconds);
    const now = Date.now();
    set((s) => {
      const patch = (e: Episode): Episode =>
        e.id === id
          ? {
              ...e,
              progress: nextSec,
              touchedAt: now,
              ...(completed !== undefined ? { completed } : {}),
            }
          : e;
      const base =
        s.episodeCache[id] ??
        s.recentEpisodes.find((e) => e.id === id) ??
        s.starredEpisodes.find((e) => e.id === id) ??
        (s.current?.id === id ? s.current : undefined) ??
        epHint ??
        s.latestEpisodes.find((e) => e.id === id) ??
        Object.values(s.showEpisodes)
          .flat()
          .find((e) => e.id === id);
      const updated = base ? patch(base) : undefined;
      const promote = updated && (nextSec > 0 || completed !== undefined || s.recentEpisodes.some((e) => e.id === id));
      const patched = patchEpisodeAcrossLists(s, id, patch);
      return {
        ...patched,
        recentEpisodes: promote && updated ? upsertRecentTop(s.recentEpisodes, updated) : patched.recentEpisodes,
        episodeCache: updated ? { ...s.episodeCache, [id]: updated } : s.episodeCache,
      };
    });
    if (newlyCompleted) {
      void api
        .listShows()
        .then((shows) => set({ shows }))
        .catch(() => {});
    }
  },

  importText: async (opts) => {
    const res = await api.importText(opts);
    await get().refreshLibrary();
    get().openEpisode(res.episode);
    get().notify(`已导入文稿「${res.episode.title}」（${res.transcript.segments.length} 段）`);
  },

  importMedia: async (file, title) => {
    const res = await api.importMedia(file, title);
    await get().refreshLibrary();
    get().openEpisode(res.episode);
    get().notify(`已导入本地音视频「${res.episode.title}」`);
  },

  markHasTranscript: (episodeId) => {
    set((s) => patchEpisodeAcrossLists(s, episodeId, (e) => ({ ...e, hasTranscript: true })));
  },

  refreshAgents: async () => {
    const rawAgents = await api.detectAgents();
    const verified = get().verifiedAgents;
    set({ agents: mergeAgents(rawAgents, verified) });
  },

  refreshAsrStatus: async () => {
    const asrStatus = await api.getAsrModels();
    set({ asrStatus });
  },

  setAgentLoginState: async (kind, login) => {
    const nextVerified = { ...get().verifiedAgents, [kind]: login };
    set((s) => ({
      verifiedAgents: nextVerified,
      agents: s.agents.map((a) => (a.kind === kind ? { ...a, login } : a)),
    }));
    await api.saveSettings({ verifiedAgents: JSON.stringify(nextVerified) });
  },

  selectChatProvider: async (id) => {
    set({ chatProviderId: id, chatModel: "" });
    await api.saveSettings({ chatProvider: id, chatModel: "" });
    const p = get().getAllProviders().find((x) => x.id === id);
    if (p?.protocol === "cli" && p.login === "ready") {
      void api.warmAgent(p.id).catch(() => {});
    }
  },

  selectChatModel: async (providerId, model) => {
    set({ chatProviderId: providerId, chatModel: model });
    await api.saveSettings({ chatProvider: providerId, chatModel: model });
    const p = get().getAllProviders().find((x) => x.id === providerId);
    if (p?.protocol === "cli" && p.login === "ready") {
      void api.warmAgent(p.id).catch(() => {});
    }
  },

  saveProviderOverride: async (id, patch) => {
    const next = {
      ...get().providerOverrides,
      [id]: { ...get().providerOverrides[id], ...patch },
    };
    set({ providerOverrides: next });
    await api.saveSettings({ providerOverrides: JSON.stringify(next) });
  },

  saveApiKey: async (id, key) => {
    const res = await api.setKey(id, key);
    set((s) => ({ keyStatus: { ...s.keyStatus, [id]: res.hasKey } }));
  },

  saveAsrKey: (id, key) =>
    api.setKey(`asr.${id}`, key).then((res) => {
      set((s) => ({ asrKeyStatus: { ...s.asrKeyStatus, [id]: res.hasKey } }));
    }),

  saveCookies: async (text) => {
    const res = await api.saveCookies(text);
    set({ hasCookies: res.hasCookies });
    return res.hasCookies;
  },
}));
