# podcast-desk 架构

## 路线选择与证据

- **现行架构（已落地并完成双端桌面与浏览器实测）**：**Rust 本地 HTTP/SSE 后端（稳态执行层） + React/TypeScript 工作台（智能与高迭代层） + 可选 Tauri v2 薄桌面壳（`desktop/`，Windows/macOS 双端分发）**。
- **当初未采纳的备选方向**：浏览器扩展（缺乏纯音频播客与离线 ASR 载体）、全 Node.js 后端（受限于本机环境与重造 RSS/音频解码底座）、中心化 Web SaaS（2核2G 国内机无法直连且触发 AGPL 在线分发压力）。
- **关键沿用边界**：首版起先验证 HTTP/SSE 解耦与无 `CMake`/`LLVM` 原生编译后，再以薄桌面壳补齐双端安装包与内置 WebView 登录；核心前后端接口与 SQLite 结构保持独立可运行。

## 当前技术基线

> 当前已完成核心工作台、Tauri v2 双端桌面客户端、模块化重构（`server/src/routes/`、`src/styles/`、`src/components/{chat,player,settings}/`）、SQLite/虚拟滚动优化、8 套三轴解耦主题与自动化护栏，以及收藏/收听统计/工作区化设置升级；**未纳入首版的共享飞轮、深度知识整理多模板与 Obsidian 直写仍未引入**。

- **本地后端（已实现并编译/单测通过）**：Rust（Edition 2024，`server/`），`axum 0.8`（REST + Multipart 512 MB 上传 + SSE；路由按业务域拆分为 `server/src/routes/{mod,settings,shows,episodes,ai,asr}.rs`）+ `tower-http` 静态资源与 Range 媒体流托管，内嵌 `rusqlite`（SQLite WAL 7 表 + 内存临时表/16 MB 页缓存/64 MB mmap PRAGMA 与 `(show_id, progress)` 索引）、`reqwest`（rustls + 系统/手动代理 + GitHub 官方源自动/自定义镜像回退）、`update`（GitHub Releases 版本检查 + 30 分钟缓存，API 限流自动回退 `releases.atom` 及镜像通道）、`symphonia 0.5`（纯 Rust 音频解码）、`llm` 快速模式（`quick` 关思考与不兼容参数自动降级重试）、外部子进程调度（GitHub 官方/镜像源 `yt-dlp` 含流地址失效刷新、`YtLoginBridge` 桌面会话临时 Cookie 注入与可选 `youtube-cookies.txt`、`CrispASR` / `Qwen3-ASR 0.6B` / `1.7B` / `SenseVoice`、5 种本机 CLI Agent）及活跃任务追踪与优雅退出控制。零 `tauri` 与 `whisper-rs` 依赖。
- **桌面薄壳（已实现并打包通过）**：`desktop/`（`Tauri v2`），无黑框单实例运行、最小窗口放宽至 `720×560`、支持多显示器可视范围校验的 `window-state.json` 位置/尺寸持久化、托盘运行期保护（有活跃后台转写/下载任务时退出触发应用内确认或二次点击强制退出）、VC++ 运行库随包分发与中文 NSIS 安装包。
- **前端工作台（已实现、模块化并加入单测与对比度护栏）**：React 19 + TypeScript + Vite 6 + Zustand（`src/`）；样式拆分为 `src/styles/` 下 12 个按域模块（`index.css` 统一引入，含 `stats.css`）与 [src/themes.css](../src/themes.css)，核心交互组件拆分为 `src/components/{chat,player,settings}/`；消除高频 `s.time` 播放进度导致的整树重渲染，`TranscriptPanel` 对 ≥160 段长文稿启用零依赖动态行高虚拟滚动（`src/lib/virtualList.ts`），列表页接入滚动位置恢复（`src/lib/cache.ts`），网络错误 Toast 支持一键直达网络设置；内置 4 浅 + 4 纯中性深三轴解耦主题、`src/lib/themeEngine.ts` OKLCH 对比度引擎与纯 CSS 零依赖微动效（契约见 `docs/DESIGN_SYSTEM.md`，`src/dev/` 热切实验室仅 `import.meta.env.DEV && ?lab=1` 懒加载，不进入生产打包）；核心纯逻辑与主题对比度门禁由 Vitest 单元测试覆盖（`src/lib/__tests__/`）。
- **数据存储（已实现并验证跨重启持久化）**：`<data_dir>/podcast-desk.sqlite`（WAL 模式 7 张核心表：`shows`、`episodes`、`transcripts`、`blobs`、`settings`、`tr_cache`、`listens`），`<data_dir>/window-state.json`（桌面窗口状态），`<data_dir>/media/`（本地音视频导入文件），`<data_dir>/youtube-cookies.txt`（可选按需 Cookie），`<data_dir>/streams.json`（YouTube 直链过期缓存），`<data_dir>/bin/` 与 `<data_dir>/models/`（按需下载外部工具与 `Qwen3-ASR`）。

