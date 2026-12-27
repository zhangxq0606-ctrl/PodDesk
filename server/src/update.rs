//! Lightweight in-app update checker backed by GitHub Releases (no auto-overwrite or private server).
use crate::net;
use anyhow::{anyhow, Context, Result};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const RELEASES_API: &str = "https://api.github.com/repos/zhangxq0606-ctrl/PodDesk/releases?per_page=10";
const RELEASES_ATOM: &str = "https://github.com/zhangxq0606-ctrl/PodDesk/releases.atom";
const RELEASES_PAGE: &str = "https://github.com/zhangxq0606-ctrl/PodDesk/releases";
const DOWNLOAD_BASE: &str = "https://github.com/zhangxq0606-ctrl/PodDesk/releases/download";
const WEBSITE_DL_BASE: &str = "https://poddesk.captainxq.me/dl";
const CACHE_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub tag_name: String,
    pub title: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub prerelease: bool,
    pub release_url: String,
    pub download_url: String,
    pub mirror_download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub platform: String,
    pub checked_at: i64,
}

static CACHE: Lazy<Mutex<Option<(Instant, UpdateInfo)>>> = Lazy::new(|| Mutex::new(None));
static HTML_TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]+>").unwrap());

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn platform_target(os: &str, arch: &str) -> (String, Option<&'static str>) {
    match (os, arch) {
        ("windows", "x86_64") => ("windows-x64".to_string(), Some("_x64-setup.exe")),
        ("macos", "aarch64") => ("macos-arm64".to_string(), Some("_aarch64.dmg")),
        _ => (format!("{os}-{arch}"), None),
    }
}

pub fn current_platform() -> (String, Option<&'static str>) {
    platform_target(std::env::consts::OS, std::env::consts::ARCH)
}

fn empty_update_info(current: &str, platform: String, now_ms: i64) -> UpdateInfo {
    UpdateInfo {
        current_version: current.to_string(),
        latest_version: current.to_string(),
        has_update: false,
        tag_name: format!("v{current}"),
        title: String::new(),
        notes: String::new(),
        published_at: None,
        prerelease: false,
        release_url: RELEASES_PAGE.to_string(),
        download_url: RELEASES_PAGE.to_string(),
        mirror_download_url: None,
        asset_name: None,
        asset_size: None,
        platform,
        checked_at: now_ms,
    }
}

pub fn pick_latest_release<'a>(releases: &'a [Value], current: &str, os: &str, arch: &str, now_ms: i64) -> UpdateInfo {
    let cur_sem = parse_semver(current).unwrap_or((0, 0, 0));
    let (platform, asset_suffix) = platform_target(os, arch);

    let best = releases
        .iter()
        .filter(|r| r["draft"].as_bool() != Some(true))
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let sem = parse_semver(tag)?;
            Some((sem, r))
        })
        .max_by_key(|(sem, _)| *sem);

    let Some((latest_sem, rel)) = best else {
        return empty_update_info(current, platform, now_ms);
    };

    let tag_name = rel["tag_name"].as_str().unwrap_or_default().to_string();
    let latest_version = format!("{}.{}.{}", latest_sem.0, latest_sem.1, latest_sem.2);
    let release_url = rel["html_url"].as_str().unwrap_or(RELEASES_PAGE).to_string();
    let asset = asset_suffix.and_then(|sfx| {
        rel["assets"].as_array().and_then(|arr| {
            arr.iter().find(|a| {
                a["name"].as_str().is_some_and(|n| n.ends_with(sfx))
                    && a["state"].as_str().is_none_or(|st| st == "uploaded")
            })
        })
    });

    let asset_name = asset.and_then(|a| a["name"].as_str()).map(str::to_string);
    let asset_size = asset.and_then(|a| a["size"].as_u64());
    let direct_url = asset
        .and_then(|a| a["browser_download_url"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| release_url.clone());

    let mirror_download_url = asset
        .and_then(|a| a["browser_download_url"].as_str())
        .and_then(|orig| net::github_release_urls(orig).into_iter().find(|u| u != orig));

    UpdateInfo {
        current_version: current.to_string(),
        latest_version,
        has_update: latest_sem > cur_sem,
        tag_name,
        title: rel["name"].as_str().unwrap_or_default().trim().to_string(),
        notes: rel["body"].as_str().unwrap_or_default().trim().to_string(),
        published_at: rel["published_at"].as_str().map(str::to_string),
        prerelease: rel["prerelease"].as_bool().unwrap_or(false),
        release_url,
        download_url: direct_url,
        mirror_download_url,
        asset_name,
        asset_size,
        platform,
        checked_at: now_ms,
    }
}

