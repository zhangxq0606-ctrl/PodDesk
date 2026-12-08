use super::{api_error, AppState};
use crate::{asr, bilibili, db, model::*, net, transcript, youtube};
use axum::{
    body::Body,
    extract::{Multipart, Path as AxumPath, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Json, Response},
};
use serde::Deserialize;
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use tokio::io::AsyncWriteExt;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodesQuery {
    show_id: Option<String>,
    limit: Option<i64>,
}

pub async fn list_episodes(State(state): State<Arc<AppState>>, Query(q): Query<EpisodesQuery>) -> Response {
    let limit = q.limit.unwrap_or(300).clamp(1, 1000);
    let (res, is_yt_show) = {
        let conn = state.db_lock();
        let is_yt = q
            .show_id
            .as_deref()
            .is_some_and(|sid| db::get_show(&conn, sid).ok().flatten().is_some_and(|s| s.kind == "youtube"));
        (db::list_episodes(&conn, q.show_id.as_deref(), limit), is_yt)
    };
    if is_yt_show {
        if let Some(show_id) = q.show_id {
            super::shows::spawn_youtube_pub_backfill(state.clone(), show_id);
        }
    }
    match res {
        Ok(eps) => Json(eps).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub async fn recent_episodes(State(state): State<Arc<AppState>>) -> Response {
    let conn = state.db_lock();
    match db::recent_episodes(&conn, 50) {
        Ok(eps) => Json(eps).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub async fn starred_episodes(State(state): State<Arc<AppState>>) -> Response {
    let conn = state.db_lock();
    match db::list_starred_episodes(&conn, 300) {
        Ok(eps) => Json(eps).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn spawn_episode_pub_backfill(state: Arc<AppState>, ep_id: String, video_id: String) {
    let key = format!("ep:{ep_id}");
    {
        let mut active = state.pub_backfills.lock().unwrap_or_else(|e| e.into_inner());
        if !active.insert(key.clone()) {
            return;
        }
    }
    tokio::spawn(async move {
        struct EpBackfillGuard {
            state: Arc<AppState>,
            key: String,
        }
        impl Drop for EpBackfillGuard {
            fn drop(&mut self) {
                self.state
                    .pub_backfills
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&self.key);
            }
        }
        let _guard = EpBackfillGuard { state: state.clone(), key };
        if let Some(published) = youtube::fetch_publish_date(&video_id).await {
            let conn = state.db_lock();
            if db::get_episode(&conn, &ep_id).ok().flatten().is_some() {
                let _ = db::update_episode_published(&conn, &ep_id, Some(published));
                let _ = db::set_blob(&conn, &ep_id, "yt-pub-v1", "1");
            }
        }
    });
}

pub async fn get_episode(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let (ep, backfill_vid) = {
        let conn = state.db_lock();
        match db::get_episode(&conn, &id) {
            Ok(Some(ep)) => {
                let _ = db::touch_episode(&conn, &id);
                let vid = if ep
                    .video_id
                    .as_deref()
                    .is_some_and(|v| bilibili::parse_video_id(v).is_none())
                    && db::get_blob(&conn, &id, "yt-pub-v1").ok().flatten().is_none()
                {
                    ep.video_id.clone()
                } else {
                    None
                };
                let refreshed = db::get_episode(&conn, &id).ok().flatten().unwrap_or(ep);
                (refreshed, vid)
            }
            Ok(None) => return api_error(StatusCode::NOT_FOUND, "单集不存在"),
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };

    if let Some(vid) = backfill_vid {
        spawn_episode_pub_backfill(state, id, vid);
    }

    Json(ep).into_response()
}

async fn remove_local_media_file(data_dir: &std::path::Path, audio_url: &str) -> Result<(), String> {
    if let Some(file) = audio_url.strip_prefix("/api/media/") {
        if !file.is_empty() && !file.contains('/') && !file.contains('\\') && !file.contains("..") {
            let path = data_dir.join("media").join(file);
            if let Err(e) = tokio::fs::remove_file(&path).await {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return Err(format!("删除本地媒体失败：{e}"));
                }
            }
        }
    }
    Ok(())
}

pub async fn remove_episode(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let audio_url = {
        let conn = state.db_lock();
        match db::delete_episode(&conn, &id) {
            Ok(Some(url)) => url,
            Ok(None) => return api_error(StatusCode::NOT_FOUND, "单集不存在"),
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };
    if let Err(msg) = remove_local_media_file(&state.data_dir, &audio_url).await {
        return api_error(StatusCode::INTERNAL_SERVER_ERROR, msg);
    }
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
pub struct BatchDeleteBody {
    ids: Vec<String>,
}

pub async fn remove_episodes_batch(
    State(state): State<Arc<AppState>>,
    Json(body): Json<BatchDeleteBody>,
) -> Response {
    let (deleted, audio_urls) = {
        let mut conn = state.db_lock();
        match db::delete_episodes(&mut conn, &body.ids) {
            Ok(res) => res,
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };
    for url in &audio_urls {
        if let Err(msg) = remove_local_media_file(&state.data_dir, url).await {
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, msg);
        }
    }
    Json(json!({ "ok": true, "deleted": deleted })).into_response()
}

#[derive(Deserialize)]
pub struct ProgressBody {
    seconds: f64,
}

pub async fn set_progress(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ProgressBody>,
) -> Response {
    let conn = state.db_lock();
    match db::set_progress(&conn, &id, body.seconds) {
        Ok(completed) => Json(json!({ "ok": true, "completed": completed })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct CompletedBody {
    completed: bool,
}

pub async fn set_completed(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<CompletedBody>,
) -> Response {
    let conn = state.db_lock();
    match db::set_completed(&conn, &id, body.completed) {
        Ok(Some(ep)) => Json(json!({ "ok": true, "episode": ep })).into_response(),
        Ok(None) => api_error(StatusCode::NOT_FOUND, "单集不存在"),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct StarredBody {
    starred: bool,
}

pub async fn set_starred(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<StarredBody>,
) -> Response {
    let conn = state.db_lock();
    match db::set_starred(&conn, &id, body.starred) {
        Ok(Some(ep)) => Json(json!({ "ok": true, "episode": ep })).into_response(),
        Ok(None) => api_error(StatusCode::NOT_FOUND, "单集不存在"),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct ListenBody {
    seconds: f64,
    #[serde(default)]
    translated: bool,
}

pub async fn record_listen(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ListenBody>,
) -> Response {
    if !body.seconds.is_finite() || body.seconds <= 0.0 {
        return Json(json!({ "ok": true })).into_response();
    }
    let conn = state.db_lock();
    let show_id = match db::get_episode(&conn, &id) {
        Ok(Some(ep)) => ep.show_id,
        Ok(None) => return api_error(StatusCode::NOT_FOUND, "单集不存在"),
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    match db::log_listen(&conn, &id, &show_id, body.seconds, body.translated) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct ListensQuery {
    since: Option<String>,
}

pub async fn list_listens(
    State(state): State<Arc<AppState>>,
    Query(q): Query<ListensQuery>,
) -> Response {
    let since = q.since.as_deref().unwrap_or("");
    let conn = state.db_lock();
    match (db::listens_since(&conn, since), db::desk_stats(&conn)) {
        (Ok(items), Ok(desk)) => Json(json!({ "items": items, "desk": desk })).into_response(),
        (Err(e), _) | (_, Err(e)) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub async fn get_transcript(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let conn = state.db_lock();
    match db::get_transcript(&conn, &id) {
        Ok(tr) => Json(tr).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(crate) fn merge_youtube_video_info(
    primary: Result<youtube::VideoInfo, String>,
    ytdlp_res: Result<youtube::VideoInfo, String>,
    need_tracks: bool,
) -> Result<youtube::VideoInfo, String> {
    match (primary, ytdlp_res) {
        (Ok(base), Ok(extra)) => {
            if !extra.tracks.is_empty() || (!base.player_ok && extra.player_ok) {
                Ok(youtube::VideoInfo {
                    title: if base.title.is_empty() { extra.title } else { base.title },
                    author: if base.author.is_empty() { extra.author } else { base.author },
                    duration: base.duration.or(extra.duration),
                    published: base.published.or(extra.published),
                    description: if base.description.is_empty() {
                        extra.description
                    } else {
                        base.description
                    },
                    tracks: extra.tracks,
                    original_language: base.original_language.or(extra.original_language),
                    player_ok: extra.player_ok,
                })
            } else {
                Ok(base)
            }
        }
        (Ok(base), Err(ytdlp_err)) => {
            if need_tracks && base.tracks.is_empty() && !base.player_ok {
                Err(ytdlp_err)
            } else {
                Ok(base)
            }
        }
        (Err(_), Ok(extra)) => Ok(extra),
        (Err(e), Err(_)) => Err(e),
    }
}

pub(crate) async fn resolve_youtube_video_info(
    state: &AppState,
    video_id: &str,
    need_tracks: bool,
) -> Result<youtube::VideoInfo, String> {
    let primary = youtube::video_info(video_id).await.map_err(|e| e.to_string());
    let should_try_ytdlp = match &primary {
        Ok(info) => need_tracks && info.tracks.is_empty(),
        Err(_) => true,
    };
    if !should_try_ytdlp {
        return primary;
    }
    let data = state.data_dir.clone();
    let yt_login = state.yt_login.clone();
    let vid = video_id.to_string();
    let ytdlp_res = asr::with_ytdlp(&state.data_dir, move |bin| {
        let d = data.clone();
        let v = vid.clone();
        let login = yt_login.clone();
        async move { asr::youtube_video_info(&d, &bin, &v, login).await }
    })
    .await
    .map_err(|e| e.to_string());
    merge_youtube_video_info(primary, ytdlp_res, need_tracks)
}

pub async fn fetch_official_transcript(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let ep = {
        let conn = state.db_lock();
        match db::get_episode(&conn, &id) {
            Ok(Some(ep)) => ep,
            Ok(None) => return api_error(StatusCode::NOT_FOUND, "单集不存在"),
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };

    if let Some(video_id) = ep.video_id.as_deref() {
        if let Some((bvid, page)) = bilibili::parse_video_id(video_id) {
            let (segments, source, language, dur) =
                match bilibili::fetch_subtitles(&state.data_dir, bvid, page, state.yt_login.as_deref()).await {
                    Ok(v) => v,
                    Err(e) => {
                        let msg = e.to_string();
                        let status = if msg.contains("暂无") || msg.contains("暂未提供") || msg.contains("为空") {
                            StatusCode::NOT_FOUND
                        } else {
                            StatusCode::BAD_GATEWAY
                        };
                        return api_error(status, msg);
                    }
                };
            let tr = Transcript {
                episode_id: ep.id.clone(),
                source,
                language,
                segments,
            };
            let conn = state.db_lock();
            if let Err(e) = db::save_transcript(&conn, &tr) {
                return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
            }
            let mut backfilled_duration = None;
            if ep.duration.is_none_or(|d| d <= 0.0) {
                if let Some(d) = dur.filter(|&d| d.is_finite() && d > 0.0) {
                    if db::update_episode_duration_if_missing(&conn, &ep.id, d).unwrap_or(false) {
                        backfilled_duration = Some(d);
                    }
                }
            }
            return Json(json!({
                "transcript": tr,
                "duration": backfilled_duration,
            }))
            .into_response();
        }
        let info = match resolve_youtube_video_info(&state, video_id, true).await {
            Ok(i) => i,
            Err(msg) => return api_error(StatusCode::BAD_GATEWAY, msg),
        };
        let Some(chosen) = youtube::choose(&info.tracks, info.original_language.as_deref(), youtube::script_hint(&ep.title)).cloned() else {
            return api_error(StatusCode::NOT_FOUND, "该视频暂无可用的官方字幕");
        };
        let raw = match youtube::fetch_track_with_fallback(&chosen, &state.data_dir, state.yt_login.as_deref()).await {
            Ok(s) => s,
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e.to_string()),
        };
        let segments = transcript::resegment(transcript::clean(raw));
        if segments.is_empty() {
            return api_error(StatusCode::NOT_FOUND, "官方字幕内容为空");
        }
        let tr = Transcript {
            episode_id: ep.id.clone(),
            source: if chosen.auto { "youtube-auto".into() } else { "youtube".into() },
            language: chosen.language.clone(),
            segments,
        };

        let mut aligned_zh: Option<Vec<Option<String>>> = None;
        if let Some(zh_track) = youtube::official_chinese(&info.tracks, &chosen.language).cloned() {
            if let Ok(zh_raw) =
                youtube::fetch_track_with_fallback(&zh_track, &state.data_dir, state.yt_login.as_deref()).await
            {
                let items = youtube::align(&tr.segments, &transcript::clean(zh_raw));
                let covered = items.iter().filter(|x| x.is_some()).count();
                if covered * 2 >= tr.segments.len() {
                    aligned_zh = Some(items);
                }
            }
        }

        let conn = state.db_lock();
        if let Err(e) = db::save_transcript(&conn, &tr) {
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        let mut backfilled_duration = None;
        if ep.duration.is_none_or(|d| d <= 0.0) {
            if let Some(dur) = info.duration.filter(|&d| d.is_finite() && d > 0.0) {
                if db::update_episode_duration_if_missing(&conn, &ep.id, dur).unwrap_or(false) {
                    backfilled_duration = Some(dur);
                }
            }
        }
        if let Some(items) = &aligned_zh {
            if let Ok(payload) = serde_json::to_string(&json!({ "lang": "zh-CN", "items": items })) {
                let _ = db::set_blob(&conn, &ep.id, "translation", &payload);
            }
        }
        return Json(json!({
            "transcript": tr,
            "alignedTranslation": aligned_zh,
            "duration": backfilled_duration,
        }))
        .into_response();
    }

    if let Some(url) = ep.transcript_url.as_deref() {
        let body = match net::safe_get_text(url).await {
            Ok(b) => b,
            Err(e) if crate::ssrf::is_blocked_error(&e) => {
                return api_error(StatusCode::FORBIDDEN, e.to_string());
            }
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e.to_string()),
        };
        let parsed = if ep.transcript_type.as_deref().is_some_and(|t| t.contains("json")) || body.trim_start().starts_with('{') {
            transcript::parse_podcast_json(&body)
        } else {
            transcript::parse_cues(&body)
        };
        let segments = transcript::resegment(transcript::clean(parsed));
        if segments.is_empty() {
            return api_error(StatusCode::NOT_FOUND, "未从官方字幕链接解析出有效片段");
        }
        let tr = Transcript {
            episode_id: ep.id.clone(),
            source: "rss".into(),
            language: "und".into(),
            segments,
        };
        let conn = state.db_lock();
        if let Err(e) = db::save_transcript(&conn, &tr) {
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        return Json(json!({ "transcript": tr })).into_response();
    }

    api_error(StatusCode::NOT_FOUND, "该单集暂无官方字幕")
}

pub async fn get_blob(
    State(state): State<Arc<AppState>>,
    AxumPath((id, kind)): AxumPath<(String, String)>,
) -> Response {
    let conn = state.db_lock();
    match db::get_blob(&conn, &id, &kind) {
        Ok(data) => Json(json!({ "data": data })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct BlobBody {
    data: String,
}

pub async fn set_blob(
    State(state): State<Arc<AppState>>,
    AxumPath((id, kind)): AxumPath<(String, String)>,
    Json(body): Json<BlobBody>,
) -> Response {
    let conn = state.db_lock();
    match db::set_blob(&conn, &id, &kind, &body.data) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTextBody {
    title: Option<String>,
    text: String,
    format: Option<String>,
}

fn split_plain_paragraphs(raw: &str) -> Vec<String> {
    let cleaned = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n").trim().to_string();
    if cleaned.is_empty() {
        return vec![];
    }
    let mut blocks: Vec<String> = cleaned
        .split("\n\n")
        .map(|p| p.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect();
    if blocks.len() <= 2 && cleaned.lines().count() > 2 {
        blocks = cleaned.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
    }
    let mut out = Vec::new();
    for block in blocks {
        if block.chars().count() <= 350 {
            out.push(block);
            continue;
        }
        let approx_dur = (block.chars().count() as f64 / 7.5).max(10.0);
        for seg in transcript::split_timed(&block, 0.0, approx_dur) {
            if !seg.text.trim().is_empty() {
                out.push(seg.text);
            }
        }
    }
    out
}

pub(crate) fn build_imported_segments(raw: &str, format: &str) -> Result<(Vec<Segment>, String), String> {
    let cleaned = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err("导入的文本内容为空".into());
    }
    let fmt = format.trim().to_ascii_lowercase();
    let explicit_cues = fmt == "srt" || fmt == "vtt";
    let maybe_cues = (fmt.is_empty() || fmt == "auto") && trimmed.contains("-->");
    if explicit_cues || maybe_cues {
        let cues = transcript::resegment(transcript::clean(transcript::parse_cues(trimmed)));
        if !cues.is_empty() {
            return Ok((cues, fmt_or(&fmt, "cue")));
        }
        if explicit_cues {
            return Err("未能从 SRT/VTT 字幕中解析出有效时间轴与文本".into());
        }
    }
    let paragraphs = split_plain_paragraphs(trimmed);
    if paragraphs.is_empty() {
        return Err("未能切分出有效段落".into());
    }
    let mut cursor = 0.0;
    let mut segs = Vec::with_capacity(paragraphs.len());
    for p in paragraphs {
        let dur = (p.chars().count() as f64 / 7.5).clamp(5.0, 30.0);
        segs.push(Segment { start: cursor, end: cursor + dur, text: p });
        cursor += dur;
    }
    Ok((segs, "txt".into()))
}

fn fmt_or(fmt: &str, fallback: &str) -> String {
    if fmt == "srt" || fmt == "vtt" { fmt.to_string() } else { fallback.to_string() }
}

pub(crate) fn detect_script_lang(segs: &[Segment]) -> String {
    let mut total = 0usize;
    let mut cjk = 0usize;
    for s in segs {
        for ch in s.text.chars() {
            total += 1;
            if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
                cjk += 1;
            }
        }
    }
    if cjk * 100 > total.max(1) * 15 { "zh".into() } else { "en".into() }
}

pub async fn import_text(State(state): State<Arc<AppState>>, Json(body): Json<ImportTextBody>) -> Response {
    let fmt = body.format.as_deref().unwrap_or("auto");
    let (segments, detected_fmt) = match build_imported_segments(&body.text, fmt) {
        Ok(v) => v,
        Err(e) => return api_error(StatusCode::BAD_REQUEST, e),
    };
    let fallback_title: String = segments
        .first()
        .map(|s| s.text.chars().take(36).collect::<String>())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "导入文稿".into());
    let title = body
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(&fallback_title)
        .to_string();
    let content_hash = short_hash(body.text.trim(), 16);
    let ep_id = short_hash(&format!("import-text:{title}:{content_hash}"), 20);
    let duration = segments.last().map(|s| s.end);
    let ep = Episode {
        id: ep_id.clone(),
        show_id: "single".into(),
        guid: format!("import:{content_hash}"),
        title,
        published: None,
        duration,
        notes: Some(format!("手动导入文稿（{detected_fmt}），共 {} 段", segments.len())),
        has_transcript: true,
        touched_at: Some(now_ms()),
        ..Default::default()
    };
    let tr = Transcript {
        episode_id: ep_id.clone(),
        source: "import".into(),
        language: detect_script_lang(&segments),
        segments,
    };
    let saved_ep = {
        let mut conn = state.db_lock();
        if let Err(e) = db::upsert_episodes(&mut conn, std::slice::from_ref(&ep)) {
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        if let Err(e) = db::save_transcript(&conn, &tr) {
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        db::get_episode(&conn, &ep_id).ok().flatten().unwrap_or(ep)
    };
    Json(json!({ "episode": saved_ep, "transcript": tr })).into_response()
}

pub(crate) fn allowed_media_ext(filename: &str) -> Option<String> {
    let ext = std::path::Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "opus" | "mp4" | "webm" | "mov" | "mkv"
    )
    .then_some(ext)
}

pub async fn import_media(State(state): State<Arc<AppState>>, mut multipart: Multipart) -> Response {
    let media_dir = state.data_dir.join("media");
    if let Err(e) = tokio::fs::create_dir_all(&media_dir).await {
        return api_error(StatusCode::INTERNAL_SERVER_ERROR, format!("创建媒体目录失败：{e}"));
    }

    let mut custom_title: Option<String> = None;
    let mut saved_file: Option<(String, String, String, PathBuf, u64)> = None;

    loop {
        let next = match multipart.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => {
                if let Some((_, _, _, path, _)) = &saved_file {
                    let _ = tokio::fs::remove_file(path).await;
                }
                return api_error(StatusCode::BAD_REQUEST, format!("读取上传数据失败：{e}"));
            }
        };
        let name = next.name().unwrap_or("").to_string();
        if name == "title" {
            if let Ok(t) = next.text().await {
                let t = t.trim().to_string();
                if !t.is_empty() {
                    custom_title = Some(t);
                }
            }
            continue;
        }
        if name == "file" {
            let orig_name = next.file_name().unwrap_or("media").to_string();
            let Some(ext) = allowed_media_ext(&orig_name) else {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "不支持的格式；支持 mp3 / m4a / aac / wav / flac / ogg / opus / mp4 / webm / mov / mkv",
                );
            };
            let ep_id = format!("m_{}", short_hash(&uuid::Uuid::new_v4().to_string(), 18));
            let dest = media_dir.join(format!("{ep_id}.{ext}"));
            let mut file = match tokio::fs::File::create(&dest).await {
                Ok(f) => f,
                Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, format!("保存文件失败：{e}")),
            };
            let mut size = 0u64;
            let mut field = next;
            loop {
                match field.chunk().await {
                    Ok(Some(chunk)) => {
                        size += chunk.len() as u64;
                        if let Err(e) = file.write_all(&chunk).await {
                            drop(file);
                            let _ = tokio::fs::remove_file(&dest).await;
                            return api_error(StatusCode::INTERNAL_SERVER_ERROR, format!("写入媒体文件失败：{e}"));
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        drop(file);
                        let _ = tokio::fs::remove_file(&dest).await;
                        return api_error(StatusCode::BAD_REQUEST, format!("读取上传分片失败：{e}"));
                    }
                }
            }
            if let Err(e) = file.flush().await {
                let _ = tokio::fs::remove_file(&dest).await;
                return api_error(StatusCode::INTERNAL_SERVER_ERROR, format!("落盘失败：{e}"));
            }
            if size == 0 {
                let _ = tokio::fs::remove_file(&dest).await;
                return api_error(StatusCode::BAD_REQUEST, "上传的音视频文件为空");
            }
            let stem = std::path::Path::new(&orig_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("本地音视频")
                .to_string();
            if let Some((_, _, _, prev_path, _)) = saved_file.take() {
                let _ = tokio::fs::remove_file(prev_path).await;
            }
            saved_file = Some((ep_id, ext, stem, dest, size));
        }
    }

    let Some((ep_id, ext, stem, _, size)) = saved_file else {
        return api_error(StatusCode::BAD_REQUEST, "请选择要导入的音视频文件");
    };
    let title = custom_title.unwrap_or(stem);
    let ep = Episode {
        id: ep_id.clone(),
        show_id: "single".into(),
        guid: ep_id.clone(),
        title,
        published: None,
        audio_url: Some(format!("/api/media/{ep_id}.{ext}")),
        notes: Some(format!("本地导入媒体文件（.{ext}，{:.1} MB）", size as f64 / 1_048_576.0)),
        touched_at: Some(now_ms()),
        ..Default::default()
    };
    let saved = {
        let mut conn = state.db_lock();
        if let Err(e) = db::upsert_episodes(&mut conn, std::slice::from_ref(&ep)) {
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        db::get_episode(&conn, &ep_id).ok().flatten().unwrap_or(ep)
    };
    Json(json!({ "episode": saved })).into_response()
}

#[derive(Deserialize)]
pub struct StreamQuery {
    fresh: Option<bool>,
}

pub async fn episode_stream_url(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<StreamQuery>,
) -> Response {
    let (video_id, existing_dur) = {
        let conn = state.db_lock();
        match db::get_episode(&conn, &id) {
            Ok(Some(ep)) => match ep.video_id {
                Some(vid) => (vid, ep.duration),
                None => return api_error(StatusCode::BAD_REQUEST, "该单集不是在线视频"),
            },
            Ok(None) => return api_error(StatusCode::NOT_FOUND, "单集不存在"),
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };
    let fresh = q.fresh.unwrap_or(false);
    if let Some((bvid, page)) = bilibili::parse_video_id(&video_id) {
        return match bilibili::fetch_play_candidates(
            &state.data_dir,
            bvid,
            page,
            80,
            fresh,
            state.yt_login.as_deref(),
        )
        .await
        {
            Ok(play) => {
                let mut backfilled_dur = None;
                if existing_dur.is_none_or(|d| d <= 0.0) {
                    if let Some(dur) = play.duration.filter(|&d| d.is_finite() && d > 0.0) {
                        let conn = state.db_lock();
                        if db::update_episode_duration_if_missing(&conn, &id, dur).unwrap_or(false) {
                            backfilled_dur = Some(dur);
                        }
                    }
                }
                let nonce = now_ms();
                Json(json!({
                    "url": format!("/api/episodes/{id}/bili-stream?v={nonce}"),
                    "duration": backfilled_dur,
                }))
                .into_response()
            }
            Err(e) => api_error(StatusCode::BAD_GATEWAY, e.to_string()),
        };
    }
    let data = state.data_dir.clone();
    let yt_login = state.yt_login.clone();
    match asr::with_ytdlp(&state.data_dir, |bin| {
        let d = data.clone();
        let vid = video_id.clone();
        let login = yt_login.clone();
        async move { asr::youtube_stream_url(&d, &bin, &vid, fresh, login).await }
    })
    .await
    {
        Ok(stream) => {
            let mut backfilled_dur = None;
            if existing_dur.is_none_or(|d| d <= 0.0) {
                if let Some(dur) = stream.duration.filter(|&d| d.is_finite() && d > 0.0) {
                    let conn = state.db_lock();
                    if db::update_episode_duration_if_missing(&conn, &id, dur).unwrap_or(false) {
                        backfilled_dur = Some(dur);
                    }
                }
            }
            Json(json!({ "url": stream.url, "duration": backfilled_dur })).into_response()
        }
        Err(e) => api_error(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

fn build_stream_proxy_response(res: reqwest::Response, fallback_ct: &'static str) -> Response {
    let status = res.status();
    let mut builder = Response::builder().status(status);
    let raw_ct = res
        .headers()
        .get(header::CONTENT_TYPE.as_str())
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase());
    let use_fallback_ct = raw_ct
        .as_deref()
        .is_none_or(|ct| ct.is_empty() || ct.starts_with("application/octet-stream"));
    for h in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if h == header::CONTENT_TYPE && use_fallback_ct {
            continue;
        }
        if let Some(val) = res.headers().get(h.as_str()) {
            builder = builder.header(h, val.clone());
        }
    }
    if res.headers().get(header::ACCEPT_RANGES.as_str()).is_none() {
        builder = builder.header(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    if use_fallback_ct {
        builder = builder.header(header::CONTENT_TYPE, HeaderValue::from_static(fallback_ct));
    }
    builder
        .body(Body::from_stream(res.bytes_stream()))
        .unwrap_or_else(|_| api_error(StatusCode::BAD_GATEWAY, "构造流响应失败"))
}

fn infer_audio_content_type(url: &str) -> &'static str {
    let clean = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    if clean.ends_with(".m4a") || clean.ends_with(".mp4") {
        "audio/mp4"
    } else if clean.ends_with(".aac") {
        "audio/aac"
    } else if clean.ends_with(".ogg") || clean.ends_with(".opus") {
        "audio/ogg"
    } else if clean.ends_with(".wav") {
        "audio/wav"
    } else if clean.ends_with(".flac") {
        "audio/flac"
    } else if clean.ends_with(".webm") {
        "audio/webm"
    } else {
        "audio/mpeg"
    }
}

pub async fn episode_audio_proxy(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    req_headers: HeaderMap,
) -> Response {
    let audio_url = {
        let conn = state.db_lock();
        match db::get_episode(&conn, &id) {
            Ok(Some(ep)) => ep.audio_url.unwrap_or_default(),
            Ok(None) => return api_error(StatusCode::NOT_FOUND, "单集不存在"),
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };
    let trimmed = audio_url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return api_error(StatusCode::BAD_REQUEST, "该单集不是远程音频地址");
    }
    // SSRF guard: audio_url comes from feed data, which a malicious feed could
    // point at loopback/private/metadata addresses. Validate the initial URL and
    // every redirect hop *before* sending any request.
    if let Err(e) = crate::ssrf::ensure_public_http_url(trimmed).await {
        return api_error(StatusCode::FORBIDDEN, e.to_string());
    }
    let mut extra_headers = HeaderMap::new();
    if let Some(r) = req_headers.get(header::RANGE) {
        extra_headers.insert(header::RANGE, r.clone());
    }
    let fallback_ct = infer_audio_content_type(trimmed);
    let clients = if net::effective_proxy().is_empty() {
        vec![net::direct_no_redirect_client()]
    } else {
        vec![net::no_redirect_client(), net::direct_no_redirect_client()]
    };
    for client in clients {
        let res = match crate::ssrf::safe_get_with_headers(
            &client,
            trimmed,
            (!extra_headers.is_empty()).then_some(&extra_headers),
            std::time::Duration::from_secs(12),
        )
        .await
        {
            Ok(r) => r,
            Err(e) if crate::ssrf::is_blocked_error(&e) => {
                return api_error(StatusCode::FORBIDDEN, e.to_string());
            }
            Err(_) => continue,
        };
        let status = res.status();
        if status.is_success() || status == reqwest::StatusCode::PARTIAL_CONTENT {
            return build_stream_proxy_response(res, fallback_ct);
        }
    }
    api_error(StatusCode::BAD_GATEWAY, "音频流读取失败，请检查网络或代理设置")
}

pub async fn bili_media_proxy(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    req_headers: HeaderMap,
) -> Response {
    let video_id = {
        let conn = state.db_lock();
        match db::get_episode(&conn, &id) {
            Ok(Some(ep)) => ep.video_id.unwrap_or_default(),
            Ok(None) => return api_error(StatusCode::NOT_FOUND, "单集不存在"),
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    };
    let Some((bvid, page)) = bilibili::parse_video_id(&video_id) else {
        return api_error(StatusCode::BAD_REQUEST, "该单集不是 B站视频");
    };
    let range_header = req_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    for fresh in [false, true] {
        let Ok(play) = bilibili::fetch_play_candidates(
            &state.data_dir,
            bvid,
            page,
            80,
            fresh,
            state.yt_login.as_deref(),
        )
        .await
        else {
            continue;
        };
        for upstream_url in &play.urls {
            for client in bilibili::http_clients() {
                let mut req = client
                    .get(upstream_url)
                    .header("User-Agent", bilibili::BILI_UA)
                    .header("Referer", bilibili::BILI_REFERER);
                if let Some(ck) = &play.cookie {
                    req = req.header("Cookie", ck);
                }
                if let Some(r) = &range_header {
                    req = req.header(header::RANGE, r);
                }
                let Ok(Ok(res)) = tokio::time::timeout(std::time::Duration::from_secs(10), req.send()).await else {
                    continue;
                };
                let status = res.status();
                if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
                    continue;
                }
                return build_stream_proxy_response(res, "video/mp4");
            }
        }
    }
    api_error(StatusCode::BAD_GATEWAY, "B站视频流读取失败或已过期，请重试")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    #[test]
    fn imports_srt_and_plain_text_cleanly() {
        let srt = "1\n00:00:01,000 --> 00:00:03,000\nFirst sentence.\n\n2\n00:00:03,500 --> 00:00:06,000\nSecond sentence.";
        let (segs, fmt) = build_imported_segments(srt, "auto").unwrap();
        assert_eq!(fmt, "cue");
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].text, "First sentence.");

        let txt = "第一段内容。\n\n第二段内容在这里，用来检查段落切分与合成时间戳。";
        let (segs2, fmt2) = build_imported_segments(txt, "auto").unwrap();
        assert_eq!(fmt2, "txt");
        assert_eq!(segs2.len(), 2);
        assert_eq!(segs2[0].start, 0.0);
        assert!(segs2[1].start >= 5.0);
    }

    #[test]
    fn validates_media_extensions() {
        assert_eq!(allowed_media_ext("Podcast.MP3").as_deref(), Some("mp3"));
        assert_eq!(allowed_media_ext("talk.m4a").as_deref(), Some("m4a"));
        assert_eq!(allowed_media_ext("video.mp4").as_deref(), Some("mp4"));
        assert_eq!(allowed_media_ext("script.exe"), None);
    }

    #[test]
    fn merge_youtube_video_info_surfaces_ytdlp_error_when_primary_had_no_playable_player() {
        let meta_only = youtube::VideoInfo {
            title: "Demo".into(),
            author: "Ch".into(),
            duration: None,
            published: None,
            description: String::new(),
            tracks: vec![],
            original_language: None,
            player_ok: false,
        };
        let err = merge_youtube_video_info(
            Ok(meta_only.clone()),
            Err("YouTube 触发了「确认不是机器人」校验".into()),
            true,
        )
        .err()
        .unwrap();
        assert!(err.contains("机器人"));

        // When adding an episode (need_tracks = false), keep metadata so the item still enters library.
        assert!(merge_youtube_video_info(Ok(meta_only), Err("bot".into()), false).is_ok());

        // When primary player succeeded cleanly with 0 tracks, keep Ok so caller reports captionless video.
        let playable_no_subs = youtube::VideoInfo {
            title: "No Subs".into(),
            author: "Ch".into(),
            duration: Some(60.0),
            published: None,
            description: String::new(),
            tracks: vec![],
            original_language: None,
            player_ok: true,
        };
        let kept = merge_youtube_video_info(Ok(playable_no_subs), Err("timeout".into()), true).unwrap();
        assert!(kept.tracks.is_empty());
    }

    #[tokio::test]
    async fn get_episode_returns_immediately_without_waiting_for_yt_pub_backfill() {
        let path = std::env::temp_dir().join(format!("pdesk-ep-test-{}.sqlite", uuid::Uuid::new_v4()));
        let mut conn = db::open(&path).unwrap();
        let ep = Episode {
            id: "ep-old-yt".into(),
            show_id: "single".into(),
            guid: "vid-old".into(),
            title: "Old Video".into(),
            video_id: Some("dQw4w9WgXcQ".into()),
            ..Default::default()
        };
        db::upsert_episodes(&mut conn, std::slice::from_ref(&ep)).unwrap();
        let state = Arc::new(AppState {
            db: Mutex::new(conn),
            data_dir: std::env::temp_dir(),
            port: 14327,
            jobs: Mutex::new(HashMap::new()),
            pub_backfills: Mutex::new(HashSet::new()),
            quit_tx: Mutex::new(None),
            yt_login: None,
        });

        let start = std::time::Instant::now();
        let resp = get_episode(State(state.clone()), AxumPath("ep-old-yt".into())).await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(start.elapsed() < std::time::Duration::from_millis(500));

        // Second immediate call should not panic or block; pub_backfills deduplicates in-flight work.
        let resp2 = get_episode(State(state.clone()), AxumPath("ep-old-yt".into())).await;
        assert_eq!(resp2.status(), StatusCode::OK);

        drop(state);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }
}
