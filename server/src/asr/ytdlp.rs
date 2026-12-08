//! `yt-dlp` audio/stream fallback, optional Netscape `cookies.txt`, and `streams.json` caching.
use super::download_attempts;
use crate::net;
use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};

pub fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

pub fn cookies_path(data: &Path) -> PathBuf {
    data.join("youtube-cookies.txt")
}

pub fn has_cookies(data: &Path) -> bool {
    std::fs::read_to_string(cookies_path(data)).is_ok_and(|s| !s.trim().is_empty())
}

pub fn save_cookies(data: &Path, raw: &str) -> Result<bool> {
    let path = cookies_path(data);
    let cleaned = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, format!("{trimmed}\n"))?;
    Ok(true)
}

pub fn find_ytdlp(data: &Path) -> Option<PathBuf> {
    let own = data.join("bin").join(exe("yt-dlp"));
    if own.is_file() {
        return Some(own);
    }
    let dirs: Vec<PathBuf> = std::env::split_paths(&crate::agents::child_path()).collect();
    dirs.into_iter().map(|d| d.join(exe("yt-dlp"))).find(|p| p.is_file())
}

const YTDLP_GITHUB: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const YTDLP_RELEASES_API: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
const YTDLP_RELEASES_ATOM: &str = "https://github.com/yt-dlp/yt-dlp/releases.atom";
pub const YTDLP_GITHUB_SUMS: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS";

fn ytdlp_asset() -> &'static str {
    if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else if cfg!(windows) {
        "yt-dlp.exe"
    } else if cfg!(target_arch = "aarch64") {
        "yt-dlp_linux_aarch64"
    } else {
        "yt-dlp_linux"
    }
}

pub async fn install_ytdlp(data: &Path, cancel: &AtomicBool, mut progress: impl FnMut(u64, Option<u64>)) -> Result<PathBuf> {
    let name = ytdlp_asset();
    let dest = data.join("bin").join(exe("yt-dlp"));
    let bases = net::github_release_urls(YTDLP_GITHUB);
    let expected = fetch_ytdlp_sha256(&bases, name).await?;
    let mut last_err = anyhow!("下载 yt-dlp 失败");
    for base in &bases {
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("已取消"));
        }
        match fetch_checked(base, name, &expected, &dest, cancel, &mut progress).await {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755))?;
                }
                return Ok(dest);
            }
            Err(e) if cancel.load(Ordering::Relaxed) => return Err(e),
            Err(e) => last_err = e,
        }
    }
    Err(anyhow!(
        "无法下载 yt-dlp（{last_err}）。如国内无代理访问 GitHub 受限，请在「设置 › 网络」配置代理或自定义 GitHub 镜像后重试"
    ))
}

async fn fetch_ytdlp_sums_one(url: &str, asset: &str) -> std::result::Result<String, String> {
    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(6),
        net::client().get(url).send(),
    )
    .await;
    match resp {
        Ok(Ok(r)) if r.status().is_success() => match r.text().await {
            Ok(text) => crate::update::parse_sha256_entry(&text, asset)
                .ok_or_else(|| format!("校验清单里没有 {asset}")),
            Err(e) => Err(format!("读取校验清单失败：{e}")),
        },
        Ok(Ok(r)) => Err(format!("校验清单返回 HTTP {}", r.status().as_u16())),
        Ok(Err(e)) => Err(net::describe(e).to_string()),
        Err(_) => Err("请求校验清单超时".into()),
    }
}

async fn fetch_ytdlp_sha256(bases: &[String], asset: &str) -> Result<String> {
    let urls: Vec<String> = bases.iter().map(|b| format!("{b}/SHA2-256SUMS")).collect();
    let results = futures_util::future::join_all(urls.iter().map(|u| fetch_ytdlp_sums_one(u, asset))).await;
    let obs: Vec<(&str, std::result::Result<String, String>)> =
        urls.iter().map(String::as_str).zip(results).collect();
    crate::update::reconcile_sha256_observations(&obs)
}