fn atom_html_to_markdown(raw: &str) -> String {
    let text = raw
        .replace("<h3>", "\n### ")
        .replace("</h3>", "\n")
        .replace("<h4>", "\n#### ")
        .replace("</h4>", "\n")
        .replace("<li>", "- ")
        .replace("</li>", "\n")
        .replace("</p>", "\n\n")
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<strong>", "**")
        .replace("</strong>", "**")
        .replace("<code>", "`")
        .replace("</code>", "`");

    let stripped = HTML_TAG_RE.replace_all(&text, "");
    let unescaped = stripped
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    let mut out = Vec::new();
    let mut prev_blank = true;
    for line in unescaped.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !prev_blank {
                out.push(String::new());
                prev_blank = true;
            }
        } else {
            out.push(trimmed.to_string());
            prev_blank = false;
        }
    }
    out.join("\n").trim().to_string()
}

pub fn parse_atom_releases(xml: &str, current: &str, os: &str, arch: &str, now_ms: i64) -> Result<UpdateInfo> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| anyhow!("解析更新订阅失败：{e}"))?;
    let cur_sem = parse_semver(current).unwrap_or((0, 0, 0));
    let (platform, asset_suffix) = platform_target(os, arch);

    let best = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "entry")
        .filter_map(|entry| {
            let link = entry
                .children()
                .find(|c| {
                    c.is_element()
                        && c.tag_name().name() == "link"
                        && c.attribute("rel").is_none_or(|r| r == "alternate")
                })
                .and_then(|c| c.attribute("href"))
                .unwrap_or(RELEASES_PAGE)
                .to_string();
            let id = entry
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == "id")
                .and_then(|c| c.text())
                .unwrap_or_default();
            let tag = link
                .split("/releases/tag/")
                .nth(1)
                .or_else(|| id.rsplit('/').next())
                .unwrap_or_default()
                .trim()
                .to_string();
            let sem = parse_semver(&tag)?;
            let title = entry
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == "title")
                .and_then(|c| c.text())
                .unwrap_or_default()
                .trim()
                .to_string();
            let updated = entry
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == "updated")
                .and_then(|c| c.text())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let notes = entry
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == "content")
                .and_then(|c| c.text())
                .map(atom_html_to_markdown)
                .unwrap_or_default();
            Some((sem, tag, link, title, updated, notes))
        })
        .max_by_key(|(sem, ..)| *sem);

    let Some((latest_sem, tag_name, release_url, title, published_at, notes)) = best else {
        return Ok(empty_update_info(current, platform, now_ms));
    };

    let latest_version = format!("{}.{}.{}", latest_sem.0, latest_sem.1, latest_sem.2);
    let asset_name = asset_suffix.map(|sfx| format!("PodDesk_{latest_version}{sfx}"));
    let direct_url = asset_name
        .as_ref()
        .map(|name| format!("{DOWNLOAD_BASE}/{tag_name}/{name}"))
        .unwrap_or_else(|| release_url.clone());
    let mirror_download_url = asset_name
        .as_ref()
        .and_then(|_| net::github_release_urls(&direct_url).into_iter().find(|u| u != &direct_url));

    Ok(UpdateInfo {
        current_version: current.to_string(),
        latest_version,
        has_update: latest_sem > cur_sem,
        tag_name,
        prerelease: title.contains("内测") || title.to_ascii_lowercase().contains("beta"),
        title,
        notes,
        published_at,
        release_url,
        download_url: direct_url,
        mirror_download_url,
        asset_name,
        asset_size: None,
        platform,
        checked_at: now_ms,
    })
}

