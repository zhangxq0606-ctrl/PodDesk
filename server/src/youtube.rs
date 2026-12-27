//! YouTube captions via InnerTube mobile player clients, plus channel/playlist page parsing & pagination.
use crate::model::{now_ms, Segment};
use crate::net;
use crate::transcript;
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const CLIENTS: &[(&str, &str, Option<u32>)] = &[
    ("ANDROID", "20.10.38", Some(34)),
    ("IOS", "20.10.3", None),
    ("ANDROID_VR", "1.60.19", Some(32)),
];

fn client_headers(name: &str, version: &str) -> Option<(&'static str, String)> {
    match name {
        "ANDROID" => Some(("3", format!("com.google.android.youtube/{version} (Linux; U; Android 14) gzip"))),
        "IOS" => Some(("5", format!("com.google.ios.youtube/{version} (iPhone16,2; U; CPU iOS 17_5_1 like Mac OS X;)"))),
        "ANDROID_VR" => Some(("28", format!("com.google.android.apps.youtube.vr.oculus/{version} (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip"))),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct Track {
    pub base_url: String,
    pub language: String,
    pub auto: bool,
}

#[derive(Clone)]
pub struct VideoInfo {
    pub title: String,
    pub author: String,
    pub duration: Option<f64>,
    pub published: Option<i64>,
    pub description: String,
    pub tracks: Vec<Track>,
    pub original_language: Option<String>,
    pub player_ok: bool,
}

pub fn parse_youtube_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(dt.timestamp_millis());
    }
    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    Some(d.and_hms_opt(12, 0, 0)?.and_utc().timestamp_millis())
}

fn published_of(player: &Value) -> Option<i64> {
    let mf = &player["microformat"]["playerMicroformatRenderer"];
    mf["publishDate"]
        .as_str()
        .and_then(parse_youtube_date)
        .or_else(|| mf["uploadDate"].as_str().and_then(parse_youtube_date))
}

async fn fetch_watch_publish_date(video_id: &str) -> Option<i64> {
    let url = format!("https://www.youtube.com/watch?v={video_id}");
    let html = tokio::time::timeout(Duration::from_secs(6), async {
        let res = net::client()
            .get(url)
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        res.text().await.ok()
    })
    .await
    .ok()
    .flatten()?;
    for pat in [
        r#""publishDate"\s*:\s*"([^"]+)""#,
        r#""uploadDate"\s*:\s*"([^"]+)""#,
        r#"itemprop="datePublished"\s+content="([^"]+)""#,
    ] {
        if let Some(c) = regex::Regex::new(pat).ok()?.captures(&html) {
            if let Some(ts) = parse_youtube_date(&c[1]) {
                return Some(ts);
            }
        }
    }
    None
}

/// Lightweight lookup of an episode's exact publish date (`WEB` client includes `microformat.publishDate`
/// even without stream playback tokens; falls back to watch HTML if missing).
pub async fn fetch_publish_date(video_id: &str) -> Option<i64> {
    let body = json!({
        "context": {
            "client": {
                "clientName": "WEB",
                "clientVersion": "2.20250101.00.00",
                "hl": "en",
                "gl": "US"
            }
        },
        "videoId": video_id,
        "contentCheckOk": true,
        "racyCheckOk": true
    });
    if let Ok(Some(ts)) = tokio::time::timeout(Duration::from_secs(6), async {
        let res = net::client()
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .timeout(Duration::from_secs(6))
            .json(&body)
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        let player = res.json::<Value>().await.ok()?;
        published_of(&player)
    })
    .await
    {
        return Some(ts);
    }
    fetch_watch_publish_date(video_id).await
}

fn original_language(player: &Value) -> Option<String> {
    let mut found = std::collections::BTreeSet::new();
    for key in ["formats", "adaptiveFormats"] {
        for f in player["streamingData"][key].as_array().into_iter().flatten() {
            let a = &f["audioTrack"];
            if a["displayName"].as_str().is_some_and(|n| n.to_lowercase().contains("original")) {
                if let Some(id) = a["id"].as_str() {
                    found.insert(base(id.split('.').next().unwrap_or(id)));
                }
            }
        }
    }
    (found.len() == 1).then(|| found.into_iter().next().unwrap())
}

fn base(lang: &str) -> String {
    lang.split(['-', '_']).next().unwrap_or(lang).to_lowercase()
}

fn tracks_of(player: &Value) -> Vec<Track> {
    player["captions"]["playerCaptionsTracklistRenderer"]["captionTracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let url = t["baseUrl"].as_str()?;
            if url.contains("exp=xpe") {
                return None;
            }
            Some(Track {
                base_url: url.to_string(),
                language: t["languageCode"].as_str().unwrap_or("und").to_string(),
                auto: t["kind"].as_str() == Some("asr"),
            })
        })
        .collect()
}

fn unescape_html(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
}

fn video_info_from_player(player: &Value) -> VideoInfo {
    let d = &player["videoDetails"];
    VideoInfo {
        title: d["title"].as_str().unwrap_or("").to_string(),
        author: d["author"].as_str().unwrap_or("").to_string(),
        duration: d["lengthSeconds"].as_str().and_then(|s| s.parse().ok()),
        published: published_of(player),
        description: d["shortDescription"].as_str().unwrap_or("").to_string(),
        tracks: tracks_of(player),
        original_language: original_language(player),
        player_ok: playability_error(player).is_none(),
    }
}

pub fn playability_error(player: &Value) -> Option<anyhow::Error> {
    let ps = &player["playabilityStatus"];
    let status = ps["status"].as_str().unwrap_or("");
    let reason = ps["reason"].as_str().unwrap_or("").trim();
    if status == "OK" || (status.is_empty() && reason.is_empty()) {
        return None;
    }
    let rl = reason.to_lowercase();
    if status == "LOGIN_REQUIRED" || rl.contains("sign in") || (rl.contains("confirm") && rl.contains("bot")) {
        return Some(anyhow!(
            "YouTube 要求验证登录（当前代理节点可能受限，可在设置里登录 YouTube 或切换节点）"
        ));
    }
    if status == "ERROR"
        || rl.contains("unavailable")
        || rl.contains("private")
        || rl.contains("removed")
        || rl.contains("terminated")
    {
        return Some(anyhow!("该视频不可用、已删除或设为私密"));
    }
    if !reason.is_empty() {
        return Some(anyhow!("YouTube 无法访问该视频：{reason}"));
    }
    None
}

fn parse_iso_duration(s: &str) -> Option<f64> {
    let c = regex::Regex::new(r"^PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?$")
        .ok()?
        .captures(s.trim())?;
    let h: f64 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    let m: f64 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    let sec: f64 = c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    let total = h * 3600.0 + m * 60.0 + sec;
    (total > 0.0).then_some(total)
}