async fn fetch_checked(
    base: &str,
    name: &str,
    expected_sha256: &str,
    dest: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<()> {
    let tmp = dest.with_extension("download");
    if let Err(e) = download_attempts(&format!("{base}/{name}"), &tmp, cancel, 2, false, |a, b| progress(a, b)).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    let tmp_check = tmp.clone();
    let expected = expected_sha256.to_string();
    let verified = tokio::task::spawn_blocking(move || crate::integrity::verify_sha256(&tmp_check, &expected))
        .await
        .map_err(|e| anyhow!("校验任务异常：{e}"))?;
    if let Err(e) = verified {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    tokio::fs::rename(&tmp, dest).await?;
    Ok(())
}

static INSTALLING: once_cell::sync::Lazy<tokio::sync::Mutex<()>> =
    once_cell::sync::Lazy::new(|| tokio::sync::Mutex::new(()));

pub async fn ytdlp(data: &Path) -> Result<PathBuf> {
    let own = data.join("bin").join(exe("yt-dlp"));
    if !own.is_file() {
        let _one = INSTALLING.lock().await;
        if !own.is_file() {
            match install_ytdlp(data, &AtomicBool::new(false), |_, _| {}).await {
                Ok(p) => return Ok(p),
                Err(e) => return find_ytdlp(data).ok_or_else(|| anyhow!("未找到 yt-dlp 且下载失败：{e}")),
            }
        }
    }
    Ok(own)
}

pub async fn ytdlp_version(bin: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--version").kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000);
    }
    let out = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await.ok()?.ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn parse_ytdlp_atom_tag(xml: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let entry = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "entry")?;
    if let Some(href) = entry
        .children()
        .find(|c| {
            c.is_element()
                && c.tag_name().name() == "link"
                && c.attribute("rel").is_none_or(|r| r == "alternate")
        })
        .and_then(|c| c.attribute("href"))
    {
        if let Some(tag) = href.split("/releases/tag/").nth(1) {
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    entry
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "title")
        .and_then(|c| c.text())
        .and_then(|t| t.split_whitespace().last())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

async fn latest_ytdlp_tag() -> Result<String> {
    let api_res = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        net::client()
            .get(YTDLP_RELEASES_API)
            .header("User-Agent", "podcast-desk")
            .header("Accept", "application/vnd.github+json")
            .send(),
    )
    .await;
    if let Ok(Ok(res)) = api_res {
        if res.status().is_success() {
            if let Ok(v) = res.json::<serde_json::Value>().await {
                let tag = v["tag_name"].as_str().unwrap_or_default().trim();
                if !tag.is_empty() {
                    return Ok(tag.to_string());
                }
            }
        }
    }

    let mut last_err = anyhow!("GitHub 版本检查失败");
    for url in net::github_release_urls(YTDLP_RELEASES_ATOM) {
        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            net::client()
                .get(&url)
                .header("User-Agent", "podcast-desk")
                .header("Accept", "application/atom+xml,application/xml,text/xml")
                .send(),
        )
        .await;
        match resp {
            Ok(Ok(r)) if r.status().is_success() => {
                if let Ok(xml) = r.text().await {
                    if let Some(tag) = parse_ytdlp_atom_tag(&xml) {
                        return Ok(tag);
                    }
                    last_err = anyhow!("未能从 yt-dlp 发布订阅中解析版本号");
                }
            }
            Ok(Ok(r)) => last_err = anyhow!("GitHub HTTP {}", r.status().as_u16()),
            Ok(Err(e)) => last_err = anyhow!("请求 yt-dlp 版本失败：{e}"),
            Err(_) => last_err = anyhow!("GitHub 版本检查超时"),
        }
    }
    Err(last_err)
}

pub async fn update_ytdlp(data: &Path, force: bool) -> Result<bool> {
    let own = data.join("bin").join(exe("yt-dlp"));
    let stamp = data.join("bin").join("yt-dlp.checked");
    if force
        && std::fs::metadata(&stamp)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() < 600)
    {
        return Ok(false);
    }
    let latest = latest_ytdlp_tag().await?;
    let write_stamp = || {
        if let Some(dir) = stamp.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&stamp, b"");
    };
    if own.is_file() && ytdlp_version(&own).await.as_deref() == Some(latest.as_str()) {
        write_stamp();
        return Ok(false);
    }
    install_ytdlp(data, &AtomicBool::new(false), |_, _| {}).await?;
    write_stamp();
    Ok(true)
}