async fn fetch_via_api(current: &str, os: &str, arch: &str, now_ms: i64) -> Result<UpdateInfo> {
    let res = tokio::time::timeout(
        Duration::from_secs(8),
        net::client()
            .get(RELEASES_API)
            .header("User-Agent", "podcast-desk")
            .header("Accept", "application/vnd.github+json")
            .send(),
    )
    .await
    .map_err(|_| anyhow!("请求 GitHub API 超时"))?
    .map_err(net::describe)?;

    if !res.status().is_success() {
        let code = res.status().as_u16();
        if code == 403 || code == 429 {
            return Err(anyhow!("GitHub API 限流（HTTP {code}）"));
        }
        return Err(anyhow!("GitHub API 返回 HTTP {code}"));
    }

    let payload: Value = res.json().await.map_err(|e| anyhow!("解析更新信息失败：{e}"))?;
    let releases = payload.as_array().ok_or_else(|| anyhow!("更新信息格式异常"))?;
    Ok(pick_latest_release(releases, current, os, arch, now_ms))
}

async fn fetch_atom_url(url: &str, current: &str, os: &str, arch: &str, now_ms: i64) -> Result<UpdateInfo> {
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        net::client()
            .get(url)
            .header("User-Agent", "podcast-desk")
            .header("Accept", "application/atom+xml,application/xml,text/xml")
            .send(),
    )
    .await
    .map_err(|_| anyhow!("请求更新订阅超时"))?
    .map_err(net::describe)?;
    if !resp.status().is_success() {
        return Err(anyhow!("GitHub 更新页返回 HTTP {}", resp.status().as_u16()));
    }
    let xml = resp.text().await.map_err(|e| anyhow!("读取更新订阅失败：{e}"))?;
    parse_atom_releases(&xml, current, os, arch, now_ms)
}

async fn fetch_via_atom(current: &str, os: &str, arch: &str, now_ms: i64) -> Result<UpdateInfo> {
    let urls = net::github_release_urls(RELEASES_ATOM);
    let (mirrors, direct): (Vec<String>, Vec<String>) =
        if net::effective_proxy().is_empty() && net::github_mirror().is_empty() {
            urls.into_iter().partition(|u| !u.starts_with("https://github.com/"))
        } else {
            (Vec::new(), urls)
        };
    let mut last_err = anyhow!("无法访问发布订阅");
    if !mirrors.is_empty() {
        // Domestic no-proxy users: probe public mirrors concurrently first so a
        // blocked github.com never adds an extra timeout.
        let results = futures_util::future::join_all(
            mirrors.iter().map(|u| fetch_atom_url(u, current, os, arch, now_ms)),
        )
        .await;
        for r in results {
            match r {
                Ok(info) => return Ok(info),
                Err(e) => last_err = e,
            }
        }
    }
    for url in direct {
        match fetch_atom_url(&url, current, os, arch, now_ms).await {
            Ok(info) => return Ok(info),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

pub async fn check(force: bool) -> Result<UpdateInfo> {
    if !force {
        let guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, info)) = guard.as_ref() {
            if at.elapsed() < CACHE_TTL {
                return Ok(info.clone());
            }
        }
    }

    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let current = env!("CARGO_PKG_VERSION");
    let now_ms = crate::model::now_ms();

    let domestic_no_proxy = net::effective_proxy().is_empty() && net::github_mirror().is_empty();
    let info = if domestic_no_proxy {
        match fetch_via_atom(current, os, arch, now_ms).await {
            Ok(info) => info,
            Err(atom_err) => match fetch_via_api(current, os, arch, now_ms).await {
                Ok(info) => info,
                Err(api_err) => return Err(anyhow!("检查更新失败：{atom_err}；备用通道也失败：{api_err}")),
            },
        }
    } else {
        match fetch_via_api(current, os, arch, now_ms).await {
            Ok(info) => info,
            Err(api_err) => match fetch_via_atom(current, os, arch, now_ms).await {
                Ok(info) => info,
                Err(atom_err) => return Err(anyhow!("检查更新失败：{api_err}；备用通道也失败：{atom_err}")),
            },
        }
    };

    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), info.clone()));
    Ok(info)
}