## 系统边界与数据流

```text
[用户本机浏览器 http://localhost:<port>]
  React 19 + TS 前端工作台
  (播放器 / 双语字幕 / 术语翻译与问答编排 / 基础导出)
        │  HTTP JSON + SSE 流式事件（替代 Tauri invoke/listen）
        ▼
[本机 Rust 轻量后端进程（podcast-desk-server）]
  ├── 静态资源托管（同源 localhost，避免 YouTube 拒播与 CORS）
  ├── 抓源与网络层（net 代理 / feeds / youtube / 可选 cookies.txt）
  ├── 转写与媒体层（symphonia 解码 / 外调 Qwen3-ASR / 云端 ASR）
  ├── AI 透传与 Agent 层（llm 流式代理 / agents 5 种本机 CLI）
  └── 存储层（本地 SQLite 7 表 + 本地媒体/模型缓存）
        │
        ├──► 外部音视频/字幕源（走用户本机代理）
        ├──► 国内直连 LLM / 云端 ASR API / 本机已登录 CLI Agent
        └──► [预留扩展口] 共享字幕飞轮 API（首版不启用、不部署）
```

**第一条端到端最小垂直切片（验证底座）**：
启动本地 Rust HTTP 服务 → 浏览器打开 `http://localhost:<port>` → 用户粘贴一条 YouTube/播客单集链接 → 后端抓取元数据与官方字幕入本地 SQLite → 前端展示字幕并调用本机 CLI Agent 或直连大模型流式返回带 `[mm:ss]` 的回答，点击时间戳可跳转播放进度。

## 模块职责

- **Rust 稳态执行层（低频改动）**
  - `server / routes`：托管编译后的前端静态文件，路由按域拆分为 `server/src/routes/{mod,settings,shows,episodes,ai,asr}.rs`，提供毒锁容错（`db_lock`）、活跃后台任务计数与优雅退出管控，并自动顺延探测可用 `localhost` 端口。
  - `net`：自动读取系统代理（Windows 注册表 / macOS `scutil` / 环境变量）及手动配置并透传 `HTTPS_PROXY`；提供 GitHub 下载链接镜像回退序列（支持 `githubMirror` 自定义镜像前缀，默认直连失败后自动切换 `gh-proxy.com`（原 `ghfast.top` 域名已下线移除））。
  - `feeds / youtube / bilibili`：统一解析 YouTube 频道（`UULF` 过滤 Shorts）/单集、B站单集（长链/`b23.tv` 短链/`?p=N` 分集，WBI 签名拉取官方及 AI 字幕，`upos-*` 优先 CDN 排序，复用桌面登录或本地 `cookies.txt`）、Apple Podcasts、Spotify 播客转查公开 RSS、小宇宙、通用 RSS 与在线音视频直链，以及本地音视频与纯文本/`.srt`/`.vtt` 字幕导入；抓取 YouTube InnerTube 字幕与 `<podcast:transcript>`；支持按需读取本地配置的 `cookies.txt` 传给 `yt-dlp` 与 B站解析。
  - `asr / cloud / transcript`：纯 Rust `symphonia` 解码、`asr_context` 热词清洗、外调 `CrispASR`（`Qwen3-ASR` / `SenseVoice`）离线转写（支持多候选镜像下载重试与失效直链清除重写）、云端 ASR 代理、碎句合并与幻觉过滤（不含 `whisper-rs`）。
  - `llm / agents`：OpenAI/Anthropic 兼容流式代理（支持 `quick` 模式按厂商自动关闭多余思考、400/422 降级重试、`CancelOnDropStream` 断连收敛与 `/api/llm/metrics` 耗时追踪）；5 种本机 CLI Agent 探测、进程级无工具只读隔离、ACP 空闲会话预热、子模型校验与长连接保活（原 `translate.rs` 谷歌翻译已于 `v0.2.1` 移除）。
  - `db`：本地 SQLite 7 表持久化（`shows`、`episodes`、`transcripts`、`tr_cache`、`listens`、`settings`、`blobs`），启用 WAL、16 MB 页缓存与 `(show_id, progress)` 查询索引。
