import { api } from "./api";

export interface ListenBuffer {
  episodeId: string;
  lastTickMs: number;
  pendingSec: number;
  translated: boolean;
}

export interface ListenFlushPayload {
  episodeId: string;
  seconds: number;
  translated: boolean;
}

const FLUSH_INTERVAL_SEC = 15;
const MIN_FLUSH_SEC = 1;
const MAX_GAP_SEC = 4;

/** Advance the wall-clock listen accumulator and return a payload when ready to flush. */
export function stepListenBuffer(
  buf: ListenBuffer | null,
  opts: {
    episodeId: string;
    playing: boolean;
    translated: boolean;
    nowMs: number;
  },
): { next: ListenBuffer | null; flush: ListenFlushPayload | null } {
  const { episodeId, playing, translated, nowMs } = opts;

  if (buf && buf.episodeId !== episodeId) {
    const flush =
      buf.pendingSec >= MIN_FLUSH_SEC
        ? { episodeId: buf.episodeId, seconds: buf.pendingSec, translated: buf.translated }
        : null;
    return {
      next: playing ? { episodeId, lastTickMs: nowMs, pendingSec: 0, translated } : null,
      flush,
    };
  }

  if (!playing) {
    if (!buf) return { next: null, flush: null };
    if (buf.pendingSec >= MIN_FLUSH_SEC) {
      return {
        next: null,
        flush: { episodeId: buf.episodeId, seconds: buf.pendingSec, translated: buf.translated },
      };
    }
    return {
      next: { ...buf, lastTickMs: 0 },
      flush: null,
    };
  }

  if (!buf) {
    return {
      next: { episodeId, lastTickMs: nowMs, pendingSec: 0, translated },
      flush: null,
    };
  }

  const rawDt = buf.lastTickMs > 0 ? (nowMs - buf.lastTickMs) / 1000 : 0;
  const added = rawDt > 0 && rawDt <= MAX_GAP_SEC ? rawDt : 0;
  const pendingSec = buf.pendingSec + added;
  const nextTranslated = buf.translated || translated;

  if (pendingSec >= FLUSH_INTERVAL_SEC) {
    return {
      next: { episodeId, lastTickMs: nowMs, pendingSec: 0, translated },
      flush: { episodeId, seconds: pendingSec, translated: nextTranslated },
    };
  }

  return {
    next: { episodeId, lastTickMs: nowMs, pendingSec, translated: nextTranslated },
    flush: null,
  };
}

let activeBuffer: ListenBuffer | null = null;

function dispatchFlush(payload: ListenFlushPayload | null): void {
  if (!payload || payload.seconds < MIN_FLUSH_SEC) return;
  void api.logListen(payload.episodeId, payload.seconds, payload.translated).catch(() => {});
}

export function tickListen(episodeId: string, playing: boolean, translated: boolean): void {
  const { next, flush } = stepListenBuffer(activeBuffer, {
    episodeId,
    playing,
    translated,
    nowMs: Date.now(),
  });
  activeBuffer = next;
  dispatchFlush(flush);
}

export function flushListen(episodeId?: string): void {
  if (!activeBuffer) return;
  if (episodeId && activeBuffer.episodeId !== episodeId) return;
  const payload =
    activeBuffer.pendingSec >= MIN_FLUSH_SEC
      ? {
          episodeId: activeBuffer.episodeId,
          seconds: activeBuffer.pendingSec,
          translated: activeBuffer.translated,
        }
      : null;
  activeBuffer = null;
  dispatchFlush(payload);
}