#[derive(Clone, Debug)]
pub struct DownloadedUpdate {
    pub file_name: String,
    pub path: PathBuf,
    pub size: u64,
}

pub fn update_asset_urls(tag: &str, file_name: &str, has_proxy: bool, custom_mirror: &str) -> Vec<String> {
    let github_url = format!("{DOWNLOAD_BASE}/{tag}/{file_name}");
    let website_url = format!("{WEBSITE_DL_BASE}/{tag}/{file_name}");
    let mut urls = Vec::new();
    let mut push_unique = |u: String| {
        if !urls.contains(&u) {
            urls.push(u);
        }
    };
    let custom = custom_mirror.trim().trim_end_matches('/');
    if !custom.is_empty() {
        push_unique(format!("{custom}/{github_url}"));
    }
    if has_proxy {
        push_unique(github_url.clone());
        push_unique(website_url);
        for m in net::PUBLIC_GITHUB_MIRRORS {
            push_unique(format!("{m}/{github_url}"));
        }
    } else {
        push_unique(website_url);
        for m in net::PUBLIC_GITHUB_MIRRORS {
            push_unique(format!("{m}/{github_url}"));
        }
        push_unique(github_url);
    }
    urls
}

pub fn parse_sha256_entry(sums_text: &str, file_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        if name.trim_start_matches('*') == file_name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn sha256_file_blocking(path: &Path) -> Result<(String, u64)> {
    let mut file = std::fs::File::open(path).with_context(|| format!("无法读取安装包 {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((hex::encode(hasher.finalize()), size))
}

pub(crate) fn reconcile_sha256_observations(observations: &[(&str, std::result::Result<String, String>)]) -> Result<String> {
    let mut first: Option<(&str, String)> = None;
    let mut last_err: Option<String> = None;
    for (url, res) in observations {
        match res {
            Ok(hash) => match &first {
                None => first = Some((*url, hash.clone())),
                Some((_, agreed)) if hash.eq_ignore_ascii_case(agreed) => {}
                Some((first_url, agreed)) => {
                    return Err(anyhow!(
                        "校验清单不一致：{url} 给出 {hash}，而 {first_url} 给出 {agreed}。\
                         下载已中止，请稍后重试或到 GitHub Releases 页面手动核对。"
                    ));
                }
            },
            Err(e) => last_err = Some(e.clone()),
        }
    }
    match first {
        Some((_, h)) => Ok(h),
        None => Err(anyhow!("{}", last_err.unwrap_or_else(|| "无法获取校验清单".into()))),
    }
}

async fn fetch_sha256_one(url: &str, file_name: &str) -> std::result::Result<String, String> {
    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        net::client().get(url).header("User-Agent", "podcast-desk").send(),
    )
    .await;
    match resp {
        Ok(Ok(r)) if r.status().is_success() => match r.text().await {
            Ok(text) => parse_sha256_entry(&text, file_name)
                .ok_or_else(|| format!("校验清单中未找到 {file_name}")),
            Err(e) => Err(format!("读取校验清单失败：{e}")),
        },
        Ok(Ok(r)) => Err(format!("校验清单返回 HTTP {}", r.status().as_u16())),
        Ok(Err(e)) => Err(net::describe(e).to_string()),
        Err(_) => Err("请求校验清单超时".into()),
    }
}

async fn fetch_sha256_for_asset(tag: &str, file_name: &str, has_proxy: bool, custom_mirror: &str) -> Result<String> {
    let urls = update_asset_urls(tag, "SHA256SUMS.txt", has_proxy, custom_mirror);
    let results = futures_util::future::join_all(urls.iter().map(|u| fetch_sha256_one(u, file_name))).await;
    let obs: Vec<(&str, std::result::Result<String, String>)> =
        urls.iter().map(String::as_str).zip(results).collect();
    reconcile_sha256_observations(&obs)
}

async fn cleanup_stale_updates(dir: &Path, keep_file: &str) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != keep_file && !name.ends_with(".staging") {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}

pub async fn download_verified_update(
    data_dir: &Path,
    requested_tag: Option<&str>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&str, u64, Option<u64>),
) -> Result<DownloadedUpdate> {
    on_progress("正在确认最新版本信息...", 0, None);
    let tag = match requested_tag.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let sem = parse_semver(raw).ok_or_else(|| anyhow!("无效的版本号：{raw}"))?;
            format!("v{}.{}.{}", sem.0, sem.1, sem.2)
        }
        None => check(false).await?.tag_name,
    };
    let sem = parse_semver(&tag).ok_or_else(|| anyhow!("无效的发布标签：{tag}"))?;
    let ver = format!("{}.{}.{}", sem.0, sem.1, sem.2);
    let (_, asset_suffix) = current_platform();
    let suffix = asset_suffix.ok_or_else(|| anyhow!("当前系统暂不支持应用内下载安装包，请前往 GitHub Releases"))?;
    let file_name = format!("PodDesk_{ver}{suffix}");

    let updates_dir = data_dir.join("updates");
    tokio::fs::create_dir_all(&updates_dir).await?;
    cleanup_stale_updates(&updates_dir, &file_name).await;

    let has_proxy = !net::effective_proxy().is_empty();
    let custom_mirror = net::github_mirror();
    on_progress("正在获取安全校验信息...", 0, None);
    let expected_hash = fetch_sha256_for_asset(&tag, &file_name, has_proxy, &custom_mirror).await?;

    let dest = updates_dir.join(&file_name);
    if dest.is_file() {
        let dest_check = dest.clone();
        if let Ok((got, size)) = tokio::task::spawn_blocking(move || sha256_file_blocking(&dest_check)).await? {
            if got == expected_hash {
                on_progress("本地安装包校验已通过", size, Some(size));
                return Ok(DownloadedUpdate {
                    file_name,
                    path: dest,
                    size,
                });
            }
        }
        let _ = tokio::fs::remove_file(&dest).await;
    }

    let staging = updates_dir.join(format!("{file_name}.{}.staging", uuid::Uuid::new_v4()));
    let urls = update_asset_urls(&tag, &file_name, has_proxy, &custom_mirror);
    on_progress("正在连接下载通道...", 0, None);
    if let Err(e) = crate::asr::download_from_candidates(&urls, &staging, cancel, |rec, tot| {
        on_progress("正在下载安装包...", rec, tot);
    })
    .await
    {
        let _ = tokio::fs::remove_file(&staging).await;
        return Err(e);
    }

    on_progress("正在校验安装包完整性...", 0, None);
    let staging_check = staging.clone();
    let (got_hash, size) = tokio::task::spawn_blocking(move || sha256_file_blocking(&staging_check)).await??;
    if got_hash != expected_hash {
        let _ = tokio::fs::remove_file(&staging).await;
        return Err(anyhow!("安装包 SHA-256 校验未通过，已自动删除，请重试"));
    }
    tokio::fs::rename(&staging, &dest).await?;
    Ok(DownloadedUpdate {
        file_name,
        path: dest,
        size,
    })
}