- **TypeScript 前端与智能层（高频迭代）**
  - `api` 适配层：封装 HTTP/SSE 调用，向上层组件保持与上游 `src/lib/api.ts` 高度兼容的数据模型与调用语义。
  - `ai / listen / stats / virtualList / cache / themes / themeEngine` 编排与基础工具层：负责术语表与摘要抽取、固定 System Prompt 分批翻译与 `salvage` 补问、带 `[mm:ss]` 全文上下文问答拼装、真实播放收听心跳聚合与 24h 收听节律统计计算、≥160 段长文稿动态虚拟窗口计算、列表滚动记忆，以及 8 套内置主题注册表、历史主题 ID 迁移与 OKLCH/WCAG 2.1 自动求参派生（契约详载 `docs/DESIGN_SYSTEM.md`）；核心纯函数由 Vitest 单测覆盖。
  - 交互与消费视图（按域拆分为 `src/styles/` 与 `src/components/{chat,player,settings}/`）：首页与最近、收藏内容（`StarredView`）、收听统计（`StatsView`）、工作区集成式 6 分类设置页（`SettingsModal`：外观 / 字幕与阅读 / AI 模型 / 语音识别 / 网络与账号 / 关于，含双语字幕上下顺序切换与内嵌 `CHANGELOG.md` 卡片式更新日志弹窗）、音视频播放器（含单集收藏、进度条章节气泡预览与禁嵌直链回退）、双语字幕三态时间轴同步、右侧 AI 导读/在场感问答面板、基础对话复制与整段 Markdown/文本导出。

## 公共契约

> 完整路由定义以 `server/src/routes/` 与 `src/lib/api.ts` 为准，文档只保留跨端不变边界：

- **本地服务边界**：仅绑定本机回环地址 `127.0.0.1`（默认 `14327`，被占时顺延 20 个端口），CORS 仅放行 `127.0.0.1` / `localhost` 来源，不暴露到局域网。
- **接口域与关键契约**：
  - 健康/设置/网络/任务控制（`/api/health`、`/api/settings`、`/api/network/check`、`/api/jobs/active`、`/api/app/quit`、`/api/keys/{provider}`、`/api/cookies`）：密钥与 Cookie 写入只返回 `{ hasKey }` / `{ hasCookies }`，绝不回传明文凭证。
  - 订阅/单集/收藏/统计与媒体流（`/api/shows/*`、`/api/episodes/*`、`/api/stats/listens`、`/api/media/{file}`）：本地媒体与代理流（`bili-stream` / `audio-stream`）支持 HTTP `206` Range 拖动；批量删除走单事务清理数据库与本地媒体文件。
  - 字幕/ASR/Agent/更新与桌面登录（`/api/episodes/*/transcript*`、`/api/asr/*`、`/api/agents/*`、`/api/app/update*`、`/api/youtube/auth*`、`/api/bilibili/auth*`）：桌面端由 `desktop/src/ytlogin.rs` 统一弹窗登录并按需导出临时 Cookie（用完即删）；应用内更新强制校验 `SHA256SUMS.txt`。
- **SSE 流式与取消**：对话（`/api/llm/chat`）、模型下载与离线转写均推送 JSON `data:` 事件（`delta`/`progress`/`done`/`error`），并配合 `POST /api/jobs/{id}/cancel` 取消。
- **本地凭据边界**：API Key 存入操作系统钥匙串（服务名 `podcast-desk`），可选 `cookies.txt` 仅写本机 `<data_dir>/youtube-cookies.txt`。

## 有效技术决策

