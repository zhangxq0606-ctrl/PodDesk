import { useCallback, useEffect, useRef, useState } from "react";
import { Activity, Check, ChevronDown, Copy, Loader2, LogIn, LogOut, Trash2, Upload, XCircle } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { api, type NetCheckItem, type NetworkReport } from "../../lib/api";
import { useStore } from "../../store";

const NET_CHECK_LABELS: Record<NetCheckItem["id"], string> = {
  proxy: "当前代理",
  youtube: "YouTube 主站",
  video: "YouTube 视频流节点",
  ytdlpSource: "yt-dlp 下载源",
  ytdlp: "本地 yt-dlp 组件",
};

function webviewProxyLabel(status: string): string {
  switch (status) {
    case "app":
      return "桌面播放器已启用应用内代理";
    case "system":
      return "桌面播放器跟随系统代理";
    case "restart":
      return "应用内代理已修改，需重启 PodDesk 后播放器生效";
    case "unsupported-os":
      return "当前系统版本不支持注入桌面代理，播放器将继续走系统代理";
    case "unsupported-proxy":
      return "当前代理格式不被桌面 WebView 支持（仅支持带端口的 http/socks5），播放器走系统代理";
    case "browser":
      return "浏览器工作台直接跟随系统/浏览器代理";
    default:
      return status;
  }
}