pub async fn with_ytdlp<T, F, Fut>(data: &Path, job: F) -> Result<T>
where
    F: Fn(PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let bin = ytdlp(data).await?;
    match job(bin.clone()).await {
        Ok(v) => Ok(v),
        Err(e) => {
            let msg = e.to_string();
            // Do not waste 10–30s auto-updating yt-dlp on user cancellation, timeouts, or YouTube anti-bot checks.
            if msg.contains("已取消")
                || msg.contains("超时")
                || bot_check(&msg)
                || msg.contains("确认不是机器人")
                || msg.contains("cookies.txt")
            {
                return Err(e);
            }
            match update_ytdlp(data, true).await {
                Ok(true) => job(data.join("bin").join(exe("yt-dlp"))).await,
                _ => Err(e),
            }
        }
    }
}

pub fn ytdlp_command(ytdlp: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(ytdlp);
    cmd.env("PATH", crate::agents::child_path());
    if knows_flag(ytdlp, "--js-runtimes") {
        cmd.args(["--js-runtimes", "deno", "--js-runtimes", "node", "--js-runtimes", "bun"]);
    }
    let proxy = net::effective_proxy();
    if !proxy.is_empty() {
        cmd.args(["--proxy", &proxy]);
    }
    cmd.args(["--socket-timeout", "15"]);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000);
    }
    cmd.kill_on_drop(true);
    cmd
}

pub async fn warm_ytdlp(ytdlp: &Path) {
    let p = ytdlp.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || help_text_of(&p)).await;
}

fn help_text_of(ytdlp: &Path) -> String {
    static HELP_CACHE: once_cell::sync::Lazy<std::sync::Mutex<std::collections::HashMap<PathBuf, String>>> =
        once_cell::sync::Lazy::new(Default::default);
    if let Some(text) = HELP_CACHE.lock().unwrap().get(ytdlp) {
        return text.clone();
    }
    let mut c = std::process::Command::new(ytdlp);
    c.arg("--help");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    let text = c
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    if !text.is_empty() {
        HELP_CACHE.lock().unwrap().insert(ytdlp.to_path_buf(), text.clone());
    }
    text
}

fn knows_flag(ytdlp: &Path, flag: &str) -> bool {
    help_text_of(ytdlp).contains(flag)
}

fn bot_check(msg: &str) -> bool {
    let m = msg.to_lowercase();
    (m.contains("confirm you") && m.contains("bot")) || m.contains("sign in to confirm")
}

fn is_format_or_challenge_error(msg: &str) -> bool {
    let m = msg.to_lowercase();
    m.contains("没有可直接播放的格式")
        || m.contains("n challenge")
        || m.contains("requested format is not available")
        || m.contains("only images are available")
}

struct TempCookieFile(PathBuf);

impl Drop for TempCookieFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_temp_cookie_file(jar: &str) -> Result<PathBuf> {
    let path = std::env::temp_dir().join(format!("poddesk-yt-{}.txt", uuid::Uuid::new_v4()));
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        f.write_all(jar.as_bytes())?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, jar)?;
    }
    Ok(path)
}