| 决策 | 原因 | 影响 | 确认与验证状态 |
|---|---|---|---|
| 采用「本地 Rust HTTP 服务 + 浏览器 UI」脱壳形态 | 兼顾独立工作台产品感、零服务器成本、零前置环境稳定性及未来套回桌面壳的扩展性 | 前后端通过 `/api/*` REST 与 SSE 通信，同源托管前端产物 | **船长确认；HTTP/SSE 通信与跨重启持久化已实测，图形浏览器人工点击待试玩** |
| 首版剥离内置 `whisper-rs`，保留外调 `Qwen3-ASR` + 云端 ASR | 解除 Windows 本机 `CMake`/`LLVM` 编译门槛并减轻产物体积；聚焦中英文场景够用 | 首版不支持内置跑 `ggml-*.bin` Whisper 模型，可随时可逆加回 | **无 `CMake`/`LLVM` 下 Rust 编译及 `symphonia`/WAV 解码单测已实测通过；960 MB 真机转写待试玩** |
| 剥离谷歌免费翻译与划词翻译，统一走大模型术语表精译 | 谷歌粗翻质量与网络稳定性不足，且本机已登录 CLI Agent 已能零 Key 起步 | 移除 `server/src/translate.rs`、`POST /api/translate/google` 及划词翻译入口，保留导读同意后一键联动精译 | **已于 `v0.2.1` 实施并回归通过** |
| YouTube 人机验证双通道退路（桌面 WebView 登录 + 按需 `cookies.txt`） | 纯 Web 无独立 WebView，而桌面端具备原生 WebView 可存 YouTube 登录态且 Windows Chrome 127+ DPAPI 限制直接读浏览器 Cookie | 桌面壳通过 `YtLoginBridge` (`desktop/src/ytlogin.rs`) 弹出应用内 YouTube 登录窗口，运行时将 Cookie 写入临时文件传给 `yt-dlp` 用完即删；网页版与手动兜底保留 `cookies.txt` | **已于 v0.2.0–v0.2.4 落地桌面主窗/登录窗统一代理注入与 Windows 异步去菜单防死锁，并通过双端真机验收** |
| 共享字幕飞轮留接口暂不上线、零海外服务器 | 冷启动期单集重叠率低，首版专注单机闭环；未来推广期可用国内 2核2G 服务器托管纯文本共享库 | 首版跳过服务端部署与运维，不引入跨机状态复杂度 | **船长已确认方向，暂缓实施** |
| 首版聚焦高效嵌入 AI Agent，收口二期扩展边界 | 防止首版范围膨胀，先把核心取稿、双语与在场感问答打牢 | 深度多视角 Markdown 沉淀、Obsidian 直写、轻量本地 MCP Server 及按需 OPML 订阅导入导出留作二期项；已明确放弃全局快捷键、Show Notes 降噪与中段封面截帧 | **船长已确认方向（2026-11-26 收口）** |
| 信源增补纯文本/`.srt`/`.vtt`与本地音视频导入；前端预设精简为核心厂商 | 零反爬成本覆盖 B 站/课程等平台外内容；避免维护近 30 家冷门厂商硬编码模型名 | 底层 OpenAI/Anthropic/CLI 协议保持 100% 兼容，界面与维护更清爽 | **已实测 `.srt` / 纯文本 / `.wav` 上传与 `Range 206` 播放持久化** |
| 阶段 4 离线 ASR 采用统一 CrispASR v0.8.55 + 按硬件分层的三档本地模型（砍掉 Whisper 档） | 面向大众分发（Mac Apple Silicon/Intel + Windows 核显/独显）兼顾速度、中英混说与术语上下文：纯 CPU 轻薄本/Intel Mac 默认 `SenseVoice-Small`（`Q8_0`, 240 MB, FunASR v1.1 仅运行时在线下载+署名）；M 芯片 Mac / GPU Windows 默认 `Qwen3-ASR 0.6B`（普通 `Q4_K`, 602 MB, Apache-2.0, 2026-07 重烤锁 Q8_0 编码器, 禁用 `imatrix`）；高配独显/16 GB+ Mac 可选 `Qwen3-ASR 1.7B`（`Q5_K`, 1.66 GB, Apache-2.0）。Qwen3 已覆 30 语种 + 22 方言，无需自带 Whisper | Rust 侧已将 `asr.rs` 拆分为 `asr/{catalog,hardware,engine,media,ytdlp,mod}.rs` 并抽 `AsrEngine` 边界隔离 `CrispASR v0.8.55`；Windows 经硬件探测 + 独显选卡（`-dev`）+ 短样音试跑 + 自动回退 `cpu`（9.3 MB）/ `cpu-legacy`（8.7 MB）（N 卡可选 CUDA 13）；统一启用 Silero VAD（864 KB）停顿切句，不强绑 500 MB ForcedAligner；Windows ARM64 首版走云端兜底 | **已实施并真机验证（2026-11-23）：`RTX 5070 Ti` 自动锁定 `-dev 1` Vulkan、双模型真机转写与强制 CPU 回退均实测通过** |
| 第二关 UI 采用「4 浅 + 4 纯中性深」三轴解耦主题、零依赖 OKLCH 引擎与纯 CSS 微动效 | 兼顾白天长文纸感精读与夜间零眩光/零偏色工作台体验；不引入重型 UI/动画库以保持桌面端轻量与渲染性能 | 26 语义 Token 收口全站表面层；`themeEngine.ts` + Vitest 锁死 WCAG 对比度门禁；`docs/DESIGN_SYSTEM.md` 作为视觉与动效契约权威源；`src/dev/` 实验室严格 `DEV` 门控隔离，不泄漏生产包 | **已实施、船长热切预览定版并通过自动化构建与对比度测试（2026-11-23）** |

