import { useEffect } from "react";
import { CheckCircle2, Copy, Download, ExternalLink, Loader2, RefreshCw, ShieldCheck, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { useStore } from "../store";
import { copyTextSafe } from "./chat/CopyMenu";
import { Markdown } from "./Markdown";

const MAC_QUARANTINE_CMD = "xattr -dr com.apple.quarantine /Applications/PodDesk.app";
const noopSeek = () => {};

function formatAssetSize(bytes?: number | null): string | null {
  if (!bytes || bytes <= 0) return null;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${Math.round(bytes / 1024)} KB`;
}

export function UpdateModal() {
  const {
    open,
    setOpen,
    updateInfo,
    checkingUpdate,
    checkUpdate,
    updateDownload,
    installingUpdate,
    startUpdateDownload,
    cancelUpdateDownload,
    installDownloadedUpdate,
    notify,
  } = useStore(
    useShallow((s) => ({
      open: s.updateModalOpen,
      setOpen: s.setUpdateModalOpen,
      updateInfo: s.updateInfo,
      checkingUpdate: s.checkingUpdate,
      checkUpdate: s.checkUpdate,
      updateDownload: s.updateDownload,
      installingUpdate: s.installingUpdate,
      startUpdateDownload: s.startUpdateDownload,
      cancelUpdateDownload: s.cancelUpdateDownload,
      installDownloadedUpdate: s.installDownloadedUpdate,
      notify: s.notify,
    })),
  );

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, setOpen]);

  if (!open || !updateInfo) return null;

  const sizeLabel = formatAssetSize(updateInfo.assetSize);
  const dateLabel = updateInfo.publishedAt ? updateInfo.publishedAt.slice(0, 10) : null;
  const isMac =
    updateInfo.platform === "macos-arm64" ||
    (typeof navigator !== "undefined" && navigator.platform.toLowerCase().includes("mac"));
  const isSameVersionDownload = updateDownload.version === updateInfo.latestVersion;
  const isDownloading = updateDownload.status === "downloading";
  const isReady = isSameVersionDownload && updateDownload.status === "ready" && !!updateDownload.fileName;
  const downloadErr = isSameVersionDownload && updateDownload.status === "error" ? updateDownload.error : null;
  const pctNum = updateDownload.pct != null ? Math.round(updateDownload.pct * 100) : null;
  const recLabel = formatAssetSize(updateDownload.received);
  const totLabel = formatAssetSize(updateDownload.total ?? updateInfo.assetSize);
  const fallbackBrowserUrl = updateInfo.mirrorDownloadUrl || updateInfo.downloadUrl;

  return (
    <div
      className="modal-back"
      onClick={(e) => {
        if (e.target === e.currentTarget) setOpen(false);
      }}
      role="dialog"
      aria-modal="true"
      aria-labelledby="updateModalTitle"
    >
      <div className="modal update-modal">
        <div className="modal-head">
          <h3 id="updateModalTitle">
            {updateInfo.hasUpdate
              ? `发现新版本 v${updateInfo.latestVersion}`
              : `当前已是最新版本 v${updateInfo.currentVersion}`}
          </h3>
          <button type="button" className="icon-btn" onClick={() => setOpen(false)} aria-label="关闭">
            <X size={16} />
          </button>
        </div>

        <div className="modal-body update-modal-body">
          <div className="update-version-row">
            <span className="update-version-badge">当前 v{updateInfo.currentVersion}</span>
            <span className="muted">→</span>
            <span className={`update-version-badge ${updateInfo.hasUpdate ? "is-new" : ""}`}>
              最新 v{updateInfo.latestVersion}
            </span>
            {dateLabel ? <span className="muted small">发布于 {dateLabel}</span> : null}
            {sizeLabel ? <span className="muted small">· {sizeLabel}</span> : null}
          </div>

          {updateInfo.title && updateInfo.title !== updateInfo.tagName ? (
            <p className="update-release-title">{updateInfo.title}</p>
          ) : null}

          <div className="update-notes markdown">
            <Markdown text={updateInfo.notes || "暂无更新说明。"} onSeek={noopSeek} />
          </div>

          {isDownloading && (
            <div className="update-progress-box">
              <div className="update-progress-meta">
                <span className="row-tight">
                  <Loader2 size={13} className="spin" />
                  <span>{updateDownload.stage || "正在下载安装包..."}</span>
                </span>
                <span className="muted small">
                  {recLabel && totLabel
                    ? `${recLabel} / ${totLabel}${pctNum != null ? ` (${pctNum}%)` : ""}`
                    : recLabel
                      ? recLabel
                      : pctNum != null
                        ? `${pctNum}%`
                        : ""}
                </span>
              </div>
              <div className="bar">
                <div style={{ width: `${Math.max(4, pctNum ?? 8)}%` }} />
              </div>
            </div>
          )}

          {isReady && (
            <div className="update-ready-box">
              <ShieldCheck size={15} />
              <span>
                已下载并完成 SHA-256 校验（<code>{updateDownload.fileName}</code>），{isMac ? "点击打开磁盘镜像后拖入「应用程序」覆盖即可。" : "点击安装将启动安装向导并自动退出当前程序。"}
              </span>
            </div>
          )}

          {downloadErr && (
            <p className="error-text small" style={{ margin: 0 }}>
              {downloadErr}
            </p>
          )}

          {isMac && (
            <div className="update-mac-hint">
              <p className="update-mac-title">macOS 安装提示</p>
              <p className="muted small">
                开源版本暂未购买 Apple 开发者公证，若替换安装后首次启动提示“已损坏，无法打开 / 移到废纸篓”，在「终端」执行下方命令即可放行：
              </p>
              <div className="cmd-copy-row">
                <code className="cmd-copy-code">{MAC_QUARANTINE_CMD}</code>
                <button
                  type="button"
                  className="btn sm"
                  onClick={() => void copyTextSafe(MAC_QUARANTINE_CMD)}
                >
                  <Copy size={13} />
                  <span>复制</span>
                </button>
              </div>
            </div>
          )}

          <div className="modal-foot update-foot">
            <button
              type="button"
              className="btn ghost"
              onClick={() =>
                void checkUpdate(true).then((info) => {
                  if (!info) {
                    notify(useStore.getState().updateError || "检查更新失败，请检查本机网络或代理设置", false);
                  }
                })
              }
              disabled={checkingUpdate || isDownloading}
            >
              <RefreshCw size={14} className={checkingUpdate ? "spin" : undefined} />
              <span>{checkingUpdate ? "检查中..." : "重新检查"}</span>
            </button>
            <div className="row-actions">
              <a
                className="btn ghost"
                href={updateInfo.releaseUrl}
                target="_blank"
                rel="noopener noreferrer"
              >
                <ExternalLink size={14} />
                <span>Release 说明</span>
              </a>
              {updateInfo.hasUpdate ? (
                <>
                  {!isDownloading && !isReady && (
                    <a
                      className="btn ghost"
                      href={fallbackBrowserUrl}
                      target="_blank"
                      rel="noopener noreferrer"
                      title="若应用内下载受限，可改用浏览器打开"
                    >
                      <span>浏览器下载</span>
                    </a>
                  )}
                  {isDownloading ? (
                    <button type="button" className="btn" onClick={cancelUpdateDownload}>
                      <span>取消下载</span>
                    </button>
                  ) : isReady ? (
                    <button
                      type="button"
                      className="btn primary"
                      disabled={installingUpdate}
                      onClick={() => void installDownloadedUpdate()}
                    >
                      {installingUpdate ? <Loader2 size={14} className="spin" /> : <Download size={14} />}
                      <span>{isMac ? "打开安装包" : "立即安装并退出"}</span>
                    </button>
                  ) : (
                    <button type="button" className="btn primary" onClick={() => void startUpdateDownload()}>
                      <Download size={14} />
                      <span>{downloadErr ? "重试下载" : "应用内下载更新"}</span>
                    </button>
                  )}
                </>
              ) : (
                <span className="muted small row-tight">
                  <CheckCircle2 size={14} />
                  <span>无需升级</span>
                </span>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