async fn run_with_login_cookies<T, F, Fut>(
    data: &Path,
    yt_login: Option<Arc<dyn crate::YtLoginBridge>>,
    base_extra: &[String],
    job: &F,
) -> Result<T>
where
    F: Fn(Vec<String>) -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    if let Some(bridge) = &yt_login {
        let b = bridge.clone();
        if let Ok(Some(jar)) = tokio::task::spawn_blocking(move || b.export_cookie_jar()).await {
            let tmp_cookie = TempCookieFile(write_temp_cookie_file(&jar)?);
            let mut args = base_extra.to_vec();
            args.push("--cookies".into());
            args.push(tmp_cookie.0.to_string_lossy().into_owned());
            let res = job(args).await;
            drop(tmp_cookie);
            return res.map_err(|e3| {
                if bot_check(&e3.to_string()) {
                    anyhow!("YouTube 仍然要求验证，请点击「登录 YouTube」重新确认账号登录，或在设置中导入 cookies.txt")
                } else {
                    e3
                }
            });
        }
    }
    if has_cookies(data) {
        let mut args = base_extra.to_vec();
        args.push("--cookies".into());
        args.push(cookies_path(data).to_string_lossy().into_owned());
        return job(args).await.map_err(|e3| {
            if bot_check(&e3.to_string()) {
                anyhow!("YouTube 仍然要求验证，当前保存的 cookies.txt 可能已过期，请在设置中重新导出粘贴")
            } else {
                e3
            }
        });
    }
    if yt_login.is_some() {
        Err(anyhow!(
            "YouTube 触发了「确认不是机器人」校验。请点击「登录 YouTube」完成一次登录，或按需在设置中导入 cookies.txt 后重试"
        ))
    } else {
        Err(anyhow!(
            "YouTube 触发了「确认不是机器人」校验。请在「设置 › 网络与风控」按指引导出并导入 cookies.txt 后重试"
        ))
    }
}

pub async fn with_bot_fallback<T, F, Fut>(
    data: &Path,
    yt_login: Option<Arc<dyn crate::YtLoginBridge>>,
    job: F,
) -> Result<T>
where
    F: Fn(Vec<String>) -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    match job(vec![]).await {
        Err(e) if bot_check(&e.to_string()) => {
            let alt = vec!["--extractor-args".to_string(), "youtube:player_client=tv,web_safari,mweb".to_string()];
            match job(alt).await {
                Err(e2) if bot_check(&e2.to_string()) => run_with_login_cookies(data, yt_login, &[], &job).await,
                other => other,
            }
        }
        other => other,
    }
}

pub async fn youtube_audio(
    data: &Path,
    ytdlp: &Path,
    video_id: &str,
    dir: &Path,
    cancel: Arc<AtomicBool>,
    yt_login: Option<Arc<dyn crate::YtLoginBridge>>,
) -> Result<PathBuf> {
    with_bot_fallback(data, yt_login, |extra| {
        let c = cancel.clone();
        async move {
            let x: Vec<&str> = extra.iter().map(String::as_str).collect();
            youtube_audio_with(ytdlp, video_id, dir, c, &x).await
        }
    })
    .await
}