pub fn resolve_install_path(data_dir: &Path, file_name: &str, os: &str, arch: &str) -> Result<PathBuf> {
    let trimmed = file_name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(anyhow!("非法的安装包文件名"));
    }
    let (_, asset_suffix) = platform_target(os, arch);
    let suffix = asset_suffix.ok_or_else(|| anyhow!("当前平台暂不支持自动打开安装包"))?;
    if !trimmed.starts_with("PodDesk_") || !trimmed.ends_with(suffix) {
        return Err(anyhow!("安装包与当前系统平台不匹配"));
    }
    let path = data_dir.join("updates").join(trimmed);
    if !path.is_file() {
        return Err(anyhow!("未找到已下载的安装包，请先重新下载"));
    }
    Ok(path)
}

pub fn launch_installer(path: &Path) -> Result<bool> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new(path)
            .spawn()
            .with_context(|| format!("无法启动安装程序 {}", path.display()))?;
        return Ok(true);
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .with_context(|| format!("无法打开磁盘镜像 {}", path.display()))?;
        return Ok(false);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = path;
        Err(anyhow!("当前平台暂不支持自动拉起安装包"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_semver_tags() {
        assert_eq!(parse_semver("v0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_semver("0.1.1"), Some((0, 1, 1)));
        assert_eq!(parse_semver("V1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("invalid"), None);
        assert_eq!(parse_semver("v1.2"), None);
    }

    #[test]
    fn picks_highest_non_draft_release_and_platform_asset() {
        let releases = vec![
            json!({
                "tag_name": "v9.9.9",
                "draft": true,
                "prerelease": true,
                "html_url": "https://github.com/zhangxq0606-ctrl/PodDesk/releases/tag/draft",
                "assets": []
            }),
            json!({
                "tag_name": "v0.1.0",
                "draft": false,
                "prerelease": true,
                "name": "PodDesk v0.1.0",
                "html_url": "https://github.com/zhangxq0606-ctrl/PodDesk/releases/tag/v0.1.0",
                "assets": []
            }),
            json!({
                "tag_name": "v0.3.0",
                "draft": false,
                "prerelease": true,
                "name": "PodDesk v0.3.0",
                "body": "- New feature",
                "published_at": "2026-11-25T10:00:00Z",
                "html_url": "https://github.com/zhangxq0606-ctrl/PodDesk/releases/tag/v0.3.0",
                "assets": [
                    {
                        "name": "PodDesk_0.3.0_x64-setup.exe",
                        "size": 6500000,
                        "state": "uploaded",
                        "browser_download_url": "https://github.com/zhangxq0606-ctrl/PodDesk/releases/download/v0.3.0/PodDesk_0.3.0_x64-setup.exe"
                    },
                    {
                        "name": "PodDesk_0.3.0_aarch64.dmg",
                        "size": 8700000,
                        "state": "uploaded",
                        "browser_download_url": "https://github.com/zhangxq0606-ctrl/PodDesk/releases/download/v0.3.0/PodDesk_0.3.0_aarch64.dmg"
                    }
                ]
            }),
        ];

        let win = pick_latest_release(&releases, "0.2.0", "windows", "x86_64", 123);
        assert!(win.has_update);
        assert_eq!(win.latest_version, "0.3.0");
        assert_eq!(win.platform, "windows-x64");
        assert_eq!(win.asset_name.as_deref(), Some("PodDesk_0.3.0_x64-setup.exe"));
        assert!(win.mirror_download_url.is_some());

        let mac = pick_latest_release(&releases, "0.3.0", "macos", "aarch64", 123);
        assert!(!mac.has_update);
        assert_eq!(mac.platform, "macos-arm64");
        assert_eq!(mac.asset_name.as_deref(), Some("PodDesk_0.3.0_aarch64.dmg"));
    }

    #[test]
    fn parses_atom_feed_and_builds_platform_download_urls() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>tag:github.com,2008:Repository/1468344039/v0.2.3</id>
    <updated>2026-11-26T08:16:14Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/zhangxq0606-ctrl/PodDesk/releases/tag/v0.2.3"/>
    <title>PodDesk v0.2.3 (内测版)</title>
    <content type="html">&lt;h3&gt;改进&lt;/h3&gt;&lt;ul&gt;&lt;li&gt;&lt;strong&gt;更快&lt;/strong&gt;：支持 &lt;code&gt;Atom&lt;/code&gt; 回退&lt;/li&gt;&lt;/ul&gt;</content>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/1468344039/v0.2.2</id>
    <updated>2026-11-25T11:01:39Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/zhangxq0606-ctrl/PodDesk/releases/tag/v0.2.2"/>
    <title>PodDesk v0.2.2 (内测版)</title>
    <content type="html">&lt;p&gt;Old release&lt;/p&gt;</content>
  </entry>
</feed>"#;

        let win = parse_atom_releases(xml, "0.2.2", "windows", "x86_64", 456).unwrap();
        assert!(win.has_update);
        assert_eq!(win.latest_version, "0.2.3");
        assert_eq!(win.tag_name, "v0.2.3");
        assert_eq!(win.title, "PodDesk v0.2.3 (内测版)");
        assert!(win.prerelease);
        assert_eq!(
            win.download_url,
            "https://github.com/zhangxq0606-ctrl/PodDesk/releases/download/v0.2.3/PodDesk_0.2.3_x64-setup.exe"
        );
        assert!(win.mirror_download_url.is_some());
        assert_eq!(win.asset_name.as_deref(), Some("PodDesk_0.2.3_x64-setup.exe"));
        assert!(win.notes.contains("### 改进"));
        assert!(win.notes.contains("- **更快**：支持 `Atom` 回退"));

        let same = parse_atom_releases(xml, "0.2.3", "macos", "aarch64", 456).unwrap();
        assert!(!same.has_update);
        assert_eq!(same.asset_name.as_deref(), Some("PodDesk_0.2.3_aarch64.dmg"));
    }

    #[test]
    fn builds_domestic_first_or_proxy_first_update_urls_and_parses_sha256() {
        let no_proxy = update_asset_urls("v0.3.1", "PodDesk_0.3.1_x64-setup.exe", false, "");
        assert_eq!(
            no_proxy[0],
            "https://poddesk.captainxq.me/dl/v0.3.1/PodDesk_0.3.1_x64-setup.exe"
        );
        assert!(no_proxy[1].starts_with("https://gh-proxy.com/"));
        assert!(!no_proxy.iter().any(|u| u.contains("ghfast.top")));
        assert!(no_proxy.last().unwrap().starts_with("https://github.com/"));

        let with_proxy = update_asset_urls("v0.3.1", "PodDesk_0.3.1_x64-setup.exe", true, "");
        assert!(with_proxy[0].starts_with("https://github.com/"));
        assert_eq!(
            with_proxy[1],
            "https://poddesk.captainxq.me/dl/v0.3.1/PodDesk_0.3.1_x64-setup.exe"
        );

        let with_custom = update_asset_urls("v0.3.1", "PodDesk_0.3.1_x64-setup.exe", false, "https://m.example.com/");
        assert_eq!(
            with_custom[0],
            "https://m.example.com/https://github.com/zhangxq0606-ctrl/PodDesk/releases/download/v0.3.1/PodDesk_0.3.1_x64-setup.exe"
        );

        let sums = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789 *PodDesk_0.3.1_x64-setup.exe\n\
                    0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  PodDesk_0.3.1_aarch64.dmg\n";
        assert_eq!(
            parse_sha256_entry(sums, "PodDesk_0.3.1_x64-setup.exe").as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        assert_eq!(
            parse_sha256_entry(sums, "PodDesk_0.3.1_aarch64.dmg").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256_entry(sums, "other.exe"), None);
    }

    #[test]
    fn validates_install_paths_strictly() {
        let dir = std::env::temp_dir().join(format!("pdesk-upd-test-{}", uuid::Uuid::new_v4()));
        let updates = dir.join("updates");
        std::fs::create_dir_all(&updates).unwrap();
        let file = updates.join("PodDesk_0.3.1_x64-setup.exe");
        std::fs::write(&file, b"stub").unwrap();

        assert!(resolve_install_path(&dir, "../evil.exe", "windows", "x86_64").is_err());
        assert!(resolve_install_path(&dir, "PodDesk_0.3.1_aarch64.dmg", "windows", "x86_64").is_err());
        assert!(resolve_install_path(&dir, "missing.exe", "windows", "x86_64").is_err());
        assert_eq!(
            resolve_install_path(&dir, "PodDesk_0.3.1_x64-setup.exe", "windows", "x86_64").unwrap(),
            file
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconciles_concurrent_checksum_observations_and_rejects_conflicts() {
        let h1 = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789".to_string();
        let h2 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string();
        // Tolerates unreachable channels as long as reachable channels agree.
        let ok = reconcile_sha256_observations(&[
            ("https://poddesk.captainxq.me/sums", Ok(h1.clone())),
            ("https://gh-proxy.com/sums", Ok(h1.to_ascii_uppercase())),
            ("https://github.com/sums", Err("请求校验清单超时".into())),
        ])
        .unwrap();
        assert_eq!(ok, h1);

        // Any mismatch across reachable channels fails closed immediately.
        let conflict = reconcile_sha256_observations(&[
            ("https://poddesk.captainxq.me/sums", Ok(h1)),
            ("https://gh-proxy.com/sums", Ok(h2)),
        ])
        .unwrap_err()
        .to_string();
        assert!(conflict.contains("校验清单不一致"));
    }
}
