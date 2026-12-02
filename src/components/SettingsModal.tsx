import { useEffect, useRef } from "react";
import { Captions, Globe, Info, Mic, Palette, Sparkles, type LucideIcon } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { useStore, type SettingsSection } from "../store";
import { AboutSettingsSection } from "./settings/AboutSettingsSection";
import { AiSettingsSection } from "./settings/AiSettingsSection";
import { AppearanceSettingsSection } from "./settings/AppearanceSettingsSection";
import { AsrSettingsSection } from "./settings/AsrSettingsSection";
import { NetworkSettingsSection } from "./settings/NetworkSettingsSection";
import { SubtitleSettingsSection } from "./settings/SubtitleSettingsSection";

const PRIMARY_NAV: [SettingsSection, string, LucideIcon][] = [
  ["appearance", "外观", Palette],
  ["subtitle", "字幕与阅读", Captions],
  ["ai", "AI 模型", Sparkles],
  ["asr", "语音识别", Mic],
  ["network", "网络与账号", Globe],
];

export function SettingsModal() {
  const { section, updateInfo, openSettings, refreshAsrStatus } = useStore(
    useShallow((s) => ({
      section: s.settingsSection,
      updateInfo: s.updateInfo,
      openSettings: s.openSettings,
      refreshAsrStatus: s.refreshAsrStatus,
    })),
  );

  const pageRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    void refreshAsrStatus().catch(() => {});
  }, [refreshAsrStatus]);

  useEffect(() => {
    if (pageRef.current) {
      pageRef.current.scrollTop = 0;
    }
  }, [section]);

  return (
    <div className="page settings-view-page" ref={pageRef}>
      <div className="settings-container">
        <header className="settings-mast">
          <h1 className="home-title">设置</h1>
        </header>

        <div className="settings-shell">
          <aside className="settings-nav" aria-label="设置分类">
            <nav className="settings-nav-list">
              {PRIMARY_NAV.map(([k, label, Icon]) => (
                <button
                  key={k}
                  type="button"
                  className={section === k ? "on" : ""}
                  onClick={() => openSettings(k)}
                >
                  <Icon size={15} />
                  <span>{label}</span>
                </button>
              ))}
              <div className="settings-nav-sep" role="separator" />
              <button
                type="button"
                className={section === "about" ? "on" : ""}
                onClick={() => openSettings("about")}
              >
                <Info size={15} />
                <span>关于</span>
                {updateInfo?.hasUpdate && <span className="settings-update-dot" aria-label="发现新版本" />}
              </button>
            </nav>
          </aside>

          <div className="settings-body">
            {section === "appearance" && <AppearanceSettingsSection />}
            {section === "subtitle" && <SubtitleSettingsSection />}
            {section === "ai" && <AiSettingsSection />}
            {section === "asr" && <AsrSettingsSection />}
            {section === "network" && <NetworkSettingsSection />}
            {section === "about" && <AboutSettingsSection />}
          </div>
        </div>
      </div>
    </div>
  );
}