async fn youtube_audio_with(
    ytdlp: &Path,
    video_id: &str,
    dir: &Path,
    cancel: Arc<AtomicBool>,
    extra: &[&str],
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(dir).await?;
    let template = dir.join(format!("{video_id}.%(ext)s"));
    warm_ytdlp(ytdlp).await;
    let mut cmd = ytdlp_command(ytdlp);
    cmd.args(["-f", "bestaudio[ext=m4a]/bestaudio[acodec^=mp4a]/18", "--no-playlist", "--no-part"])
        .args(extra)
        .arg("-o")
        .arg(&template);
    cmd.arg(format!("https://www.youtube.com/watch?v={video_id}"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().context("无法启动 yt-dlp")?;
    let stderr = child.stderr.take();
    let tail = tokio::spawn(async move {
        let mut text = String::new();
        if let Some(s) = stderr {
            let mut lines = BufReader::new(s).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                text = l;
            }
        }
        text
    });
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill().await;
            return Err(anyhow!("已取消"));
        }
        if let Some(status) = child.try_wait()? {
            let last = tail.await.unwrap_or_default();
            if !status.success() {
                return Err(anyhow!("下载 YouTube 音频失败：{}", last.chars().take(200).collect::<String>()));
            }
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    let mut entries = tokio::fs::read_dir(dir).await?;
    while let Some(e) = entries.next_entry().await? {
        if e.file_name().to_string_lossy().starts_with(video_id) {
            return Ok(e.path());
        }
    }
    Err(anyhow!("没有找到下载的音频"))
}

#[derive(Clone, Debug)]
pub struct StreamInfo {
    pub url: String,
    pub duration: Option<f64>,
}

pub async fn youtube_stream_url(
    data: &Path,
    ytdlp: &Path,
    video_id: &str,
    fresh: bool,
    yt_login: Option<Arc<dyn crate::YtLoginBridge>>,
) -> Result<StreamInfo> {
    let key = format!("{video_id}|mp4");
    if fresh {
        streams::forget(&key);
    } else if let Some(hit) = streams::get(&key) {
        return Ok(hit);
    }
    let job = |extra: Vec<String>| async move { stream_once(ytdlp, video_id, &extra).await };
    let info = match with_bot_fallback(data, yt_login.clone(), job).await {
        Ok(v) => v,
        Err(first_err) if is_format_or_challenge_error(&first_err.to_string()) => {
            let mut candidates: Vec<Vec<String>> = vec![vec![
                "--extractor-args".to_string(),
                "youtube:player_client=android,tv,web_safari".to_string(),
            ]];
            if knows_flag(ytdlp, "--remote-components") {
                candidates.push(vec!["--remote-components".to_string(), "ejs:github".to_string()]);
            }
            let mut resolved: Option<StreamInfo> = None;
            let mut last_err = first_err;
            for args in candidates {
                let attempt = match job(args.clone()).await {
                    Err(e) if bot_check(&e.to_string()) => {
                        run_with_login_cookies(data, yt_login.clone(), &args, &job).await
                    }
                    other => other,
                };
                match attempt {
                    Ok(v) => {
                        resolved = Some(v);
                        break;
                    }
                    Err(e) => last_err = e,
                }
            }
            resolved.ok_or(last_err)?
        }
        Err(e) => return Err(e),
    };
    streams::put(&key, &info.url, info.duration);
    Ok(info)
}

pub mod streams {
    use super::StreamInfo;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
    struct StreamEntry {
        url: String,
        until: u64,
        #[serde(default)]
        proxy: String,
        #[serde(default)]
        duration: Option<f64>,
    }

    static FILE: once_cell::sync::OnceCell<PathBuf> = once_cell::sync::OnceCell::new();
    static MAP: once_cell::sync::Lazy<Mutex<HashMap<String, StreamEntry>>> = once_cell::sync::Lazy::new(|| {
        let saved = FILE
            .get()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Mutex::new(saved)
    });
    const MARGIN: u64 = 20 * 60;
    const DEFAULT_LIFE: u64 = 4 * 3600;

    fn now() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    }

    fn persist(map: &HashMap<String, StreamEntry>) {
        if let (Some(f), Ok(b)) = (FILE.get(), serde_json::to_vec(map)) {
            let _ = std::fs::write(f, b);
        }
    }

    pub fn init(data: &std::path::Path) {
        let _ = FILE.set(data.join("streams.json"));
    }

    pub fn expiry(url: &str) -> Option<u64> {
        let tail = url.split_once("expire=").or_else(|| url.split_once("/expire/"))?.1;
        let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    }

    pub fn get(key: &str) -> Option<StreamInfo> {
        let proxy = crate::net::effective_proxy();
        get_for_proxy(key, &proxy)
    }

    pub fn get_for_proxy(key: &str, proxy: &str) -> Option<StreamInfo> {
        let t = now();
        let mut map = MAP.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.get(key)?;
        if entry.until > t && entry.proxy == proxy {
            return Some(StreamInfo {
                url: entry.url.clone(),
                duration: entry.duration,
            });
        }
        map.remove(key);
        persist(&map);
        None
    }

    pub fn forget(key: &str) {
        let mut map = MAP.lock().unwrap_or_else(|e| e.into_inner());
        if map.remove(key).is_some() {
            persist(&map);
        }
    }

    pub fn clear() {
        let mut map = MAP.lock().unwrap_or_else(|e| e.into_inner());
        if !map.is_empty() {
            map.clear();
            persist(&map);
        } else if let Some(f) = FILE.get() {
            if f.exists() {
                let _ = std::fs::write(f, b"{}");
            }
        }
    }

    pub fn put(key: &str, url: &str, duration: Option<f64>) {
        let proxy = crate::net::effective_proxy();
        put_for_proxy(key, url, duration, &proxy);
    }

    pub fn put_for_proxy(key: &str, url: &str, duration: Option<f64>, proxy: &str) {
        let t = now();
        let until = expiry(url).map(|e| e.saturating_sub(MARGIN)).unwrap_or(t + DEFAULT_LIFE);
        let mut map = MAP.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, e| e.until > t && e.proxy == proxy);
        if until > t {
            map.insert(
                key.to_string(),
                StreamEntry {
                    url: url.to_string(),
                    until,
                    proxy: proxy.to_string(),
                    duration,
                },
            );
        }
        persist(&map);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_expiry() {
            assert_eq!(expiry("https://rr1.googlevideo.com/videoplayback?expire=1700000000&ei=x"), Some(1700000000));
            assert_eq!(
                expiry("https://manifest.googlevideo.com/api/manifest/hls_variant/expire/1700001234/ei/abc/file/index.m3u8"),
                Some(1700001234)
            );
            assert_eq!(expiry("https://example.com/a.mp4"), None);
        }

        #[test]
        fn forgets_cached_stream_url() {
            let k = format!("forget-test-{}", uuid::Uuid::new_v4());
            put_for_proxy(&k, "https://example.com/video.mp4", Some(120.0), "http://127.0.0.1:7890");
            assert_eq!(
                get_for_proxy(&k, "http://127.0.0.1:7890").map(|s| s.url).as_deref(),
                Some("https://example.com/video.mp4")
            );
            forget(&k);
            assert!(get_for_proxy(&k, "http://127.0.0.1:7890").is_none());
        }

        #[test]
        fn invalidates_stream_url_when_proxy_changes_or_clears() {
            let k1 = format!("proxy-test-1-{}", uuid::Uuid::new_v4());
            let k2 = format!("proxy-test-2-{}", uuid::Uuid::new_v4());
            put_for_proxy(&k1, "https://example.com/v1.mp4", None, "http://127.0.0.1:7890");
            assert_eq!(
                get_for_proxy(&k1, "http://127.0.0.1:7890").map(|s| s.url).as_deref(),
                Some("https://example.com/v1.mp4")
            );
            assert!(get_for_proxy(&k1, "http://127.0.0.1:7897").is_none());

            put_for_proxy(&k2, "https://example.com/v2.mp4", None, "http://127.0.0.1:7897");
            clear();
            assert!(get_for_proxy(&k2, "http://127.0.0.1:7897").is_none());
        }
    }
}

