export const AUTO_REFRESH_DELAY_AFTER_SPLASH_MS = 2500;
export const AUTO_REFRESH_STARTUP_COOLDOWN_MS = 10 * 60 * 1000;

export interface RefreshAllResult {
  shows: number;
  newEpisodes: number;
  failed?: number;
  skipped?: boolean;
}

export function parseAutoRefreshTimestamp(raw: string | undefined | null): number {
  if (!raw) return 0;
  const n = Number(raw);
  return Number.isFinite(n) && n > 0 ? n : 0;
}

export function shouldRunStartupAutoRefresh(opts: {
  enabled: boolean;
  hasShows: boolean;
  nowMs: number;
  lastAttemptAt: number;
  online?: boolean;
}): boolean {
  if (!opts.enabled || !opts.hasShows) return false;
  if (opts.online === false) return false;
  return opts.nowMs - opts.lastAttemptAt >= AUTO_REFRESH_STARTUP_COOLDOWN_MS;
}

export function summarizeAutoRefresh(res: RefreshAllResult): { success: boolean; text: string } {
  if (res.skipped) {
    return { success: false, text: "已跳过（另一窗口正在刷新）" };
  }
  if (res.shows <= 0) {
    const failed = res.failed ?? 0;
    return { success: false, text: failed > 0 ? `${failed} 个订阅源暂不可用` : "没有可刷新的订阅" };
  }
  const base = res.newEpisodes > 0 ? `发现 ${res.newEpisodes} 个新单集` : "已是最新";
  const suffix = res.failed && res.failed > 0 ? `（${res.failed} 个源暂不可用）` : "";
  return { success: true, text: `${base}${suffix}` };
}

export function formatAutoRefreshStatus(atMs: number, summary: string): string {
  if (!atMs) return summary;
  const d = new Date(atMs);
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${hh}:${mm} · ${summary}`;
}
