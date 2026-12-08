(function () {
  try {
    var raw = JSON.parse(localStorage.getItem("podcast-desk-prefs") || "{}");
    var t = raw && (raw.theme === "dark" || raw.theme === "light" || raw.theme === "system") ? raw.theme : "light";
    var mode = t === "system" ? (window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light") : t;
    var lightIds = ["stone-proof", "linen-folio", "silver-console", "warm-paper"];
    var darkIds = ["graphite-desk", "darkroom-carbon", "studio-slate", "warm-charcoal"];
    var lightLegacy = {
      "pure-morning": "silver-console",
      "bamboo-mist": "linen-folio",
      "apricot-study": "warm-paper",
    };
    var darkLegacy = {
      "deep-slate": "studio-slate",
      "obsidian-cinema": "graphite-desk",
      "pine-ink": "darkroom-carbon",
    };
    var rawLight = raw && raw.lightTheme;
    var rawDark = raw && raw.darkTheme;
    var pal =
      mode === "dark"
        ? darkIds.indexOf(rawDark) >= 0
          ? rawDark
          : darkLegacy[rawDark] || "graphite-desk"
        : lightIds.indexOf(rawLight) >= 0
          ? rawLight
          : lightLegacy[rawLight] || "stone-proof";
    var paletteBg = {
      "stone-proof": "#eef0f4",
      "linen-folio": "#f0eee8",
      "silver-console": "#eceff5",
      "warm-paper": "#f3efe7",
      "graphite-desk": "#12151a",
      "darkroom-carbon": "#0c0d0f",
      "studio-slate": "#181a1e",
      "warm-charcoal": "#131312",
    };
    var el = document.documentElement;
    el.setAttribute("data-theme", mode);
    el.setAttribute("data-palette", pal);
    el.style.backgroundColor = paletteBg[pal] || (mode === "dark" ? "#12151a" : "#eef0f4");
    el.style.colorScheme = mode;
  } catch (e) {}
})();