fn pick_playable_stream_url(info: &serde_json::Value) -> Option<String> {
    let formats = info["formats"].as_array()?;
    formats
        .iter()
        .rev()
        .filter(|f| {
            f["vcodec"].as_str().is_some_and(|v| v != "none")
                && f["acodec"].as_str().is_some_and(|a| a != "none")
                && f["protocol"].as_str() == Some("https")
        })
        .max_by_key(|f| (f["ext"].as_str() == Some("mp4"), f["height"].as_i64().unwrap_or(0)))
        .and_then(|f| f["url"].as_str().map(str::to_string))
}

async fn stream_once(ytdlp: &Path, video_id: &str, extra: &[String]) -> Result<StreamInfo> {
    warm_ytdlp(ytdlp).await;
    let mut cmd = ytdlp_command(ytdlp);
    cmd.args(["-j", "--no-playlist", "--no-warnings"]).args(extra);
    cmd.arg(format!("https://www.youtube.com/watch?v={video_id}"));
    let out = tokio::time::timeout(std::time::Duration::from_secs(45), cmd.output())
        .await
        .map_err(|_| anyhow!("获取视频地址超时"))?
        .context("无法启动 yt-dlp")?;
    let info: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        anyhow!(
            "无法获取视频地址：{}",
            String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("").chars().take(200).collect::<String>()
        )
    })?;
    let duration = info["duration"].as_f64().filter(|&d| d.is_finite() && d > 0.0);
    let url = pick_playable_stream_url(&info).ok_or_else(|| anyhow!("这个视频没有可直接播放的格式"))?;
    Ok(StreamInfo { url, duration })
}

