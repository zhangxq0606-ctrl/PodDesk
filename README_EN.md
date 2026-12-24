<div align="center">

<img src="desktop/icons/icon.png" width="76" alt="PodDesk" />

# PodDesk

[中文](README.md) | **English**

**Your AI podcast desk — turn any episode into bilingual, searchable knowledge.**

PodDesk is an AI workbench for bilingual podcasts and YouTube videos: pull transcripts from many sources, get local or cloud transcription, then read, search and ask AI alongside the audio.

[![Release](https://img.shields.io/github/v/release/zhangxq0606-ctrl/PodDesk?include_prereleases&label=release&color=D4622A)](https://github.com/zhangxq0606-ctrl/PodDesk/releases)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%20x64%20%7C%20macOS%20Apple%20Silicon-555)

**[Live demo](https://poddesk.captainxq.me/) · [Download](#download--install) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/zhangxq0606-ctrl/PodDesk/issues/new/choose)**

<br />

<img src="docs/images/workbench-light.png" width="880" alt="PodDesk bilingual podcast workbench with AI Q&A" />

<sub>Light workbench: audio/video stage · bilingual transcript with time markers · AI Q&A grounded in the episode</sub>

</div>

<details>
<summary>See the dark channel view (subscriptions and monthly archive)</summary>
<br />
<p align="center">
  <img src="docs/images/channel-dark.png" width="880" alt="PodDesk dark channel library" />
</p>
</details>

---

## Highlights

- **Many sources, straight to transcript**: YouTube (auto Shorts support), bilibili (QR login, official/AI subtitles per sub-part), Apple Podcasts, Xiaoyuzhou, RSS, Spotify show pages, direct media URLs (≤ 512 MB), plus `.srt` / `.vtt` / plain-text import.
- **Local AI transcription when subtitles are missing**: SenseVoice-Small / Qwen3-ASR 0.6B / 1.7B GGUF models with CrispASR + Silero VAD, automatic Vulkan / CUDA / Metal / CPU selection; cloud transcription (Doubao, SiliconFlow, Groq, OpenAI-compatible) also supported.
- **Glossary-aware bilingual translation**: batch LLM translation aligned sentence-by-sentence with the transcript (can also trigger directly after outline generation); channel names stay original while episode titles switch between Chinese-first / original-first / original-only.
- **CLI agents as listening companions**: auto-detects up to 5 logged-in local CLI agents (Claude Code, Codex, Antigravity CLI, Kimi Code, OpenCode), plus DeepSeek / OpenAI / Claude / Gemini / Ollama APIs for in-context Q&A with `[mm:ss]` citations and Markdown export.
- **Light, private, controllable**: 8 built-in light/dark themes, Tauri v2 installer ≈ 6–9 MB, versioned SQLite storage, API keys in the OS keychain — no audio ever uploaded without your explicit choice.

## Download & Install

Get the latest build from the **[PodDesk website](https://poddesk.captainxq.me/#beta)** or **[GitHub Releases](https://github.com/zhangxq0606-ctrl/PodDesk/releases)** (with `SHA256SUMS.txt`).

| Platform | Installer | Notes |
|---|---|---|
| **Windows 10 / 11 (x64)** | `PodDesk_*_x64-setup.exe` | ≈ 6.4 MB, bundles VC++ runtime, per-user install |
| **macOS (Apple Silicon)** | `PodDesk_*_aarch64.dmg` | ≈ 8.7 MB, native arm64, Metal transcription |
| **macOS (Intel) / others** | Build from source | See [Building from source](#building-from-source) |

**First launch (unsigned builds)**: during beta the installers are not code-signed, so
- **Windows**: SmartScreen may warn — click **More info → Run anyway**.
- **macOS**: if macOS blocks the app, run once in Terminal:
  ```bash
  xattr -dr com.apple.quarantine /Applications/PodDesk.app
  ```

<details>
<summary><b>Good to know (YouTube login, network, updates)</b></summary>

- **Bring your own AI**: subtitles, transcription and Q&A use your own keys or your logged-in local CLI agents — no built-in paid quota.
- **Network**: YouTube pulls the system proxy automatically; configure manually if needed.
- **Restricted content**: age-gated YouTube may ask for a temporary login cookie (deleted on sign-out); bilibili supports QR login and Netscape `cookies.txt` upload.
- **Where your data lives**: versioned SQLite under `%LOCALAPPDATA%\podcast-desk` (Windows) or `~/Library/Application Support/podcast-desk` (macOS); API keys in the OS keychain; no audio uploaded to any cloud.
- **Updates**: in-app updater downloads new releases with `SHA256SUMS.txt` verification.

</details>

## Building from source

Stack: React 19 / TypeScript frontend + Rust / Axum / SQLite backend + Tauri v2 shell. **No bundled `whisper-rs`** (no CMake / LLVM needed). Requires Node.js 24 (see `.nvmrc`) and Rust stable ≥ 1.85; Windows needs VS BuildTools VC++ toolchain.

```bash
npm install
npm run tauri:dev      # desktop app
npm run tauri:build    # installer for the current platform

# Browser-only mode: local service + web workbench (default http://127.0.0.1:14327)
npm run build && cargo run --manifest-path server/Cargo.toml
```

Checks: `npm run test` · `npm run typecheck` · `npm run version:check` · `cargo test --manifest-path server/Cargo.toml`

## Docs & feedback

- **Project docs**: [Changelog](CHANGELOG.md) · [Architecture](docs/ARCHITECTURE.md) · [Design system](docs/DESIGN_SYSTEM.md) · [Operations](docs/OPERATIONS.md) · [Code Signing Policy](CODE_SIGNING_POLICY.md)
- **Feedback**: welcome via the [Issue templates](https://github.com/zhangxq0606-ctrl/PodDesk/issues/new/choose).

## Credits & license

Transcription builds on **[CrispASR](https://github.com/CrispStrobe/CrispASR)** (MIT), **[Qwen3-ASR](https://huggingface.co/cstr/qwen3-asr-0.6b-GGUF)** (Apache-2.0), **[SenseVoice](https://github.com/FunAudioLLM/SenseVoice)** (models via FunASR v1.1), **[Silero VAD](https://github.com/snakers4/silero-vad)** and **[yt-dlp](https://github.com/yt-dlp/yt-dlp)**.

This project is **[AGPL-3.0-only](LICENSE)** open source. PodDesk is a personal study/listening tool; all podcast, video and subtitle rights remain with their original owners.
