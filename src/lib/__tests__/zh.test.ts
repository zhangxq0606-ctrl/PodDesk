import { describe, expect, it } from "vitest";
import { resolveTitleDisplayMode } from "../../store";
import { isMostlyChineseText, isPureTransliteration, resolveEpisodeTitleDisplay, shouldTranslateTitle } from "../zh";

describe("foreign title translation filters", () => {
  it("recognizes Chinese titles and skips translating them", () => {
    expect(isMostlyChineseText("这一期聊聊独立开发者的长期主义")).toBe(true);
    expect(shouldTranslateTitle("这一期聊聊独立开发者的长期主义")).toBe(false);
    expect(shouldTranslateTitle("AI 时代如何重构生产力")).toBe(false); // already mostly Chinese
    expect(shouldTranslateTitle("This One AI Prompt Will Organise Your Entire Life")).toBe(true);
    expect(shouldTranslateTitle("458: Scaling Laws & Systems")).toBe(true);
    expect(shouldTranslateTitle("   ")).toBe(false);
    expect(shouldTranslateTitle("123")).toBe(false);
  });

  it("suppresses pure person-name transliterations for show names", () => {
    expect(isPureTransliteration("阿里·阿布达尔")).toBe(true);
    expect(isPureTransliteration("莱克斯 · 弗里德曼")).toBe(true);
    expect(isPureTransliteration("独立开发者电台")).toBe(false);
    expect(isPureTransliteration("Lex Fridman 播客精选")).toBe(false);
  });

  it("displays episode titles in a single language for zh-only and orig-only modes", () => {
    const orig = "Scaling Laws in Practice";
    const zh = "实践中的缩放定律";
    expect(resolveEpisodeTitleDisplay(orig, zh, "zh-only")).toEqual({ primary: zh });
    expect(resolveEpisodeTitleDisplay(orig, zh, "orig-only")).toEqual({ primary: orig });
    expect(resolveEpisodeTitleDisplay(orig, undefined, "zh-only")).toEqual({ primary: orig });
    expect(resolveTitleDisplayMode({ titleDisplayMode: "zh-first" })).toBe("zh-only");
    expect(resolveTitleDisplayMode({ titleDisplayMode: "orig-first" })).toBe("orig-only");
    expect(resolveTitleDisplayMode({ autoTranslateTitles: false })).toBe("orig-only");
    expect(resolveTitleDisplayMode({})).toBe("zh-only");
  });
});
