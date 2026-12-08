---
lifecycle: normal-development
foundation: complete
active_goal: null
work_status: active
last_verified: 2026-12-08
---

# 当前里程碑

`v0.4.2` 已完成安全闭环（跳转前 SSRF 守卫、跨站写请求拦截与真实 CSP 下发）与国内无代理下载/更新加速（镜像优先、并发校验清单比对及单镜像坏包自动回退），本地全检通过并准备推送打标签发布；对外变更见 [CHANGELOG.md](../CHANGELOG.md)。

# 已验证能力

- **`v0.2.4` 发布与双端真机验收（`2026-11-26`）**：GitHub Release `.exe`/`.dmg` 安装启动、官网直链、限流回退、音量曲线、`0.5×–3×` 倍速、视频 `F` 全屏、桌面代理与登录窗防死锁及前后端单测均已真机验证通过。
- **macOS Apple Silicon 真机验证（`M1 / macOS 15.8`）**：`.dmg` 放行、Metal 离线转写（`Qwen3-ASR 0.6B` / `SenseVoice-Small`）、托盘、单实例、系统代理透传、`yt-dlp` 与 `Codex` SSE 问答实测通过。
- **离线 ASR 与本地后端核心链路**：Windows `RTX 5070 Ti`（Vulkan）与 CPU 回退、YouTube/RSS/小宇宙/B站流代理/本地媒体 `Range 206` 导入与跨重启持久化均已通过接口与浏览器回归。

# 当前阻塞

- 无。

# 待验证事项

- B站桌面端内置小窗扫码登录后实拉官方/AI 字幕、高画质流切换，以及 Mac 端实机播放拖拽与代理规则联调；
- 在线音视频直链、`b23.tv` 手机分享短链及多P分集前端实机点击复核；
- 窄屏（`720×560`）、无字幕 `NoTranscriptCard` 及 macOS 托盘右键菜单实机点击复核；
- 超 12 集播单翻页（如 Dwarkesh）与直链中途取消边界复核；
- `Qwen3-ASR 1.7B` 长音频（>30 分钟）切句密度，以及付费云端 ASR 与其他本机 CLI Agent 端到端实测；
- `v0.4.0` 新增单集收藏、收听统计、6 分类设置及 YouTube 限流登录兜底的图形界面实机验收。

# 已知技术债

- [package-lock.json](../package-lock.json) 内保留 `registry.npmmirror.com` 解析地址以适配国内无代理环境（GitHub Actions 三路实测直连通过；若遇限流再切换官方源重生成）。
- [db.rs](../server/src/db.rs) 中预留给二期展示的 `show_notes`、`set_audio_url` 暂标 `#[allow(dead_code)]`。
- 长播客批量翻译仍绑定浏览器页签生命周期，留作二期按需下沉 Rust 后台队列。

# 下一步

在「AI 知识沉淀与 Markdown / Obsidian 导出」与「轻量本地 MCP Server」之间确定优先级并出方案；下次发版前继续统一用 `npm run version:sync` 升版并同步 [CHANGELOG.md](../CHANGELOG.md)。

# 最近完成

- **2026-12-08（`v0.4.2`：安全闭环与国内无代理提速）**：补齐 ASR/字幕/Feed 跳转前 SSRF 检查、跨站 `Origin`/`Sec-Fetch-Site` 拦截、页面真实 CSP 下发、代理账密脱敏与 B站换号缓存失效；无代理更新检查与多通道校验并发化，模型/引擎校验失败自动顺延下一镜像。本地前端单测/构建、`cargo test`（98 passed）与桌面单测（2 passed）全过，待真机无代理实测。
- **2026-12-04（工程护栏自动化与文档去重）**：Vitest 新增前端红线守卫（禁用 `window.confirm/alert/prompt`、锁定 `--font-serif` 与 `src/dev/` 懒加载隔离），`npm run build` 自动执行 `LAB_HITS=0` 产物校验；更新 `PROJECT.md` / `ARCHITECTURE.md` / `OPERATIONS.md` / `DESIGN_SYSTEM.md` 消除过时状态并修补死链。
- **2026-12-02（单集收藏、收听统计与工作区化设置）**：前后端打通收藏与墙钟收听心跳统计（`StatsView`），设置页重排为工作区 6 分类（支持双语上下顺序与内嵌卡片更新日志），`typecheck`/Vitest（12 文件 47 用例）/Vite/`cargo test`（85 passed）通过，待图形界面实机验收。
- **2026-12-02（YouTube 字幕限流透传兜底与单语标题）**：YouTube 抓轨透传 429/401/403 并接入登录态/`cookies.txt` 自动重试与快捷修复入口；外文单集标题收口为「仅中文/仅原文」。本地 Vitest/Vite/`cargo test` 全过，待桌面实机复核。
- **2026-11-30（`v0.3.2`：应用内更新、多级兜底与声场开屏防白屏）**：落地应用内 SSE 断点下载 + `SHA256SUMS.txt` 校验更新流、Windows NSIS 防占锁钩子、远端音频双通道回退、`BootSplash` 声场开屏与先加载后显窗；本地全检通过，待实机安装体感验收。
- **2026-11-30（`v0.3.1`：播放器全屏热区、批量清理与 YouTube 直链回退）**：修复非全屏浮层遮挡并实现全屏播控自动隐藏、单事务批量删除及 `yt-dlp` 多客户端回退；本地全检通过，待预览验收。
- **2026-11-26（`v0.3.0`：B站单集扫码取稿、直链与 Spotify 查源）**：合入 `feat/bilibili` 并完成三端 CI 打包发布 Pre-release（`.exe` 6.29 MB / `.dmg` 8.5 MB），实测 B站 `206` 流代理与 Spotify 反查 RSS 正常。
- **2026-11-26（`v0.2.4` 发布验收与桌面稳定性升级）**：双端安装包真机验收通过；补齐桌面 WebView 统一代理与防死锁、`releases.atom` 限流回退、人耳音量曲线、`F` 键视频真全屏与音频字幕微调。
- **2026-11-25（AI 链路调优、开源门面收口与跨平台 CI）**：剥离谷歌免费翻译并完成 CLI Agent 只读无工具隔离与 SSE 断连收敛；补齐 `README.md`、`CHANGELOG.md`、三路 GitHub Actions 与 `sync-version.mjs`。
- **2026-11-23（模块化拆分、8 套主题与三档离线 ASR）**：完成前后端模块化拆分、OKLCH 对比度门禁、CrispASR 三档模型自动回退与 Tauri v2 桌面壳打包。