## 待验证假设

- `Qwen3-ASR 1.7B` 在 30 分钟以上长音频中的切句密度与内存/耗时表现（待实测）。
- 除已实测的 `Codex` 与 `Antigravity CLI (agy)` 外，其余本机 CLI Agent（`Claude Code` / `Kimi Code` / `OpenCode`）及付费云端大模型/云端 ASR 的长期稳定性（待实测）。

## 架构现状评估与演进边界

当前基于「本地 Rust 稳态后端（`podcast_desk_core`） + React/TS 工作台 + 薄桌面壳 + SQLite/系统钥匙串」的底座已支撑多档离线 ASR 与常规迭代，**无需更换框架或推倒重构**，现存结构边界如下：

| 结构短板 / 边界 | 现状依据 | 影响与治理原则 |
|---|---|---|
| **核心单文件巨石化** | 前后端按域拆分为 `src/styles/`、`server/src/routes/` 及 `src/components/{chat,player,settings}/` | **已治理收口**；后续新功能继续按职责域落位，避免单文件再次膨胀 |
| **长耗时 AI 任务绑定浏览器页签** | 术语抽取、分批字幕精译与流式问答状态完全由前端维护 | 刷新或关闭浏览器页签会中断长播客批量翻译；首版接受此边界，待长播客后台续跑成为刚需时再下沉至 Rust 任务队列 |
| **前后端测试覆盖失衡** | 后端 Rust 现有 85 项 server 单测通过（含 1 项系统代理忽略测试）与 2 项 desktop 单测通过；前端 Vitest 覆盖 12 个测试文件共 47 条单测（含 `videoSource` 多源区分、`listen` 心跳、`stats` 统计、核心纯逻辑、字幕对齐与 8 套内置主题 WCAG 2.1 对比度/OKLCH 引擎） | **已建立前端护栏（2026-11-23）**；后续新增纯逻辑模块同步补充 `src/lib/__tests__/*.test.ts` |
| **进程形态缺桌面级收口** | 已落地 `desktop/`（`Tauri v2` 薄桌面壳 + `podcast_desk_core` 共享后端库 + `rust-embed` 内嵌前端）：具备单实例防多开、系统托盘（含后台活跃任务退出二次保护）、窗口状态持久化（最小 `720×560`）、VC++ 运行库随包分发与 NSIS 安装包（暂未购买商业代码签名与启用 OTA 热更新），并已完成第二关 UI 质感与 8 套主题整合打包 | **已收口（2026-11-23）**；暂不引入商业签名费用 |
| **外部 AI 助手反向接入（MCP）** | 目前仅支持工作台单向调用本机 CLI Agent；`podcast_desk_core` 已独立成库且含完整 SQLite 与 AI 能力，具备零重复实现抽为无头 MCP Server 的基础 | **延后至二期**：待知识沉淀/Obsidian 联动展开时按需新增本地 MCP 入口，暂不引入独立 CLI 安装器 |