export function NetworkSettingsSection() {
  const { health, hasCookies, saveCookies, bootstrap, networkDiagSeq, notify } = useStore(
    useShallow((s) => ({
      health: s.health,
      hasCookies: s.hasCookies,
      saveCookies: s.saveCookies,
      bootstrap: s.bootstrap,
      networkDiagSeq: s.networkDiagSeq,
      notify: s.notify,
    })),
  );

  const hasRedactedProxyAuth = (health?.configuredProxy ?? "").includes("***@");
  const [proxyInput, setProxyInput] = useState(hasRedactedProxyAuth ? "" : (health?.configuredProxy ?? ""));
  const [proxyMsg, setProxyMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [mirrorInput, setMirrorInput] = useState(health?.githubMirror ?? "");
  const [mirrorMsg, setMirrorMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [cookiesInput, setCookiesInput] = useState("");
  const [cookieMsg, setCookieMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [cookieOpen, setCookieOpen] = useState(false);
  const [ytSignedIn, setYtSignedIn] = useState(false);
  const [ytLoading, setYtLoading] = useState(false);
  const [ytMsg, setYtMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [biliSignedIn, setBiliSignedIn] = useState(false);
  const [biliLoading, setBiliLoading] = useState(false);
  const [biliMsg, setBiliMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [diagRunning, setDiagRunning] = useState(false);
  const [diagReport, setDiagReport] = useState<NetworkReport | null>(null);
  const [diagErr, setDiagErr] = useState<string | null>(null);
  const [diagCopied, setDiagCopied] = useState(false);
  const lastSeqRef = useRef(0);
  const fileRef = useRef<HTMLInputElement>(null);

  const ytSupported = !!health?.ytLoginSupported;
  const biliSupported = !!health?.biliLoginSupported;

  const refreshYtAuth = useCallback(async () => {
    if (!ytSupported) return;
    try {
      const res = await api.getYouTubeAuth();
      setYtSignedIn(res.signedIn);
    } catch {
      /* ignore */
    }
  }, [ytSupported]);

  const refreshBiliAuth = useCallback(async () => {
    if (!biliSupported) return;
    try {
      const res = await api.getBilibiliAuth();
      setBiliSignedIn(res.signedIn);
    } catch {
      /* ignore */
    }
  }, [biliSupported]);

  useEffect(() => {
    const cfg = health?.configuredProxy ?? "";
    setProxyInput(cfg.includes("***@") ? "" : cfg);
    setMirrorInput(health?.githubMirror ?? "");
  }, [health?.configuredProxy, health?.githubMirror]);

  useEffect(() => {
    void refreshYtAuth();
    const onChanged = () => void refreshYtAuth();
    window.addEventListener("poddesk:yt-login-changed", onChanged);
    return () => window.removeEventListener("poddesk:yt-login-changed", onChanged);
  }, [refreshYtAuth]);

  useEffect(() => {
    void refreshBiliAuth();
    const onChanged = () => void refreshBiliAuth();
    window.addEventListener("poddesk:bili-login-changed", onChanged);
    return () => window.removeEventListener("poddesk:bili-login-changed", onChanged);
  }, [refreshBiliAuth]);

  const runDiagnostics = useCallback(async () => {
    setDiagRunning(true);
    setDiagErr(null);
    setDiagCopied(false);
    try {
      const res = await api.networkCheck();
      setDiagReport(res);
    } catch (err) {
      setDiagErr(err instanceof Error ? err.message : "网络诊断执行失败");
    } finally {
      setDiagRunning(false);
    }
  }, []);

  useEffect(() => {
    if (networkDiagSeq > lastSeqRef.current) {
      lastSeqRef.current = networkDiagSeq;
      void runDiagnostics();
    }
  }, [networkDiagSeq, runDiagnostics]);

  const copyDiagReport = async () => {
    if (!diagReport) return;
    const lines = [
      `PodDesk v${health?.version ?? "0.4.0"} 网络诊断报告`,
      `播放器代理状态: ${webviewProxyLabel(diagReport.webviewProxy)}`,
      `GitHub 镜像: ${diagReport.githubMirror || "自动（直连优先，失败后回退）"}`,
      ...diagReport.checks.map((c) => {
        const name = NET_CHECK_LABELS[c.id] ?? c.id;
        const ms = typeof c.ms === "number" ? ` (${c.ms} ms)` : "";
        return `- ${name}: ${c.ok ? "正常" : "异常"}${ms}${c.detail ? ` · ${c.detail}` : ""}`;
      }),
    ];
    try {
      await navigator.clipboard.writeText(lines.join("\n"));
      setDiagCopied(true);
      notify("已复制脱敏诊断报告");
    } catch {
      notify("复制诊断报告失败", false);
    }
  };

  const handleSaveProxy = async (e: React.FormEvent) => {
    e.preventDefault();
    setProxyMsg(null);
    try {
      const res = await api.saveSettings({ proxy: proxyInput.trim() });
      setProxyMsg({
        ok: true,
        text: res.effectiveProxy ? `已保存，生效代理：${res.effectiveProxy}` : "已保存为直连或跟随系统",
      });
      await bootstrap();
    } catch (err) {
      setProxyMsg({ ok: false, text: err instanceof Error ? err.message : "保存失败" });
    }
  };

  const handleSaveMirror = async (e: React.FormEvent) => {
    e.preventDefault();
    setMirrorMsg(null);
    try {
      const res = await api.saveSettings({ githubMirror: mirrorInput.trim() });
      setMirrorMsg({
        ok: true,
        text: res.githubMirror ? `已保存自定义镜像：${res.githubMirror}` : "已恢复自动回退内置镜像",
      });
      await bootstrap();
    } catch (err) {
      setMirrorMsg({ ok: false, text: err instanceof Error ? err.message : "保存镜像失败" });
    }
  };

  const handleYtLogin = async () => {
    setYtLoading(true);
    setYtMsg(null);
    try {
      await api.openYouTubeLogin();
      setYtMsg({ ok: true, text: "已弹出 YouTube 登录窗口，完成登录后将自动同步" });
    } catch (err) {
      setYtMsg({ ok: false, text: err instanceof Error ? err.message : "打开登录窗口失败" });
    } finally {
      setYtLoading(false);
    }
  };

  const handleYtLogout = async () => {
    setYtLoading(true);
    setYtMsg(null);
    try {
      await api.logoutYouTube();
      setYtSignedIn(false);
      setYtMsg({ ok: true, text: "已退出 YouTube 账号" });
    } catch (err) {
      setYtMsg({ ok: false, text: err instanceof Error ? err.message : "退出登录失败" });
    } finally {
      setYtLoading(false);
    }
  };

  const handleBiliLogin = async () => {
    setBiliLoading(true);
    setBiliMsg(null);
    try {
      await api.openBilibiliLogin();
      setBiliMsg({ ok: true, text: "已弹出 B站登录窗口，扫码登录后将自动同步" });
    } catch (err) {
      setBiliMsg({ ok: false, text: err instanceof Error ? err.message : "打开 B站登录窗口失败" });
    } finally {
      setBiliLoading(false);
    }
  };

  const handleBiliLogout = async () => {
    setBiliLoading(true);
    setBiliMsg(null);
    try {
      await api.logoutBilibili();
      setBiliSignedIn(false);
      setBiliMsg({ ok: true, text: "已退出 B站账号" });
    } catch (err) {
      setBiliMsg({ ok: false, text: err instanceof Error ? err.message : "退出登录失败" });
    } finally {
      setBiliLoading(false);
    }
  };

  const handleCookieFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    try {
      const text = await file.text();
      const saved = await saveCookies(text);
      setCookiesInput("");
      setCookieMsg({ ok: true, text: saved ? `已导入 ${file.name}` : "文件为空，已清除本地 Cookie" });
    } catch (err) {
      setCookieMsg({ ok: false, text: err instanceof Error ? err.message : "导入失败" });
    }
  };

  const renderCookieContent = () => (
    <>
      <p className="s-row-desc">
        支持导入 Netscape 格式 <code>cookies.txt</code>，仅保存在本机数据目录，绝不回显明文。
      </p>

      <details className="cookie-guide">
        <summary>如何从浏览器导出 cookies.txt</summary>
        <ol className="cookie-guide-steps">
          <li>
            在 Chrome / Edge 安装扩展 <code>Get cookies.txt LOCALLY</code>。
          </li>
          <li>
            打开 <code>youtube.com</code> 或 <code>bilibili.com</code> 并登录账号。
          </li>
          <li>
            点击扩展选择 <strong>Export</strong> 下载 <code>cookies.txt</code>，再导入或粘贴保存即可。
          </li>
        </ol>
      </details>

      <input ref={fileRef} type="file" accept=".txt,text/plain" hidden onChange={(e) => void handleCookieFile(e)} />

      <textarea
        className="import-textarea"
        rows={3}
        value={cookiesInput}
        onChange={(e) => setCookiesInput(e.target.value)}
        placeholder="# Netscape HTTP Cookie File ..."
      />
      <div className="row-end">
        <button type="button" className="btn sm" onClick={() => fileRef.current?.click()}>
          <Upload size={13} /> 导入文件
        </button>
        {hasCookies && (
          <button
            type="button"
            className="btn sm"
            onClick={() =>
              void saveCookies("").then(() => {
                setCookiesInput("");
                setCookieMsg({ ok: true, text: "已清除本地 Cookie" });
              })
            }
          >
            <Trash2 size={13} /> 清除
          </button>
        )}
        <button
          type="button"
          className="btn sm primary"
          disabled={!cookiesInput.trim()}
          onClick={() =>
            void saveCookies(cookiesInput).then((saved) => {
              setCookiesInput("");
              setCookieMsg({ ok: true, text: saved ? "Cookie 已保存" : "已清除 Cookie" });
            })
          }
        >
          保存
        </button>
      </div>
      {cookieMsg && <p className={cookieMsg.ok ? "ok-text small" : "error-text small"}>{cookieMsg.text}</p>}
    </>
  );

  return (
    <div className="settings-pane">
      <section className="s-group">
        <div className="s-group-head">
          <span className="s-group-title">网络与代理</span>
        </div>
        <div className="s-card">
          <div className="s-row-col">
            <div className="s-row-inline">
              <div className="s-row-meta">
                <span className="s-row-label">本机代理</span>
                <span className="s-row-desc">
                  当前生效：{health?.effectiveProxy ? <code>{health.effectiveProxy}</code> : "跟随系统 / 直连"}
                </span>
              </div>
              <form className="s-inline-form" onSubmit={handleSaveProxy}>
                <input
                  value={proxyInput}
                  onChange={(e) => setProxyInput(e.target.value)}
                  placeholder={hasRedactedProxyAuth ? "已保存带鉴权代理（重填以覆盖）" : "留空即用系统代理"}
                  spellCheck={false}
                />
                {hasRedactedProxyAuth && (
                  <button
                    type="button"
                    className="btn sm ghost"
                    onClick={() => {
                      void api.saveSettings({ proxy: "" }).then(async () => {
                        setProxyInput("");
                        setProxyMsg({ ok: true, text: "已清除已保存代理，改为跟随系统 / 直连" });
                        await bootstrap();
                      });
                    }}
                  >
                    清除
                  </button>
                )}
                <button type="submit" className="btn sm">
                  保存
                </button>
              </form>
            </div>
            {proxyMsg && <p className={proxyMsg.ok ? "ok-text small" : "error-text small"}>{proxyMsg.text}</p>}
          </div>

          <div className="s-row-col">
            <div className="s-row-inline">
              <div className="s-row-meta">
                <span className="s-row-label">GitHub 镜像</span>
                <span className="s-row-desc">
                  {health?.githubMirror ? <code>{health.githubMirror}</code> : "默认直连失败自动回退镜像"}
                </span>
              </div>
              <form className="s-inline-form" onSubmit={handleSaveMirror}>
                <input
                  value={mirrorInput}
                  onChange={(e) => setMirrorInput(e.target.value)}
                  placeholder="留空自动回退"
                  spellCheck={false}
                />
                <button type="submit" className="btn sm">
                  保存
                </button>
              </form>
            </div>
            {mirrorMsg && <p className={mirrorMsg.ok ? "ok-text small" : "error-text small"}>{mirrorMsg.text}</p>}
          </div>

          <div className="s-row">
            <div className="row-actions">
              <button type="button" className="btn sm" onClick={() => void runDiagnostics()} disabled={diagRunning}>
                {diagRunning ? <Loader2 size={13} className="spin" /> : <Activity size={13} />}
                <span>{diagRunning ? "诊断中..." : "网络诊断"}</span>
              </button>
              {diagReport && (
                <button type="button" className="btn sm ghost" onClick={() => void copyDiagReport()}>
                  {diagCopied ? <Check size={13} /> : <Copy size={13} />}
                  <span>{diagCopied ? "已复制" : "复制报告"}</span>
                </button>
              )}
            </div>
            <span className="s-row-desc">视频或字幕加载不出来时，一键排查哪里不通</span>
          </div>

          {diagErr && (
            <div className="s-row">
              <p className="error-text small">{diagErr}</p>
            </div>
          )}

          {diagReport && (
            <div className="netcheck-list">
              <div className="netcheck-row">
                <span className="netcheck-name">播放器代理</span>
                <span className="netcheck-detail">{webviewProxyLabel(diagReport.webviewProxy)}</span>
              </div>
              {diagReport.checks.map((item) => (
                <div key={item.id} className="netcheck-row">
                  <span className={`netcheck-badge ${item.ok ? "ok" : "bad"}`}>
                    {item.ok ? <Check size={12} /> : <XCircle size={12} />}
                  </span>
                  <span className="netcheck-name">{NET_CHECK_LABELS[item.id] ?? item.id}</span>
                  <span className="netcheck-detail">
                    {item.detail || (item.ok ? "连接正常" : "不可达")}
                    {typeof item.ms === "number" ? ` · ${item.ms} ms` : ""}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
      </section>

      <section className="s-group">
        <div className="s-group-head">
          <span className="s-group-title">账号与验证</span>
        </div>
        <div className="s-card">
          {!ytSupported && !biliSupported && (
            <div className="s-row">
              <div className="s-row-meta">
                <span className="s-row-label">YouTube 与 B站应用内登录</span>
                <span className="s-row-desc">仅桌面客户端支持弹窗扫码登录，当前浏览器模式可使用下方 cookies.txt 导入</span>
              </div>
            </div>
          )}

          {ytSupported && (
            <div className="s-row-col">
              <div className="s-row-inline">
                <div className="s-row-meta">
                  <span className="s-row-label">YouTube 账号</span>
                  <span className="s-row-desc">
                    {ytSignedIn ? "已登录 · 遇限流或验证时自动使用" : "未登录 · 遇人机校验或字幕限流时按需登录"}
                  </span>
                </div>
                <div className="row-actions">
                  <button type="button" className="btn sm" onClick={() => void handleYtLogin()} disabled={ytLoading}>
                    <LogIn size={13} /> {ytSignedIn ? "切换账号" : "登录 YouTube"}
                  </button>
                  {ytSignedIn && (
                    <button type="button" className="btn sm ghost" onClick={() => void handleYtLogout()} disabled={ytLoading}>
                      <LogOut size={13} /> 退出
                    </button>
                  )}
                </div>
              </div>
              {ytMsg && <p className={ytMsg.ok ? "ok-text small" : "error-text small"}>{ytMsg.text}</p>}
            </div>
          )}

          {biliSupported && (
            <div className="s-row-col">
              <div className="s-row-inline">
                <div className="s-row-meta">
                  <span className="s-row-label">B站账号</span>
                  <span className="s-row-desc">
                    {biliSignedIn ? "已登录 · 可直拉官方与 AI 字幕及高画质" : "未登录 · 扫码登录后可直拉官方与 AI 字幕"}
                  </span>
                </div>
                <div className="row-actions">
                  <button type="button" className="btn sm" onClick={() => void handleBiliLogin()} disabled={biliLoading}>
                    <LogIn size={13} /> {biliSignedIn ? "切换账号" : "扫码登录"}
                  </button>
                  {biliSignedIn && (
                    <button type="button" className="btn sm ghost" onClick={() => void handleBiliLogout()} disabled={biliLoading}>
                      <LogOut size={13} /> 退出
                    </button>
                  )}
                </div>
              </div>
              {biliMsg && <p className={biliMsg.ok ? "ok-text small" : "error-text small"}>{biliMsg.text}</p>}
            </div>
          )}

          <div className="s-card-disclosure">
            <button
              type="button"
              className="s-disclosure-head"
              aria-expanded={cookieOpen}
              onClick={() => setCookieOpen((v) => !v)}
            >
              <div className="s-row-meta">
                <span className="s-row-label">手动导入 cookies.txt</span>
                <span className="s-row-desc">
                  {hasCookies
                    ? "已保存本地 Cookie"
                    : ytSupported
                      ? "不方便应用内登录时的兜底方式"
                      : "遇 YouTube 或 B站风控校验时按需导入"}
                </span>
              </div>
              <div className="s-disclosure-right">
                <span>{hasCookies ? "已保存" : "未配置"}</span>
                <ChevronDown size={14} className={cookieOpen ? "flip" : ""} />
              </div>
            </button>
            {cookieOpen && <div className="s-disclosure-body">{renderCookieContent()}</div>}
          </div>
        </div>
      </section>
    </div>
  );
}
