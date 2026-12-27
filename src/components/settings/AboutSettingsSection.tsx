import { Fragment, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  ArrowDownToLine,
  Check,
  Code2,
  ExternalLink,
  Globe,
  History,
  Loader2,
  MessageSquarePlus,
  Play,
  RefreshCw,
  X,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import changelogRaw from "../../../CHANGELOG.md?raw";
import { useStore } from "../../store";
import { BrandMark } from "../Illustrations";

const WEBSITE_URL = "https://poddesk.captainxq.me";
const REPO_URL = "https://github.com/zhangxq0606-ctrl/PodDesk";
const ISSUES_URL = "https://github.com/zhangxq0606-ctrl/PodDesk/issues";
const RELEASES_URL = "https://github.com/zhangxq0606-ctrl/PodDesk/releases";

type ChangeKind = "add" | "improve" | "fix";

interface ChangelogItem {
  kind: ChangeKind;
  badge: string;
  text: string;
}

interface ChangelogRelease {
  version: string;
  date: string;
  items: ChangelogItem[];
}

function classifyHeading(heading: string): { kind: ChangeKind; badge: string } {
  if (/修复|兜底|fix/i.test(heading)) return { kind: "fix", badge: "修复" };
  if (/优化|改进/i.test(heading) && !/新增/.test(heading)) return { kind: "improve", badge: "优化" };
  return { kind: "add", badge: "新增" };
}

function parseChangelog(raw: string): ChangelogRelease[] {
  const releases: ChangelogRelease[] = [];
  let current: ChangelogRelease | null = null;
  let headingKind: { kind: ChangeKind; badge: string } = { kind: "add", badge: "新增" };

  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    const relMatch = trimmed.match(/^##\s+\[([^\]]+)\]\s*-\s*(.+)$/);
    if (relMatch) {
      const cleanDate = relMatch[2].replace(/[（(][^）)]*[）)]/g, "").trim();
      current = { version: relMatch[1], date: cleanDate, items: [] };
      releases.push(current);
      headingKind = { kind: "add", badge: "新增" };
      continue;
    }
    if (!current) continue;
    const grpMatch = trimmed.match(/^###\s+(.+)$/);
    if (grpMatch) {
      headingKind = classifyHeading(grpMatch[1]);
      continue;
    }
    const itemMatch = trimmed.match(/^-\s+(.+)$/);
    if (itemMatch) {
      current.items.push({
        kind: headingKind.kind,
        badge: headingKind.badge,
        text: itemMatch[1],
      });
    }
  }
  return releases;
}

function renderChangelogInline(text: string): ReactNode[] {
  return text.split(/(\*\*[^*]+\*\*|`[^`]+`|\*[^*]+\*)/g).map((part, idx) => {
    if (part.startsWith("**") && part.endsWith("**") && part.length > 4) {
      return <strong key={idx}>{part.slice(2, -2)}</strong>;
    }
    if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
      return <code key={idx}>{part.slice(1, -1)}</code>;
    }
    if (part.startsWith("*") && part.endsWith("*") && part.length > 2) {
      return <em key={idx}>{part.slice(1, -1)}</em>;
    }
    return <Fragment key={idx}>{part}</Fragment>;
  });
}

function ChangelogModal({
  releases,
  currentVersion,
  onClose,
}: {
  releases: ChangelogRelease[];
  currentVersion: string;
  onClose: () => void;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  return (
    <div className="modal-back" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal changelog-modal" role="dialog" aria-modal="true" aria-label="更新日志">
        <div className="modal-head">
          <h3>更新日志</h3>
          <button type="button" className="icon-btn" onClick={onClose} aria-label="关闭">
            <X size={16} />
          </button>
        </div>

        <div className="modal-body changelog-body">
          {releases.map((rel, idx) => {
            const isCurrent = rel.version === currentVersion || (idx === 0 && !releases.some((r) => r.version === currentVersion));
            return (
              <article key={rel.version} className="cl-card">
                <header className="cl-card-head">
                  <div className="cl-ver-group">
                    <span className="cl-ver">v{rel.version}</span>
                    {isCurrent && <span className="cl-current-pill">当前</span>}
                  </div>
                  <span className="cl-date">{rel.date}</span>
                </header>
                <div className="cl-items">
                  {rel.items.map((item, i) => (
                    <div key={i} className="cl-item">
                      <span className={`cl-tag is-${item.kind}`}>{item.badge}</span>
                      <p className="cl-text">{renderChangelogInline(item.text)}</p>
                    </div>
                  ))}
                </div>
              </article>
            );
          })}
        </div>

        <div className="changelog-foot">
          <a className="btn sm ghost" href={RELEASES_URL} target="_blank" rel="noreferrer">
            <ExternalLink size={13} />
            <span>在 GitHub 查看全部发布</span>
          </a>
          <button type="button" className="btn sm" onClick={onClose}>
            关闭
          </button>
        </div>
      </div>
    </div>
  );
}

export function AboutSettingsSection() {
  const { health, updateInfo, checkingUpdate, checkUpdate, setUpdateModalOpen, notify } = useStore(
    useShallow((s) => ({
      health: s.health,
      updateInfo: s.updateInfo,
      checkingUpdate: s.checkingUpdate,
      checkUpdate: s.checkUpdate,
      setUpdateModalOpen: s.setUpdateModalOpen,
      notify: s.notify,
    })),
  );

  const [changelogOpen, setChangelogOpen] = useState(false);
  const [copiedVer, setCopiedVer] = useState(false);
  const copyTimerRef = useRef<number | undefined>(undefined);
  const releases = useMemo(() => parseChangelog(changelogRaw), []);
  const version = health?.version ?? "0.4.0";

  useEffect(() => () => window.clearTimeout(copyTimerRef.current), []);

  const handleCopyVersion = async () => {
    try {
      await navigator.clipboard.writeText(`PodDesk v${version}`);
      setCopiedVer(true);
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedVer(false), 1500);
    } catch {
      notify(`当前版本：PodDesk v${version}`);
    }
  };

  const handleCheckUpdate = async () => {
    if (updateInfo?.hasUpdate) {
      setUpdateModalOpen(true);
      return;
    }
    if (checkingUpdate) return;
    const info = await checkUpdate(true);
    if (!info) {
      notify(useStore.getState().updateError || "检查更新失败，请检查本机网络或代理设置", false);
      return;
    }
    if (info.hasUpdate) {
      setUpdateModalOpen(true);
    } else {
      notify(`当前已是最新版本（v${info.currentVersion}）`);
    }
  };

  return (
    <div className="settings-pane about-pane">
      <section className="about-hero">
        <div className="about-brand">
          <div className="about-mark">
            <BrandMark />
          </div>
          <div className="about-identity">
            <div className="about-name-row">
              <h2>PodDesk</h2>
              <button
                type="button"
                className={`about-ver ${copiedVer ? "is-copied" : ""}`}
                onClick={() => void handleCopyVersion()}
                title="点击复制版本号"
                aria-label={`当前版本 v${version}，点击复制`}
              >
                {copiedVer ? (
                  <>
                    <Check size={11} />
                    <span>已复制</span>
                  </>
                ) : (
                  <span>v{version}</span>
                )}
              </button>
            </div>
            <p className="about-tagline">优雅、高效的长内容工作台</p>
          </div>
        </div>

        <div className="about-actions">
          <button
            type="button"
            className={`btn primary about-primary-btn ${updateInfo?.hasUpdate ? "has-update" : ""}`}
            onClick={() => void handleCheckUpdate()}
            disabled={checkingUpdate}
          >
            {checkingUpdate ? (
              <Loader2 size={13} className="spin" />
            ) : updateInfo?.hasUpdate ? (
              <ArrowDownToLine size={13} />
            ) : (
              <RefreshCw size={13} />
            )}
            <span>
              {checkingUpdate
                ? "检查中..."
                : updateInfo?.hasUpdate
                  ? `查看新版 v${updateInfo.latestVersion}`
                  : "检查更新"}
            </span>
          </button>

          <button type="button" className="btn about-sec-btn" onClick={() => setChangelogOpen(true)}>
            <History size={13} />
            <span>更新日志</span>
          </button>

          <button
            type="button"
            className="btn about-sec-btn"
            onClick={() => window.dispatchEvent(new CustomEvent("poddesk:replay-splash"))}
          >
            <Play size={13} />
            <span>重看开屏</span>
          </button>
        </div>
      </section>

      <section className="s-group">
        <div className="s-group-head">
          <span className="s-group-title">项目与支持</span>
        </div>
        <div className="s-card">
          <a className="s-row s-link-row" href={WEBSITE_URL} target="_blank" rel="noreferrer">
            <span className="s-link-icon">
              <Globe size={16} />
            </span>
            <div className="s-row-meta">
              <span className="s-row-label">官方网站</span>
              <span className="s-row-desc">poddesk.captainxq.me</span>
            </div>
            <ExternalLink size={14} className="s-link-arrow" />
          </a>

          <a className="s-row s-link-row" href={REPO_URL} target="_blank" rel="noreferrer">
            <span className="s-link-icon">
              <Code2 size={16} />
            </span>
            <div className="s-row-meta">
              <span className="s-row-label">开源仓库</span>
              <span className="s-row-desc">github.com/zhangxq0606-ctrl/PodDesk</span>
            </div>
            <ExternalLink size={14} className="s-link-arrow" />
          </a>

          <a className="s-row s-link-row" href={ISSUES_URL} target="_blank" rel="noreferrer">
            <span className="s-link-icon">
              <MessageSquarePlus size={16} />
            </span>
            <div className="s-row-meta">
              <span className="s-row-label">反馈问题</span>
              <span className="s-row-desc">在 GitHub Issues 提交报错或功能建议</span>
            </div>
            <ExternalLink size={14} className="s-link-arrow" />
          </a>
        </div>
      </section>

      <footer className="about-foot">
        <span>AGPL-3.0-only 开源许可</span>
        <span className="about-sig">
          <em>by</em>比特海盗
        </span>
      </footer>

      {changelogOpen && (
        <ChangelogModal releases={releases} currentVersion={version} onClose={() => setChangelogOpen(false)} />
      )}
    </div>
  );
}