fn collect_ytdlp_tracks(
    obj: Option<&serde_json::Map<String, serde_json::Value>>,
    auto: bool,
    out: &mut Vec<crate::youtube::Track>,
) {
    let Some(map) = obj else { return };
    for (lang, list) in map {
        if lang == "live_chat" {
            continue;
        }
        let Some(entries) = list.as_array() else { continue };
        let clean_lang = if auto {
            lang.strip_suffix("-orig").unwrap_or(lang)
        } else {
            lang.as_str()
        };
        let mut best: Option<(u8, String)> = None;
        for item in entries {
            let Some(url) = item["url"].as_str() else { continue };
            if url.contains("exp=xpe") || (auto && url.contains("tlang=")) {
                continue;
            }
            let rank = match item["ext"].as_str().unwrap_or("") {
                "json3" => 4,
                "vtt" => 3,
                "srv3" => 2,
                "srt" => 1,
                _ => 0,
            };
            if rank == 0 {
                continue;
            }
            if best.as_ref().is_none_or(|(r, _)| rank > *r) {
                best = Some((rank, url.to_string()));
            }
        }
        if let Some((_, url)) = best {
            out.push(crate::youtube::Track {
                base_url: url,
                language: clean_lang.to_string(),
                auto,
            });
        }
    }
}

pub fn parse_ytdlp_video_info(v: &serde_json::Value) -> Result<crate::youtube::VideoInfo> {
    let title = v["title"].as_str().unwrap_or("").trim().to_string();
    if title.is_empty() {
        return Err(anyhow!("YouTube 没有返回视频信息"));
    }
    let author = v["channel"]
        .as_str()
        .or_else(|| v["uploader"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let duration = v["duration"].as_f64().filter(|&d| d.is_finite() && d > 0.0);
    let published = v["upload_date"]
        .as_str()
        .and_then(|s| {
            let trimmed = s.trim();
            if trimmed.len() == 8 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
                let iso = format!("{}-{}-{}", &trimmed[0..4], &trimmed[4..6], &trimmed[6..8]);
                crate::youtube::parse_youtube_date(&iso)
            } else {
                None
            }
        });
    let description = v["description"].as_str().unwrap_or("").to_string();
    let original_language = v["language"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut tracks = Vec::new();
    collect_ytdlp_tracks(v["subtitles"].as_object(), false, &mut tracks);
    collect_ytdlp_tracks(v["automatic_captions"].as_object(), true, &mut tracks);
    Ok(crate::youtube::VideoInfo {
        title,
        author,
        duration,
        published,
        description,
        tracks,
        original_language,
        player_ok: true,
    })
}

async fn youtube_video_info_once(ytdlp: &Path, video_id: &str, extra: &[String]) -> Result<crate::youtube::VideoInfo> {
    warm_ytdlp(ytdlp).await;
    let mut cmd = ytdlp_command(ytdlp);
    cmd.args(["-j", "--no-playlist", "--no-warnings", "--skip-download"]).args(extra);
    cmd.arg(format!("https://www.youtube.com/watch?v={video_id}"));
    let out = tokio::time::timeout(std::time::Duration::from_secs(45), cmd.output())
        .await
        .map_err(|_| anyhow!("获取视频信息超时"))?
        .context("无法启动 yt-dlp")?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        let reason = String::from_utf8_lossy(&out.stderr)
            .lines()
            .last()
            .unwrap_or("")
            .chars()
            .take(200)
            .collect::<String>();
        anyhow!("YouTube 无法访问该视频：{reason}")
    })?;
    parse_ytdlp_video_info(&v)
}

