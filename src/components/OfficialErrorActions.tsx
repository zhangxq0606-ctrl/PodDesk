import { Activity, LogIn } from "lucide-react";
import { api, type Episode } from "../lib/api";
import { isBilibiliEpisode, isYouTubeEpisode } from "../lib/videoSource";
import { useStore } from "../store";

const NET_OR_AUTH_RE = /429|403|401|限流|代理|网络|超时|登录|验证|cookie|yt-dlp/i;

/** Renders quick network/login recovery actions when official caption fetching hits rate limits or anti-bot checks. */
export function OfficialErrorActions({
  ep,
  officialError,
  ytLoginSupported,
}: {
  ep: Episode;
  officialError?: string | null;
  ytLoginSupported?: boolean;
}) {
  if (isBilibiliEpisode(ep) || !officialError || !NET_OR_AUTH_RE.test(officialError)) {
    return null;
  }

  const isYt = isYouTubeEpisode(ep);
  const { notify, openSettings, openNetworkDiagnostics } = useStore.getState();

  return (
    <div className="row-actions center" style={{ marginTop: 2 }}>
      {isYt && ytLoginSupported && (
        <button
          type="button"
          className="btn sm"
          onClick={() => {
            void api.openYouTubeLogin().catch((err) => {
              notify(err instanceof Error ? err.message : "打开登录窗口失败", false);
            });
          }}
        >
          <LogIn size={13} />
          <span>登录 YouTube</span>
        </button>
      )}
      {isYt && !ytLoginSupported && (
        <button type="button" className="btn sm" onClick={() => openSettings("network")}>
          配置代理 / Cookie
        </button>
      )}
      <button type="button" className="btn sm" onClick={openNetworkDiagnostics}>
        <Activity size={13} />
        <span>网络诊断</span>
      </button>
    </div>
  );
}