fn extract_attr(html: &str, pat: &str) -> Option<String> {
    let c = regex::Regex::new(pat).ok()?.captures(html)?;
    let val = unescape_html(c[1].trim());
    (!val.is_empty()).then_some(val)
}

pub fn parse_watch_html(html: &str) -> Option<VideoInfo> {
    if let Some(player) = extract_json_for_markers(
        html,
        &[
            "var ytInitialPlayerResponse = ",
            "var ytInitialPlayerResponse=",
            r#"window["ytInitialPlayerResponse"] = "#,
            r#"window["ytInitialPlayerResponse"]="#,
        ],
    ) {
        let info = video_info_from_player(&player);
        if !info.title.is_empty() {
            return Some(info);
        }
    }
    let title = extract_attr(html, r#"<meta\s+(?:property="og:title"|name="title")\s+content="([^"]+)""#)?;
    let author = extract_attr(html, r#"<link\s+itemprop="name"\s+content="([^"]+)""#)
        .or_else(|| extract_attr(html, r#"<meta\s+itemprop="name"\s+content="([^"]+)""#))
        .unwrap_or_default();
    let description = extract_attr(html, r#"<meta\s+(?:name="description"|property="og:description")\s+content="([^"]*)""#)
        .unwrap_or_default();
    let duration = extract_attr(html, r#"<meta\s+itemprop="duration"\s+content="([^"]+)""#)
        .and_then(|s| parse_iso_duration(&s));
    let published = extract_attr(html, r#"<meta\s+itemprop="(?:datePublished|uploadDate)"\s+content="([^"]+)""#)
        .and_then(|s| parse_youtube_date(&s));
    Some(VideoInfo {
        title,
        author,
        duration,
        published,
        description,
        tracks: vec![],
        original_language: None,
        player_ok: false,
    })
}

pub fn parse_oembed(v: &Value) -> Option<VideoInfo> {
    let title = v["title"].as_str().map(str::trim).filter(|s| !s.is_empty())?.to_string();
    let author = v["author_name"].as_str().map(str::trim).unwrap_or("").to_string();
    Some(VideoInfo {
        title,
        author,
        duration: None,
        published: None,
        description: String::new(),
        tracks: vec![],
        original_language: None,
        player_ok: false,
    })
}

pub async fn video_info(video_id: &str) -> Result<VideoInfo> {
    let mut last_err = anyhow!("YouTube 没有返回视频信息");
    let mut playability_err: Option<anyhow::Error> = None;
    let mut fallback: Option<VideoInfo> = None;
    for &(name, version, sdk) in CLIENTS {
        let mut client = json!({ "clientName": name, "clientVersion": version, "hl": "en" });
        if let Some(sdk) = sdk {
            client["androidSdkVersion"] = json!(sdk);
        }
        let body = json!({ "context": { "client": client }, "videoId": video_id, "contentCheckOk": true, "racyCheckOk": true });
        let mut req = net::client()
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .timeout(Duration::from_secs(12))
            .json(&body);
        if let Some((cid, ua)) = client_headers(name, version) {
            req = req
                .header("X-YouTube-Client-Name", cid)
                .header("X-YouTube-Client-Version", version)
                .header("User-Agent", ua);
        }
        let res = req.send().await;
        let player: Value = match res {
            Ok(r) if r.status().is_success() => match r.json().await {
                Ok(v) => v,
                Err(e) => {
                    last_err = e.into();
                    continue;
                }
            },
            Ok(r) => {
                last_err = anyhow!("YouTube {}", r.status());
                continue;
            }
            Err(e) => {
                last_err = anyhow!("连不上 YouTube（国内需要设置代理）：{e}");
                continue;
            }
        };
        if playability_err.is_none() {
            playability_err = playability_error(&player);
        }
        let info = video_info_from_player(&player);
        if !info.tracks.is_empty() {
            let mut info = info;
            if info.published.is_none() {
                info.published = fetch_watch_publish_date(video_id).await;
            }
            return Ok(info);
        }
        if !info.title.is_empty() && (fallback.is_none() || (!fallback.as_ref().unwrap().player_ok && info.player_ok)) {
            fallback = Some(info);
        }
    }
    if let Some(mut info) = fallback {
        if info.published.is_none() {
            info.published = fetch_watch_publish_date(video_id).await;
        }
        return Ok(info);
    }
    if let Ok(html) = fetch_yt_html(&format!("https://www.youtube.com/watch?v={video_id}&hl=en")).await {
        if let Some(info) = parse_watch_html(&html) {
            return Ok(info);
        }
    }
    if let Ok(Ok(r)) = tokio::time::timeout(
        Duration::from_secs(8),
        net::client()
            .get(format!(
                "https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v={video_id}&format=json"
            ))
            .send(),
    )
    .await
    {
        if r.status().is_success() {
            if let Ok(v) = r.json::<Value>().await {
                if let Some(info) = parse_oembed(&v) {
                    return Ok(info);
                }
            }
        }
    }
    Err(playability_err.unwrap_or(last_err))
}

pub fn choose<'a>(tracks: &'a [Track], original: Option<&str>, hint: Option<&str>) -> Option<&'a Track> {
    let autos: Vec<&Track> = tracks.iter().filter(|t| t.auto).collect();
    let spoken = original
        .map(base)
        .or_else(|| (autos.len() == 1).then(|| base(&autos[0].language)))
        .or_else(|| hint.map(base));
    if let Some(sp) = &spoken {
        if let Some(t) = tracks.iter().find(|t| !t.auto && &base(&t.language) == sp) {
            return Some(t);
        }
        if let Some(t) = autos.iter().find(|t| &base(&t.language) == sp) {
            return Some(t);
        }
    }
    tracks
        .iter()
        .find(|t| !t.auto && base(&t.language) == "en")
        .or_else(|| autos.iter().copied().find(|t| base(&t.language) == "en"))
        .or_else(|| tracks.iter().find(|t| !t.auto))
        .or_else(|| tracks.first())
}

pub fn script_hint(title: &str) -> Option<&'static str> {
    let has = |lo: char, hi: char| title.chars().any(|c| (lo..=hi).contains(&c));
    if has('\u{3040}', '\u{30ff}') {
        Some("ja")
    } else if has('\u{ac00}', '\u{d7af}') {
        Some("ko")
    } else if title.chars().filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c)).count() >= 2 {
        Some("zh")
    } else {
        None
    }
}

pub fn official_chinese<'a>(tracks: &'a [Track], spoken: &str) -> Option<&'a Track> {
    if base(spoken) == "zh" {
        return None;
    }
    let zh: Vec<&Track> = tracks.iter().filter(|t| !t.auto && base(&t.language) == "zh").collect();
    zh.iter()
        .find(|t| matches!(t.language.as_str(), "zh-Hans" | "zh-CN" | "zh-SG" | "zh"))
        .or(zh.first())
        .copied()
}