pub async fn youtube_video_info(
    data: &Path,
    ytdlp: &Path,
    video_id: &str,
    yt_login: Option<Arc<dyn crate::YtLoginBridge>>,
) -> Result<crate::youtube::VideoInfo> {
    with_bot_fallback(data, yt_login, |extra| async move {
        youtube_video_info_once(ytdlp, video_id, &extra).await
    })
    .await
}

#[cfg(test)]
mod cookies_tests {
    use super::*;

    #[test]
    fn saves_checks_and_clears_cookies() {
        let dir = std::env::temp_dir().join(format!("pdesk-ck-{}", uuid::Uuid::new_v4()));
        assert!(!has_cookies(&dir));
        assert!(save_cookies(&dir, "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\n").unwrap());
        assert!(has_cookies(&dir));
        assert!(!save_cookies(&dir, "   ").unwrap());
        assert!(!has_cookies(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_cookie_file_is_removed_on_drop() {
        let path = write_temp_cookie_file("# Netscape HTTP Cookie File\n.youtube.com\tTRUE\n").unwrap();
        assert!(path.is_file());
        let guard = TempCookieFile(path.clone());
        drop(guard);
        assert!(!path.exists());
    }

    #[test]
    fn parses_ytdlp_atom_release_tag() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <link rel="alternate" type="text/html" href="https://github.com/yt-dlp/yt-dlp/releases/tag/2026.11.23"/>
    <title>yt-dlp 2026.11.23</title>
  </entry>
</feed>"#;
        assert_eq!(parse_ytdlp_atom_tag(xml).as_deref(), Some("2026.11.23"));
    }

    #[test]
    fn picks_best_muxed_https_stream_and_recognizes_challenge_errors() {
        let info = serde_json::json!({
            "formats": [
                {"format_id": "137", "ext": "mp4", "protocol": "https", "vcodec": "avc1", "acodec": "none", "height": 1080, "url": "https://v.only"},
                {"format_id": "22", "ext": "mp4", "protocol": "https", "vcodec": "avc1", "acodec": "mp4a", "height": 720, "url": "https://muxed.720"},
                {"format_id": "18", "ext": "mp4", "protocol": "https", "vcodec": "avc1", "acodec": "mp4a", "height": 360, "url": "https://muxed.360"}
            ]
        });
        assert_eq!(pick_playable_stream_url(&info).as_deref(), Some("https://muxed.720"));
        let empty = serde_json::json!({"formats": [{"format_id": "137", "ext": "mp4", "protocol": "https", "vcodec": "avc1", "acodec": "none", "url": "https://v.only"}]});
        assert_eq!(pick_playable_stream_url(&empty), None);
        assert!(is_format_or_challenge_error("这个视频没有可直接播放的格式"));
        assert!(is_format_or_challenge_error("WARNING: n challenge solving failed"));
        assert!(!is_format_or_challenge_error("已取消"));
    }

    #[test]
    fn parses_ytdlp_video_info_and_tracks() {
        let v = serde_json::json!({
            "title": "Demo Talk",
            "channel": "Demo Channel",
            "duration": 612.0,
            "upload_date": "20261129",
            "description": "Summary",
            "language": "en",
            "subtitles": {
                "en": [
                    {"ext": "srt", "url": "https://sub.example/en.srt"},
                    {"ext": "json3", "url": "https://sub.example/en.json3"}
                ]
            },
            "automatic_captions": {
                "zh-Hans": [
                    {"ext": "vtt", "url": "https://sub.example/zh.vtt&tlang=zh"}
                ]
            }
        });
        let info = parse_ytdlp_video_info(&v).unwrap();
        assert_eq!(info.title, "Demo Talk");
        assert_eq!(info.author, "Demo Channel");
        assert_eq!(info.duration, Some(612.0));
        assert!(info.published.is_some());
        assert_eq!(info.original_language.as_deref(), Some("en"));
        assert_eq!(info.tracks.len(), 1);
        assert_eq!(info.tracks[0].base_url, "https://sub.example/en.json3");
    }
}
