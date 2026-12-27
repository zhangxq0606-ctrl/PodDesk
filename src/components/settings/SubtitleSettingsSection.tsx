import { useShallow } from "zustand/react/shallow";
import { useStore, type SubtitleOrder, type TitleDisplayMode } from "../../store";

const ORDER_MODES: [SubtitleOrder, string][] = [
  ["zh-first", "中文在上"],
  ["orig-first", "原文在上"],
];

const TITLE_MODES: [TitleDisplayMode, string][] = [
  ["zh-only", "仅中文"],
  ["orig-only", "仅原文"],
];

export function SubtitleSettingsSection() {
  const { prefs, savePrefs, autoRefreshStatus, refreshingAll, refreshAllShows } = useStore(
    useShallow((s) => ({
      prefs: s.prefs,
      savePrefs: s.savePrefs,
      autoRefreshStatus: s.autoRefreshStatus,
      refreshingAll: s.refreshingAll,
      refreshAllShows: s.refreshAllShows,
    })),
  );

  const origFirst = prefs.subtitleOrder === "orig-first";
  const zhLine = <p className="zh">最重要的是，学习的速度要比世界变化的速度更快。</p>;
  const origLine = (
    <p className="orig">The most important thing is to keep learning faster than the world changes.</p>
  );

  return (
    <div className="settings-pane">
      <section className="s-group">
        <div className="s-group-head">
          <span className="s-group-title">字幕与阅读</span>
        </div>
        <div className="s-card">
          <div className="reading-stage-preview">
            {origFirst ? (
              <>
                {origLine}
                {zhLine}
              </>
            ) : (
              <>
                {zhLine}
                {origLine}
              </>
            )}
          </div>

          <div className="s-row">
            <div className="s-row-meta">
              <span className="s-row-label">双语顺序</span>
              <span className="s-row-desc">作用于文字稿、音频提词与视频画内双语字幕</span>
            </div>
            <div className="seg-control" role="radiogroup" aria-label="双语顺序">
              {ORDER_MODES.map(([mode, label]) => (
                <button
                  key={mode}
                  type="button"
                  role="radio"
                  aria-checked={prefs.subtitleOrder === mode}
                  className={prefs.subtitleOrder === mode ? "on" : ""}
                  onClick={() => savePrefs({ subtitleOrder: mode })}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div className="s-row">
            <div className="s-row-meta">
              <span className="s-row-label">字幕字号</span>
              <span className="s-row-desc">实时作用于双语字幕流、音频提词与视频画内字幕</span>
            </div>
            <div className="seg-control" role="radiogroup" aria-label="字幕字号">
              {(
                [
                  ["s", "小"],
                  ["m", "标准"],
                  ["l", "大"],
                ] as const
              ).map(([k, label]) => (
                <button
                  key={k}
                  type="button"
                  role="radio"
                  aria-checked={prefs.subtitleSize === k}
                  className={prefs.subtitleSize === k ? "on" : ""}
                  onClick={() => savePrefs({ subtitleSize: k })}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div className="s-row">
            <div className="s-row-meta">
              <span className="s-row-label">外文单集标题显示</span>
              <span className="s-row-desc">播客与频道名称始终保持原名</span>
            </div>
            <div className="seg-control" role="radiogroup" aria-label="外文单集标题显示">
              {TITLE_MODES.map(([mode, label]) => (
                <button
                  key={mode}
                  type="button"
                  role="radio"
                  aria-checked={prefs.titleDisplayMode === mode}
                  className={prefs.titleDisplayMode === mode ? "on" : ""}
                  onClick={() => savePrefs({ titleDisplayMode: mode })}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
        </div>
      </section>

      <section className="s-group">
        <div className="s-group-head">
          <span className="s-group-title">订阅更新</span>
        </div>
        <div className="s-card">
          <div className="s-row">
            <div className="s-row-meta">
              <span className="s-row-label">打开时自动刷新订阅</span>
              <span className="s-row-desc">每次打开应用后自动检查一次新单集，平时不后台轮询；可随时手动刷新</span>
            </div>
            <div className="seg-control" role="radiogroup" aria-label="打开时自动刷新订阅">
              {(
                [
                  [true, "开启"],
                  [false, "关闭"],
                ] as [boolean, string][]
              ).map(([val, label]) => (
                <button
                  key={label}
                  type="button"
                  role="radio"
                  aria-checked={prefs.autoRefreshOnLaunch === val}
                  className={prefs.autoRefreshOnLaunch === val ? "on" : ""}
                  onClick={() => savePrefs({ autoRefreshOnLaunch: val })}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
          <div className="s-row">
            <div className="s-row-meta">
              <span className="s-row-label">上次刷新结果</span>
              <span className="s-row-desc">{autoRefreshStatus}</span>
            </div>
            <button
              type="button"
              className="btn sm"
              disabled={refreshingAll}
              onClick={() => void refreshAllShows()}
            >
              {refreshingAll ? "刷新中..." : "立即刷新全部"}
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
