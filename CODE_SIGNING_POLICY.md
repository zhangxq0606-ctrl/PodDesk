# Code Signing Policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

> **Note:** SignPath Foundation enrollment is being prepared / pending approval. Until signing is enabled in CI, official Windows releases remain unsigned and are accompanied by `SHA256SUMS.txt` checksums.

## Scope — What Is Signed

- **Signed artifacts:** Official Windows installer binaries (`PodDesk_<version>_x64-setup.exe`) and the primary application executable (`PodDesk.exe` / desktop binary) built from tagged releases of this repository.
- **Exclusions:**
  - Standard Microsoft Visual C++ Runtime redistributable DLLs (`vcrt/*.dll`) retain their original Microsoft signatures.
  - Optional third-party media or ASR runtimes/models downloaded on demand by users at runtime (such as `yt-dlp`, `CrispASR`, `Qwen3-ASR`, `SenseVoice`, or `Silero VAD`) are not built or signed by this project.

## Build and Signing Process

- All signed release artifacts are built exclusively from tagged commits in the public repository [`zhangxq0606-ctrl/PodDesk`](https://github.com/zhangxq0606-ctrl/PodDesk) via GitHub Actions (`.github/workflows/release.yml`) on GitHub-hosted runners.
- Local builds performed on maintainer machines are never signed with the Foundation certificate.
- Private signing keys are stored in hardware security modules (HSM) managed by SignPath. Maintainers do not have direct access to private keys.
- Published release assets include `SHA256SUMS.txt` generated in the same workflow run.

## Team Roles and Members

All members holding commit, review, or signing-approval roles use Multi-Factor Authentication (MFA) on both GitHub and SignPath.

- **Committers / Authors:**
  - [zhangxq0606-ctrl](https://github.com/zhangxq0606-ctrl)
- **Reviewers:**
  - [zhangxq0606-ctrl](https://github.com/zhangxq0606-ctrl)
- **Approvers / Release Managers:**
  - [zhangxq0606-ctrl](https://github.com/zhangxq0606-ctrl)

*(Solo-maintainer project: the same maintainer currently holds all roles.)*

## Privacy Policy

- **No telemetry or tracking in the desktop app:** PodDesk desktop does not collect usage telemetry, analytics, crash beacons, or personal data, and does not send data to any maintainer-operated backend server.
- **Local-first storage:** Library metadata, playback state, transcripts, notes, and downloaded audio/models are stored locally on the user's device.
- **User-initiated network access:** The desktop app only contacts external hosts when required by user actions or explicit settings:
  - Fetching user-subscribed podcast RSS feeds, audio/video media, or subtitles.
  - Checking GitHub Releases for new PodDesk desktop versions (and downloading installers only when confirmed by the user).
  - Downloading optional local ASR models/runtimes or calling a user-configured AI provider/API key when enabled by the user.
- **Website note:** The separate public project website may collect anonymous, aggregate page-view and download-click counts without cookies or personal identifiers; this does not run inside the desktop application.

## Reporting Security Issues or False Positives

If you suspect binary tampering, find a security vulnerability, or encounter an antivirus false positive on an official release, please report it via [GitHub Issues](https://github.com/zhangxq0606-ctrl/PodDesk/issues).