pub fn align(orig: &[Segment], other: &[Segment]) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = vec![None; orig.len()];
    for s in other {
        let mid = (s.start + s.end) / 2.0;
        let i = orig.partition_point(|o| o.start <= mid).saturating_sub(1);
        if orig.is_empty() || mid > orig[i].end + 2.0 {
            continue;
        }
        let text = s.text.trim();
        if text.is_empty() {
            continue;
        }
        match &mut out[i] {
            Some(prev) => prev.push_str(text),
            slot => *slot = Some(text.to_string()),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TrackFetchError {
    RateLimited,
    AuthRequired(u16),
    HttpStatus(u16),
    EmptyBody,
    Network(String),
}

impl TrackFetchError {
    fn is_retryable_with_cookie(&self) -> bool {
        matches!(self, Self::RateLimited | Self::AuthRequired(_) | Self::EmptyBody)
    }

    fn is_transient(&self) -> bool {
        match self {
            Self::RateLimited | Self::Network(_) => true,
            Self::HttpStatus(code) => *code >= 500,
            _ => false,
        }
    }

    pub(crate) fn into_user_error(&self, tried_cookie: bool, yt_login_supported: bool) -> anyhow::Error {
        match self {
            Self::RateLimited => {
                if tried_cookie {
                    anyhow!("YouTube 字幕请求被限流（HTTP 429，当前代理节点可能被限制，请切换代理节点后重试）")
                } else if yt_login_supported {
                    anyhow!("YouTube 字幕请求被限流（HTTP 429，当前代理节点可能被限制，可切换代理节点或登录 YouTube / 导入 cookies.txt 后重试）")
                } else {
                    anyhow!("YouTube 字幕请求被限流（HTTP 429，当前代理节点可能被限制，可切换代理节点或在设置导入 cookies.txt 后重试）")
                }
            }
            Self::AuthRequired(code) => {
                if tried_cookie {
                    anyhow!("YouTube 拒绝下载字幕（HTTP {code}），请重新登录 YouTube、更新 cookies.txt 或切换代理节点")
                } else {
                    anyhow!("YouTube 拒绝下载字幕（HTTP {code}），请登录 YouTube、导入 cookies.txt 或切换代理节点后重试")
                }
            }
            Self::HttpStatus(code) => anyhow!("YouTube 字幕下载失败（HTTP {code}）"),
            Self::EmptyBody => anyhow!("YouTube 返回了空的字幕内容，可能是当前节点受限或字幕格式不支持"),
            Self::Network(msg) => anyhow!("{msg}"),
        }
    }
}

pub(crate) fn parse_track_body(body: &str) -> Vec<Segment> {
    let segs = transcript::parse_youtube(body);
    if !segs.is_empty() {
        return segs;
    }
    if body.contains("-->") {
        return transcript::parse_cues(body);
    }
    Vec::new()
}

pub fn resolve_cookie_header(data: &std::path::Path, yt_login: Option<&dyn crate::YtLoginBridge>) -> Option<String> {
    if let Some(bridge) = yt_login {
        if let Some(jar) = bridge.export_cookie_jar() {
            if let Some(header) = net::cookie_header_from_netscape(&jar, &["youtube.com"]) {
                return Some(header);
            }
        }
    }
    let path = crate::asr::ytdlp::cookies_path(data);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| net::cookie_header_from_netscape(&raw, &["youtube.com"]))
}

fn candidate_track_urls(track: &Track) -> Vec<String> {
    let base = regex::Regex::new(r"&fmt=[^&]*")
        .unwrap()
        .replace_all(&track.base_url, "")
        .to_string();
    let mut urls = Vec::with_capacity(3);
    for cand in [format!("{base}&fmt=json3"), track.base_url.clone(), base] {
        if !cand.trim().is_empty() && !urls.contains(&cand) {
            urls.push(cand);
        }
    }
    urls
}

async fn fetch_track_once(url: &str, cookie: Option<&str>) -> std::result::Result<Vec<Segment>, TrackFetchError> {
    let mut req = net::client().get(url).timeout(Duration::from_secs(15));
    if let Some(ck) = cookie {
        req = req.header("Cookie", ck);
    }
    let res = match req.send().await {
        Ok(r) => r,
        Err(e) if e.is_timeout() => {
            return Err(TrackFetchError::Network("下载 YouTube 字幕超时，请检查网络或代理".into()));
        }
        Err(e) => return Err(TrackFetchError::Network(net::describe(e).to_string())),
    };
    let status = res.status();
    let code = status.as_u16();
    if code == 429 {
        return Err(TrackFetchError::RateLimited);
    }
    if code == 401 || code == 403 {
        return Err(TrackFetchError::AuthRequired(code));
    }
    if !status.is_success() {
        return Err(TrackFetchError::HttpStatus(code));
    }
    let body = res
        .text()
        .await
        .map_err(|e| TrackFetchError::Network(net::describe(e).to_string()))?;
    let segs = parse_track_body(&body);
    if segs.is_empty() {
        return Err(TrackFetchError::EmptyBody);
    }
    Ok(segs)
}

async fn fetch_track_attempt(track: &Track, cookie: Option<&str>) -> std::result::Result<Vec<Segment>, TrackFetchError> {
    let urls = candidate_track_urls(track);
    let mut last_err = TrackFetchError::EmptyBody;
    for (idx, url) in urls.iter().enumerate() {
        let mut res = fetch_track_once(url, cookie).await;
        if idx == 0 {
            if let Err(ref e) = res {
                if e.is_transient() {
                    tokio::time::sleep(Duration::from_millis(700)).await;
                    res = fetch_track_once(url, cookie).await;
                }
            }
        }
        match res {
            Ok(segs) => return Ok(segs),
            Err(e @ (TrackFetchError::RateLimited | TrackFetchError::AuthRequired(_))) => return Err(e),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

#[allow(dead_code)]
pub async fn fetch_track(track: &Track) -> Result<Vec<Segment>> {
    fetch_track_attempt(track, None)
        .await
        .map_err(|e| e.into_user_error(false, false))
}

pub async fn fetch_track_with_fallback(
    track: &Track,
    data: &std::path::Path,
    yt_login: Option<&dyn crate::YtLoginBridge>,
) -> Result<Vec<Segment>> {
    let yt_login_supported = yt_login.is_some();
    match fetch_track_attempt(track, None).await {
        Ok(segs) => Ok(segs),
        Err(first_err) => {
            if first_err.is_retryable_with_cookie() {
                if let Some(cookie) = resolve_cookie_header(data, yt_login) {
                    return fetch_track_attempt(track, Some(&cookie))
                        .await
                        .map_err(|e| e.into_user_error(true, yt_login_supported));
                }
            }
            Err(first_err.into_user_error(false, yt_login_supported))
        }
    }
}

// ---- channel / playlist page parsing & continuation --------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct PageBatch {
    pub title: Option<String>,
    pub author: Option<String>,
    pub avatar: Option<String>,
    pub description: Option<String>,
    pub link: Option<String>,
    pub items: Vec<PageVideo>,
    pub continuation: Option<String>,
    pub api_key: Option<String>,
    pub client_version: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PageVideo {
    pub video_id: String,
    pub title: String,
    pub duration: Option<f64>,
    pub published: Option<i64>,
    pub cover: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ContinuationState {
    pub token: Option<String>,
    pub api_key: String,
    pub client_version: String,
    pub exhausted: bool,
    #[serde(default)]
    pub buffered: Vec<PageVideo>,
}

pub fn playlist_browse_id(feed_url: &str) -> Option<String> {
    let c = regex::Regex::new(r"[?&]playlist_id=([A-Za-z0-9_-]+)").ok()?.captures(feed_url)?;
    let list_id = &c[1];
    if list_id.starts_with("UULF") {
        return None;
    }
    Some(format!("VL{list_id}"))
}

pub fn feed_page_url(feed_url: &str) -> Option<String> {
    if let Some(c) = regex::Regex::new(r"[?&]playlist_id=UULF([A-Za-z0-9_-]+)").ok()?.captures(feed_url) {
        return Some(format!("https://www.youtube.com/channel/UC{}/videos", &c[1]));
    }
    if let Some(c) = regex::Regex::new(r"[?&]channel_id=(UC[A-Za-z0-9_-]+)").ok()?.captures(feed_url) {
        return Some(format!("https://www.youtube.com/channel/{}/videos", &c[1]));
    }
    if let Some(c) = regex::Regex::new(r"[?&]playlist_id=([A-Za-z0-9_-]+)").ok()?.captures(feed_url) {
        return Some(format!("https://www.youtube.com/playlist?list={}", &c[1]));
    }
    None
}

async fn fetch_yt_html(url: &str) -> Result<String> {
    let res = net::client()
        .get(url)
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("Cookie", "CONSENT=YES+cb")
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(net::describe)?;
    if !res.status().is_success() {
        return Err(anyhow!("YouTube 页面请求失败（{}）", res.status()));
    }
    Ok(res.text().await?)
}

fn extract_json_for_markers(html: &str, markers: &[&str]) -> Option<Value> {
    let start_after = markers.iter().find_map(|m| html.find(m).map(|idx| idx + m.len()))?;
    let slice = html.get(start_after..)?;
    let brace_offset = slice.find('{')?;
    let json_slice = &slice[brace_offset..];

    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let mut end_idx = None;
    for (i, ch) in json_slice.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end_idx = Some(i + ch.len_utf8());
                    break;
                }
            }
            _ => {}
        }
    }
    let raw = json_slice.get(..end_idx?)?;
    serde_json::from_str(raw).ok()
}

pub fn extract_initial_data(html: &str) -> Option<Value> {
    extract_json_for_markers(
        html,
        &[
            "var ytInitialData = ",
            "var ytInitialData=",
            r#"window["ytInitialData"] = "#,
            r#"window["ytInitialData"]="#,
        ],
    )
}

fn extract_cfg_str(html: &str, key: &str) -> Option<String> {
    let pat = format!(r#""{key}"\s*:\s*"([^"]+)""#);
    regex::Regex::new(&pat)
        .ok()?
        .captures(html)
        .map(|c| c[1].to_string())
}

pub fn parse_duration_text(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("live") || s.eq_ignore_ascii_case("shorts") {
        return None;
    }
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let mut total = 0.0;
    for p in parts {
        let v: f64 = p.trim().parse().ok()?;
        if v < 0.0 {
            return None;
        }
        total = total * 60.0 + v;
    }
    (total > 0.0).then_some(total)
}

pub fn parse_relative_time(s: &str, now: i64) -> Option<i64> {
    let lower = s.trim().to_lowercase();
    if lower.is_empty() {
        return None;
    }
    // Only keep sub-month relative times (day/week precision). Coarse strings like "1 year ago"
    // or "3 months ago" span 30-365 days and would fabricate fake identical calendar dates.
    let re_en = regex::Regex::new(r"(\d+)\s+(second|minute|hour|day|week)s?\s+ago").ok()?;
    if let Some(c) = re_en.captures(&lower) {
        let n: i64 = c[1].parse().ok()?;
        let unit_ms: i64 = match &c[2] {
            "second" => 1_000,
            "minute" => 60_000,
            "hour" => 3_600_000,
            "day" => 86_400_000,
            "week" => 7 * 86_400_000,
            _ => return None,
        };
        return Some(now - n * unit_ms);
    }
    let re_compact = regex::Regex::new(r"(?:^|\b)(\d+)\s*(sec|min|hr|[smhdw])\s+ago\b").ok()?;
    if let Some(c) = re_compact.captures(&lower) {
        let n: i64 = c[1].parse().ok()?;
        let unit_ms: i64 = match &c[2] {
            "s" | "sec" => 1_000,
            "m" | "min" => 60_000,
            "h" | "hr" => 3_600_000,
            "d" => 86_400_000,
            "w" => 7 * 86_400_000,
            _ => return None,
        };
        return Some(now - n * unit_ms);
    }
    let re_zh = regex::Regex::new(r"(\d+)\s*(秒|分钟|小时|天|周)前").ok()?;
    if let Some(c) = re_zh.captures(&lower) {
        let n: i64 = c[1].parse().ok()?;
        let unit_ms: i64 = match &c[2] {
            "秒" => 1_000,
            "分钟" => 60_000,
            "小时" => 3_600_000,
            "天" => 86_400_000,
            "周" => 7 * 86_400_000,
            _ => return None,
        };
        return Some(now - n * unit_ms);
    }
    None
}

fn text_field(v: &Value) -> Option<String> {
    if let Some(s) = v["simpleText"].as_str() {
        let t = s.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(runs) = v["runs"].as_array() {
        let joined: String = runs.iter().filter_map(|r| r["text"].as_str()).collect();
        let t = joined.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    None
}

fn normalize_url(u: &str) -> String {
    if u.starts_with("//") {
        format!("https:{u}")
    } else {
        u.to_string()
    }
}

fn last_thumbnail(arr: &Value) -> Option<String> {
    arr.as_array()?
        .last()
        .and_then(|t| t["url"].as_str())
        .map(normalize_url)
}

fn extract_avatar(data: &Value) -> Option<String> {
    last_thumbnail(&data["metadata"]["channelMetadataRenderer"]["avatar"]["thumbnails"])
        .or_else(|| {
            last_thumbnail(
                &data["header"]["pageHeaderRenderer"]["content"]["pageHeaderViewModel"]["image"]["decoratedAvatarViewModel"]
                    ["avatar"]["avatarViewModel"]["image"]["sources"],
            )
        })
        .or_else(|| last_thumbnail(&data["header"]["c4TabbedHeaderRenderer"]["avatar"]["thumbnails"]))
}

fn is_short_video_renderer(v: &Value) -> bool {
    if v["navigationEndpoint"]["reelWatchEndpoint"].is_object() {
        return true;
    }
    if v["navigationEndpoint"]["commandMetadata"]["webCommandMetadata"]["url"]
        .as_str()
        .is_some_and(|u| u.contains("/shorts/"))
    {
        return true;
    }
    if v["thumbnailOverlays"].as_array().is_some_and(|arr| {
        arr.iter().any(|o| {
            o["thumbnailOverlayTimeStatusRenderer"]["style"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("SHORTS"))
        })
    }) {
        return true;
    }
    false
}

pub fn collect_page_videos(v: &Value, now: i64, out: &mut Vec<PageVideo>, cont: &mut Option<String>) {
    match v {
        Value::Object(map) => {
            if let Some(vr) = map.get("videoRenderer") {
                if !is_short_video_renderer(vr) {
                    if let (Some(vid), Some(title)) = (vr["videoId"].as_str(), text_field(&vr["title"])) {
                        let dur_str = text_field(&vr["lengthText"]).or_else(|| {
                            vr["thumbnailOverlays"].as_array().and_then(|arr| {
                                arr.iter().find_map(|o| text_field(&o["thumbnailOverlayTimeStatusRenderer"]["text"]))
                            })
                        });
                        if !dur_str.as_deref().is_some_and(|d| d.eq_ignore_ascii_case("shorts")) {
                            let duration = dur_str.as_deref().and_then(parse_duration_text);
                            let published = text_field(&vr["publishedTimeText"]).and_then(|s| parse_relative_time(&s, now));
                            out.push(PageVideo {
                                video_id: vid.to_string(),
                                title,
                                duration,
                                published,
                                cover: format!("https://i.ytimg.com/vi/{vid}/mqdefault.jpg"),
                            });
                        }
                    }
                }
                return;
            }
            if let Some(pr) = map.get("playlistVideoRenderer") {
                if let (Some(vid), Some(title)) = (pr["videoId"].as_str(), text_field(&pr["title"])) {
                    let duration = pr["lengthSeconds"]
                        .as_str()
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|&d| d > 0.0)
                        .or_else(|| text_field(&pr["lengthText"]).as_deref().and_then(parse_duration_text));
                    out.push(PageVideo {
                        video_id: vid.to_string(),
                        title,
                        duration,
                        published: None,
                        cover: format!("https://i.ytimg.com/vi/{vid}/mqdefault.jpg"),
                    });
                }
                return;
            }
            if let Some(lk) = map.get("lockupViewModel") {
                let kind = lk["contentType"].as_str();
                if kind.is_none_or(|k| k == "LOCKUP_CONTENT_TYPE_VIDEO") {
                    let is_shorts_url = lk["rendererContext"]["commandContext"]["onTap"]["innertubeCommand"]
                        ["commandMetadata"]["webCommandMetadata"]["url"]
                        .as_str()
                        .is_some_and(|u| u.contains("/shorts/"));
                    if !is_shorts_url {
                        if let Some(vid) = lk["contentId"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            let meta = &lk["metadata"]["lockupMetadataViewModel"];
                            let title = meta["title"]["content"]
                                .as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .or_else(|| text_field(&meta["title"]));
                            if let Some(title) = title {
                                let mut badge_dur: Option<String> = None;
                                let mut is_shorts_badge = false;
                                if let Some(overlays) = lk["contentImage"]["thumbnailViewModel"]["overlays"].as_array() {
                                    for ov in overlays {
                                        if let Some(badges) = ov["thumbnailBottomOverlayViewModel"]["badges"].as_array() {
                                            for b in badges {
                                                let tb = &b["thumbnailBadgeViewModel"];
                                                let txt = tb["text"].as_str().map(str::trim).unwrap_or("");
                                                let style = tb["badgeStyle"].as_str().unwrap_or("");
                                                if txt.eq_ignore_ascii_case("SHORTS") || style.contains("SHORTS") {
                                                    is_shorts_badge = true;
                                                } else if badge_dur.is_none() && !txt.is_empty() {
                                                    badge_dur = Some(txt.to_string());
                                                }
                                            }
                                        }
                                    }
                                }
                                if !is_shorts_badge {
                                    let duration = badge_dur.as_deref().and_then(parse_duration_text);
                                    let mut published = None;
                                    if let Some(rows) = meta["metadata"]["contentMetadataViewModel"]["metadataRows"].as_array() {
                                        'rows: for row in rows {
                                            for part in row["metadataParts"].as_array().into_iter().flatten() {
                                                for cand in [
                                                    part["accessibilityLabel"].as_str(),
                                                    part["text"]["content"].as_str(),
                                                ] {
                                                    if let Some(ts) = cand.and_then(|s| parse_relative_time(s, now)) {
                                                        published = Some(ts);
                                                        break 'rows;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    out.push(PageVideo {
                                        video_id: vid.to_string(),
                                        title,
                                        duration,
                                        published,
                                        cover: format!("https://i.ytimg.com/vi/{vid}/mqdefault.jpg"),
                                    });
                                }
                            }
                        }
                    }
                }
                return;
            }
            if let Some(cr) = map.get("continuationItemRenderer") {
                if cont.is_none() {
                    if let Some(tok) = cr["continuationEndpoint"]["continuationCommand"]["token"].as_str() {
                        if !tok.trim().is_empty() {
                            *cont = Some(tok.to_string());
                        }
                    }
                }
                return;
            }
            if let Some(cv) = map.get("continuationItemViewModel") {
                if cont.is_none() {
                    let tok = cv["continuationCommand"]["innertubeCommand"]["continuationCommand"]["token"]
                        .as_str()
                        .or_else(|| cv["continuationCommand"]["token"].as_str())
                        .or_else(|| cv["continuationCommand"]["innertubeCommand"]["token"].as_str());
                    if let Some(tok) = tok.filter(|t| !t.trim().is_empty()) {
                        *cont = Some(tok.to_string());
                    }
                }
                return;
            }
            for child in map.values() {
                collect_page_videos(child, now, out, cont);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_page_videos(item, now, out, cont);
            }
        }
        _ => {}
    }
}

fn parse_page_json(
    data: &Value,
    page_url: &str,
    api_key: Option<String>,
    client_version: Option<String>,
    now: i64,
) -> PageBatch {
    let mut items = Vec::new();
    let mut continuation = None;
    collect_page_videos(data, now, &mut items, &mut continuation);

    let ch_meta = &data["metadata"]["channelMetadataRenderer"];
    let pl_meta = &data["metadata"]["playlistMetadataRenderer"];
    let title = ch_meta["title"]
        .as_str()
        .or_else(|| pl_meta["title"].as_str())
        .or_else(|| data["header"]["pageHeaderRenderer"]["pageTitle"].as_str())
        .or_else(|| {
            data["header"]["pageHeaderRenderer"]["content"]["pageHeaderViewModel"]["title"]
                ["dynamicTextViewModel"]["text"]["content"]
                .as_str()
        })
        .or_else(|| {
            data["header"]["playlistHeaderRenderer"]["title"]["simpleText"]
                .as_str()
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let description = ch_meta["description"]
        .as_str()
        .or_else(|| pl_meta["description"].as_str())
        .map(|s| s.trim().chars().take(2000).collect::<String>())
        .filter(|s| !s.is_empty());
    let author = title.clone();
    let avatar = extract_avatar(data);
    let link = ch_meta["channelUrl"]
        .as_str()
        .map(String::from)
        .or_else(|| Some(page_url.to_string()));

    PageBatch {
        title,
        author,
        avatar,
        description,
        link,
        items,
        continuation,
        api_key,
        client_version,
    }
}

pub fn parse_page_initial_html(html: &str, page_url: &str, now: i64) -> Result<PageBatch> {
    let data = extract_initial_data(html).ok_or_else(|| anyhow!("未能解析 YouTube 页面初始数据"))?;
    Ok(parse_page_json(
        &data,
        page_url,
        extract_cfg_str(html, "INNERTUBE_API_KEY"),
        extract_cfg_str(html, "INNERTUBE_CLIENT_VERSION"),
        now,
    ))
}

async fn fetch_playlist_browse(browse_id: &str, page_url: &str) -> Result<PageBatch> {
    const CLIENT_VER: &str = "2.20250101.00.00";
    let body = json!({
        "context": {
            "client": {
                "clientName": "WEB",
                "clientVersion": CLIENT_VER,
                "hl": "en",
                "gl": "US"
            }
        },
        "browseId": browse_id
    });
    let res = net::client()
        .post("https://www.youtube.com/youtubei/v1/browse?prettyPrint=false")
        .header("Accept-Language", "en-US,en;q=0.9")
        .timeout(Duration::from_secs(15))
        .json(&body)
        .send()
        .await
        .map_err(net::describe)?;
    if !res.status().is_success() {
        return Err(anyhow!("YouTube 播单请求失败（{}）", res.status()));
    }
    let data: Value = res.json().await?;
    Ok(parse_page_json(
        &data,
        page_url,
        Some(String::new()),
        Some(CLIENT_VER.to_string()),
        now_ms(),
    ))
}

pub async fn fetch_page_initial(feed_url: &str) -> Result<PageBatch> {
    let page_url = feed_page_url(feed_url).ok_or_else(|| anyhow!("不是受支持的 YouTube 频道或片单地址"))?;
    let html = fetch_yt_html(&page_url).await?;
    parse_page_initial_html(&html, &page_url, now_ms())
}

pub async fn fetch_browse_continuation(
    api_key: &str,
    client_version: &str,
    token: &str,
) -> Result<(Vec<PageVideo>, Option<String>)> {
    let url = if api_key.trim().is_empty() {
        "https://www.youtube.com/youtubei/v1/browse?prettyPrint=false".to_string()
    } else {
        format!("https://www.youtube.com/youtubei/v1/browse?key={}", urlencoding::encode(api_key))
    };
    let body = json!({
        "context": {
            "client": {
                "clientName": "WEB",
                "clientVersion": client_version,
                "hl": "en",
                "gl": "US"
            }
        },
        "continuation": token
    });
    let res = net::client()
        .post(url)
        .header("Accept-Language", "en-US,en;q=0.9")
        .timeout(Duration::from_secs(15))
        .json(&body)
        .send()
        .await
        .map_err(net::describe)?;
    if !res.status().is_success() {
        return Err(anyhow!("YouTube 续页请求失败（{}）", res.status()));
    }
    let data: Value = res.json().await?;
    let mut items = Vec::new();
    let mut next_token = None;
    collect_page_videos(&data, now_ms(), &mut items, &mut next_token);
    Ok((items, next_token))
}

pub async fn fetch_channel_initial(feed_url: &str) -> Result<PageBatch> {
    if let (Some(browse_id), Some(page_url)) = (playlist_browse_id(feed_url), feed_page_url(feed_url)) {
        if let Ok(batch) = fetch_playlist_browse(&browse_id, &page_url).await {
            if !batch.items.is_empty() {
                return Ok(batch);
            }
        }
    }
    fetch_page_initial(feed_url).await
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(l: &str, auto: bool) -> Track {
        Track { base_url: String::new(), language: l.into(), auto }
    }

    #[test]
    fn dubbed_video_picks_original() {
        let tracks = vec![t("ar", true), t("en", true), t("en-US", false), t("de", true)];
        assert_eq!(choose(&tracks, Some("en"), None).unwrap().language, "en-US");
        assert_eq!(choose(&tracks, None, None).unwrap().language, "en-US");
        let only_auto = vec![t("ar", true), t("en", true)];
        assert_eq!(choose(&only_auto, None, None).unwrap().language, "en");
        assert_eq!(choose(&[t("ja", true)], None, None).unwrap().language, "ja");
    }

    #[test]
    fn chinese_show_with_english_subtitles_opens_in_chinese() {
        let tracks = vec![t("en", false), t("zh-Hans", false), t("zh-Hans", true), t("en", true)];
        let hint = script_hint("#010 黄仁勋辞职，Fable 杀死比赛，语言即世界");
        assert_eq!(hint, Some("zh"));
        assert_eq!(choose(&tracks, None, hint).unwrap().language, "zh-Hans");
        assert!(official_chinese(&tracks, "zh-Hans").is_none());
        assert_eq!(script_hint("Recursive self-improvement has started"), None);
        assert_eq!(script_hint("ChatGPTの使い方"), Some("ja"));
    }

    #[test]
    fn english_video_takes_the_publishers_chinese() {
        let tracks = vec![t("en", false), t("zh-TW", false), t("zh-Hans", false), t("en", true)];
        assert_eq!(official_chinese(&tracks, "en").unwrap().language, "zh-Hans");
        let seg = |s: f64, e: f64, x: &str| Segment { start: s, end: e, text: x.into() };
        let orig = vec![seg(0.0, 4.0, "Hello there."), seg(4.0, 9.0, "How are you?"), seg(9.0, 12.0, "Fine.")];
        let zh = vec![seg(0.2, 2.0, "你好"), seg(2.0, 3.8, "呀。"), seg(4.5, 8.0, "你好吗？")];
        assert_eq!(align(&orig, &zh), vec![Some("你好呀。".into()), Some("你好吗？".into()), None]);
    }

    #[test]
    fn parses_youtube_publish_dates() {
        let day_ms = parse_youtube_date("2024-09-24").unwrap();
        let dt_ms = parse_youtube_date("2024-09-24T08:00:01-07:00").unwrap();
        assert!(day_ms > 1_700_000_000_000);
        assert!(dt_ms > 1_700_000_000_000);
        assert_eq!(parse_youtube_date("not-a-date"), None);
        assert_eq!(parse_youtube_date("  "), None);

        let player = json!({
            "microformat": {
                "playerMicroformatRenderer": {
                    "publishDate": "2024-09-24",
                    "uploadDate": "2024-09-23"
                }
            }
        });
        assert_eq!(published_of(&player), Some(day_ms));
    }

    #[test]
    fn parses_page_urls_durations_and_relative_times() {
        assert_eq!(
            feed_page_url("https://www.youtube.com/feeds/videos.xml?playlist_id=UULF33VP_gIBzCVcEvaGKBocZA").as_deref(),
            Some("https://www.youtube.com/channel/UC33VP_gIBzCVcEvaGKBocZA/videos")
        );
        assert_eq!(
            feed_page_url("https://www.youtube.com/feeds/videos.xml?channel_id=UC33VP_gIBzCVcEvaGKBocZA").as_deref(),
            Some("https://www.youtube.com/channel/UC33VP_gIBzCVcEvaGKBocZA/videos")
        );
        assert_eq!(
            feed_page_url("https://www.youtube.com/feeds/videos.xml?playlist_id=PL12345").as_deref(),
            Some("https://www.youtube.com/playlist?list=PL12345")
        );
        assert_eq!(
            playlist_browse_id("https://www.youtube.com/feeds/videos.xml?playlist_id=PL12345").as_deref(),
            Some("VLPL12345")
        );
        assert_eq!(
            playlist_browse_id("https://www.youtube.com/feeds/videos.xml?playlist_id=UULF33VP_gIBzCVcEvaGKBocZA"),
            None
        );
        assert_eq!(feed_page_url("https://example.com/feed.xml"), None);

        let legacy_cont: ContinuationState = serde_json::from_str(
            r#"{"token":"T","apiKey":"K","clientVersion":"2.0","exhausted":false}"#,
        )
        .unwrap();
        assert!(legacy_cont.buffered.is_empty());

        assert_eq!(parse_duration_text("1:02:03"), Some(3723.0));
        assert_eq!(parse_duration_text("14:25"), Some(865.0));
        assert_eq!(parse_duration_text("LIVE"), None);
        assert_eq!(parse_duration_text("SHORTS"), None);

        let now = 1_700_000_000_000i64;
        assert_eq!(parse_relative_time("Streamed 2 weeks ago", now), Some(now - 14 * 86_400_000));
        assert_eq!(parse_relative_time("7d ago", now), Some(now - 7 * 86_400_000));
        assert_eq!(parse_relative_time("5 天前", now), Some(now - 5 * 86_400_000));
        assert_eq!(parse_relative_time("3 months ago", now), None);
        assert_eq!(parse_relative_time("2mo ago", now), None);
        assert_eq!(parse_relative_time("1 year ago", now), None);
        assert_eq!(parse_relative_time("2 年前", now), None);
    }

    #[test]
    fn extracts_lockup_view_model_and_continuation_view_model() {
        let html = r#"
        <script>var ytCfg = {"INNERTUBE_API_KEY":"key_pl","INNERTUBE_CLIENT_VERSION":"2.20261101.00.00"};</script>
        <script>var ytInitialData = {"metadata":{"playlistMetadataRenderer":{"title":"Dwarkesh Podcast"}},"contents":[{"lockupViewModel":{"contentId":"SyHM5hNPAEo","contentType":"LOCKUP_CONTENT_TYPE_VIDEO","contentImage":{"thumbnailViewModel":{"overlays":[{"thumbnailBottomOverlayViewModel":{"badges":[{"thumbnailBadgeViewModel":{"text":"1:38:46","badgeStyle":"THUMBNAIL_OVERLAY_BADGE_STYLE_DEFAULT"}}]}}]}},"metadata":{"lockupMetadataViewModel":{"title":{"content":"AIs might overthrow the government"},"metadata":{"contentMetadataViewModel":{"metadataRows":[{"metadataParts":[{"text":{"content":"Dwarkesh Patel"}}]},{"metadataParts":[{"text":{"content":"468K"},"accessibilityLabel":"468 thousand views"},{"text":{"content":"7d ago"},"accessibilityLabel":"7 days ago"}]}]}}}}}},{"lockupViewModel":{"contentId":"shortVid123","contentType":"LOCKUP_CONTENT_TYPE_VIDEO","contentImage":{"thumbnailViewModel":{"overlays":[{"thumbnailBottomOverlayViewModel":{"badges":[{"thumbnailBadgeViewModel":{"text":"SHORTS","badgeStyle":"THUMBNAIL_OVERLAY_BADGE_STYLE_SHORTS"}}]}}]}},"metadata":{"lockupMetadataViewModel":{"title":{"content":"Short clip"}}}}},{"continuationItemViewModel":{"continuationCommand":{"innertubeCommand":{"continuationCommand":{"token":"CONT_LOCKUP_123","request":"CONTINUATION_REQUEST_TYPE_BROWSE"}}}}}]};</script>
        "#;
        let now = 1_700_000_000_000i64;
        let batch = parse_page_initial_html(html, "https://www.youtube.com/playlist?list=PL123", now).unwrap();
        assert_eq!(batch.title.as_deref(), Some("Dwarkesh Podcast"));
        assert_eq!(batch.continuation.as_deref(), Some("CONT_LOCKUP_123"));
        assert_eq!(batch.items.len(), 1);
        assert_eq!(batch.items[0].video_id, "SyHM5hNPAEo");
        assert_eq!(batch.items[0].title, "AIs might overthrow the government");
        assert_eq!(batch.items[0].duration, Some(5926.0));
        assert_eq!(batch.items[0].published, Some(now - 7 * 86_400_000));
    }

    #[test]
    fn extracts_initial_data_and_filters_shorts() {
        let html = r#"
        <script>var ytCfg = {"INNERTUBE_API_KEY":"key_123","INNERTUBE_CLIENT_VERSION":"2.20250505.00.00"};</script>
        <script>var ytInitialData = {"metadata":{"channelMetadataRenderer":{"title":"Demo Channel","description":"Talks & code","avatar":{"thumbnails":[{"url":"//yt3.ggpht.com/a=s88"},{"url":"//yt3.ggpht.com/a=s240"}]},"channelUrl":"https://www.youtube.com/channel/UC123"}},"contents":[{"videoRenderer":{"videoId":"vid_ok_0001","title":{"runs":[{"text":"Hello; } World"}]},"lengthText":{"simpleText":"12:34"},"publishedTimeText":{"simpleText":"2 days ago"}}},{"videoRenderer":{"videoId":"vid_short_1","title":{"simpleText":"Short clip"},"navigationEndpoint":{"reelWatchEndpoint":{"videoId":"vid_short_1"}}}},{"playlistVideoRenderer":{"videoId":"vid_pl_0002","title":{"simpleText":"Playlist Item"},"lengthSeconds":"615"}},{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"CONT_ABC"}}}}]};</script>
        "#;
        let now = 1_700_000_000_000i64;
        let batch = parse_page_initial_html(html, "https://www.youtube.com/channel/UC123/videos", now).unwrap();
        assert_eq!(batch.title.as_deref(), Some("Demo Channel"));
        assert_eq!(batch.description.as_deref(), Some("Talks & code"));
        assert_eq!(batch.avatar.as_deref(), Some("https://yt3.ggpht.com/a=s240"));
        assert_eq!(batch.api_key.as_deref(), Some("key_123"));
        assert_eq!(batch.client_version.as_deref(), Some("2.20250505.00.00"));
        assert_eq!(batch.continuation.as_deref(), Some("CONT_ABC"));
        assert_eq!(batch.items.len(), 2);
        assert_eq!(batch.items[0].video_id, "vid_ok_0001");
        assert_eq!(batch.items[0].title, "Hello; } World");
        assert_eq!(batch.items[0].duration, Some(754.0));
        assert_eq!(batch.items[0].published, Some(now - 2 * 86_400_000));
        assert_eq!(batch.items[0].cover, "https://i.ytimg.com/vi/vid_ok_0001/mqdefault.jpg");
        assert_eq!(batch.items[1].video_id, "vid_pl_0002");
        assert_eq!(batch.items[1].duration, Some(615.0));
    }

    #[test]
    fn playability_error_and_watch_html_and_oembed_fallbacks() {
        assert!(playability_error(&json!({"playabilityStatus": {"status": "OK"}})).is_none());
        let login = playability_error(&json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you're not a bot"}})).unwrap().to_string();
        assert!(login.contains("验证登录"));
        let unavail = playability_error(&json!({"playabilityStatus": {"status": "ERROR", "reason": "This video is unavailable"}})).unwrap().to_string();
        assert!(unavail.contains("不可用"));

        let html_json = r#"<html><script>var ytInitialPlayerResponse = {"videoDetails":{"title":"Test {Braces} & Video","author":"Alice","lengthSeconds":"125","shortDescription":"Hello \"world\""},"captions":{"playerCaptionsTracklistRenderer":{"captionTracks":[{"baseUrl":"https://example.com/cap?lang=en","languageCode":"en"}]}}};</script></html>"#;
        let info = parse_watch_html(html_json).unwrap();
        assert_eq!(info.title, "Test {Braces} & Video");
        assert_eq!(info.author, "Alice");
        assert_eq!(info.duration, Some(125.0));
        assert_eq!(info.tracks.len(), 1);

        let html_meta = r#"<html><head>
            <meta property="og:title" content="Meta &amp; Title">
            <meta name="description" content="Desc line">
            <meta itemprop="duration" content="PT1H2M3S">
            <meta itemprop="datePublished" content="2026-11-29">
            <link itemprop="name" content="Bob">
        </head></html>"#;
        let meta = parse_watch_html(html_meta).unwrap();
        assert_eq!(meta.title, "Meta & Title");
        assert_eq!(meta.author, "Bob");
        assert_eq!(meta.duration, Some(3723.0));
        assert!(meta.published.is_some());

        let oembed = parse_oembed(&json!({"title": "Sample", "author_name": "Ch"})).unwrap();
        assert_eq!(oembed.title, "Sample");
        assert_eq!(oembed.author, "Ch");
        assert!(!oembed.player_ok);
        assert!(parse_oembed(&json!({"title": ""})).is_none());
    }

    #[test]
    fn parses_vtt_fallback_formats_errors_and_reads_youtube_cookies() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nHello from VTT";
        let segs = parse_track_body(vtt);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, "Hello from VTT");
        assert!(parse_track_body("<html>429 Too Many Requests</html>").is_empty());

        let msg_no_ck = TrackFetchError::RateLimited.into_user_error(false, true).to_string();
        assert!(msg_no_ck.contains("429") && msg_no_ck.contains("登录 YouTube"));
        let msg_tried_ck = TrackFetchError::RateLimited.into_user_error(true, true).to_string();
        assert!(msg_tried_ck.contains("429") && msg_tried_ck.contains("切换代理节点"));
        let msg_auth = TrackFetchError::AuthRequired(403).into_user_error(false, true).to_string();
        assert!(msg_auth.contains("403"));

        let track = Track {
            base_url: "https://www.youtube.com/api/timedtext?v=abc&fmt=vtt".into(),
            language: "en".into(),
            auto: false,
        };
        let urls = candidate_track_urls(&track);
        assert_eq!(urls[0], "https://www.youtube.com/api/timedtext?v=abc&fmt=json3");
        assert_eq!(urls[1], "https://www.youtube.com/api/timedtext?v=abc&fmt=vtt");

        let dir = std::env::temp_dir().join(format!("pdesk-ytck-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            crate::asr::ytdlp::cookies_path(&dir),
            "# Netscape HTTP Cookie File\n.bilibili.com\tTRUE\t/\tFALSE\t0\tSESSDATA\tbili\n#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tLOGIN_INFO\tyt123\n.www.youtube.com\tTRUE\t/\tFALSE\t0\tPREF\tf6=400\n",
        )
        .unwrap();
        let hdr = resolve_cookie_header(&dir, None).unwrap();
        assert_eq!(hdr, "LOGIN_INFO=yt123; PREF=f6=400");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
