use super::{api_error, AppState};
use crate::{bilibili, db, feeds, model::*, youtube};
use axum::{
    extract::{Path as AxumPath, Query, State},
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

#[derive(Deserialize)]
pub struct SubscriptionInput {
    input: String,
}

async fn single_youtube(state: &AppState, video_id: &str) -> Result<Episode, String> {
    let info = super::episodes::resolve_youtube_video_info(state, video_id, false).await?;
    let ep = Episode {
        id: short_hash(&format!("single:{video_id}"), 20),
        show_id: "single".into(),
        guid: video_id.into(),
        title: if info.title.is_empty() { video_id.to_string() } else { info.title },
        published: info.published,
        duration: info.duration,
        video_id: Some(video_id.into()),
        link: Some(format!("https://www.youtube.com/watch?v={video_id}")),
        cover: Some(format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg")),
        notes: Some(format!("{}\n\n{}", info.author, info.description)),
        touched_at: Some(now_ms()),
        ..Default::default()
    };
    let mut conn = state.db_lock();
    db::upsert_episodes(&mut conn, std::slice::from_ref(&ep)).map_err(|e| e.to_string())?;
    let _ = db::set_blob(&conn, &ep.id, "yt-pub-v1", "1");
    Ok(db::get_episode(&conn, &ep.id).map_err(|e| e.to_string())?.unwrap_or(ep))
}

const YT_RSS_REFRESH_TIMEOUT_SECS: u64 = 7;
const YT_PAGE_REFRESH_TIMEOUT_SECS: u64 = 15;
const MAX_SYNC_PUB_CALIBRATE: usize = 12;

fn normalize_episodes_for_show(show_id: &str, eps: &mut Vec<Episode>) {
    let mut seen = HashSet::with_capacity(eps.len());
    let mut out = Vec::with_capacity(eps.len());
    for mut ep in std::mem::take(eps) {
        ep.show_id = show_id.to_string();
        ep.id = short_hash(&format!("{show_id}:{}", ep.guid), 20);
        if seen.insert(ep.id.clone()) {
            out.push(ep);
        }
    }
    *eps = out;
}

async fn fetch_feed_with_fallback(url: &str, kind: &str) -> Result<(Show, Vec<Episode>), String> {
    match feeds::fetch_show(url, kind).await {
        Ok(pair) if !pair.1.is_empty() => Ok(pair),
        other if url.contains("playlist_id=UULF") => {
            let all = url.replace("playlist_id=UULF", "channel_id=UC");
            match feeds::fetch_show(&all, kind).await {
                Ok((mut show, mut eps)) => {
                    let canonical_id = short_hash(url, 16);
                    show.id = canonical_id.clone();
                    show.feed_url = url.to_string();
                    normalize_episodes_for_show(&canonical_id, &mut eps);
                    Ok((show, eps))
                }
                Err(err) => Err(other.err().map(|e| e.to_string()).unwrap_or_else(|| err.to_string())),
            }
        }
        Ok(pair) => Ok(pair),
        Err(e) => Err(e.to_string()),
    }
}

fn page_video_to_episode(show_id: &str, pv: &youtube::PageVideo) -> Episode {
    Episode {
        id: short_hash(&format!("{show_id}:{}", pv.video_id), 20),
        show_id: show_id.to_string(),
        guid: pv.video_id.clone(),
        title: pv.title.clone(),
        published: pv.published,
        duration: pv.duration,
        video_id: Some(pv.video_id.clone()),
        link: Some(format!("https://www.youtube.com/watch?v={}", pv.video_id)),
        cover: Some(pv.cover.clone()),
        ..Default::default()
    }
}

async fn single_bilibili(state: &AppState, target: &bilibili::BiliTarget) -> Result<Episode, String> {
    let cookie = bilibili::resolve_cookie_header(&state.data_dir, state.yt_login.as_deref());
    let view = bilibili::fetch_view(target, cookie.as_deref())
        .await
        .map_err(|e| e.to_string())?;
    let ep = bilibili::to_episode(&view);
    let mut conn = state.db_lock();
    db::upsert_episodes(&mut conn, std::slice::from_ref(&ep)).map_err(|e| e.to_string())?;
    Ok(db::get_episode(&conn, &ep.id).map_err(|e| e.to_string())?.unwrap_or(ep))
}

fn direct_media_title(url: &str) -> String {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    let segment = clean.rsplit('/').next().unwrap_or("");
    let decoded = urlencoding::decode(segment).map(|s| s.into_owned()).unwrap_or_else(|_| segment.to_string());
    let stem = std::path::Path::new(&decoded)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    stem.unwrap_or("在线音视频").chars().take(120).collect()
}

const YT_PAGE_SLICE: usize = 30;

fn single_direct_media(state: &AppState, url: &str) -> Result<Episode, String> {
    let ep = Episode {
        id: short_hash(&format!("single:url:{url}"), 20),
        show_id: "single".into(),
        guid: url.to_string(),
        title: direct_media_title(url),
        published: None,
        audio_url: Some(url.to_string()),
        link: Some(url.to_string()),
        notes: Some(format!("在线音视频直链：{url}")),
        touched_at: Some(now_ms()),
        ..Default::default()
    };
    let mut conn = state.db_lock();
    db::upsert_episodes(&mut conn, std::slice::from_ref(&ep)).map_err(|e| e.to_string())?;
    Ok(db::get_episode(&conn, &ep.id).map_err(|e| e.to_string())?.unwrap_or(ep))
}

fn slice_page_items(mut items: Vec<youtube::PageVideo>, limit: usize) -> (Vec<youtube::PageVideo>, Vec<youtube::PageVideo>) {
    let split = limit.min(items.len());
    let tail = items.split_off(split);
    (items, tail)
}

fn build_cont_state(
    batch: &youtube::PageBatch,
    buffered: Vec<youtube::PageVideo>,
) -> Option<youtube::ContinuationState> {
    batch.api_key.as_ref().map(|key| {
        let exhausted = buffered.is_empty() && batch.continuation.is_none();
        youtube::ContinuationState {
            token: batch.continuation.clone(),
            api_key: key.clone(),
            client_version: batch
                .client_version
                .clone()
                .unwrap_or_else(|| "2.20250101.00.00".to_string()),
            exhausted,
            buffered,
        }
    })
}

struct BackfillGuard {
    state: Arc<AppState>,
    show_id: String,
}

impl Drop for BackfillGuard {
    fn drop(&mut self) {
        self.state
            .pub_backfills
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.show_id);
    }
}

/// Low-concurrency background calibration for YouTube channel episodes lacking exact `publishDate`.
pub(crate) fn spawn_youtube_pub_backfill(state: Arc<AppState>, show_id: String) {
    {
        let mut active = state.pub_backfills.lock().unwrap_or_else(|e| e.into_inner());
        if !active.insert(show_id.clone()) {
            return;
        }
    }
    tokio::spawn(async move {
        let _guard = BackfillGuard {
            state: state.clone(),
            show_id: show_id.clone(),
        };
        let targets = {
            let conn = state.db_lock();
            if db::get_show(&conn, &show_id).ok().flatten().is_none_or(|s| s.kind != "youtube") {
                return;
            }
            db::list_youtube_episodes_needing_pub_date(&conn, &show_id, 120).unwrap_or_default()
        };
        if targets.is_empty() {
            return;
        }
        for chunk in targets.chunks(3) {
            let still_exists = {
                let conn = state.db_lock();
                db::get_show(&conn, &show_id).ok().flatten().is_some()
            };
            if !still_exists {
                break;
            }
            let mut handles = Vec::with_capacity(chunk.len());
            for (ep_id, vid) in chunk {
                let ep_id = ep_id.clone();
                let vid = vid.clone();
                handles.push(tokio::spawn(async move {
                    (ep_id, youtube::fetch_publish_date(&vid).await)
                }));
            }
            for h in handles {
                if let Ok((ep_id, Some(ts))) = h.await {
                    let conn = state.db_lock();
                    let _ = db::update_episode_published(&conn, &ep_id, Some(ts));
                    let _ = db::set_blob(&conn, &ep_id, "yt-pub-v1", "1");
                }
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    });
}

async fn fetch_youtube_initial(
    url: &str,
) -> Result<(Show, Vec<Episode>, Option<youtube::ContinuationState>, Vec<String>), String> {
    let (rss_res, page_res) = tokio::join!(
        fetch_feed_with_fallback(url, "youtube"),
        youtube::fetch_channel_initial(url),
    );
    match (rss_res, page_res) {
        (Ok((mut show, mut rss_eps)), Ok(batch)) => {
            if let Some(av) = &batch.avatar {
                show.cover = Some(av.clone());
            }
            if let Some(desc) = &batch.description {
                show.description = Some(desc.clone());
            }
            if show.title.trim().is_empty() {
                if let Some(t) = &batch.title {
                    show.title = t.clone();
                }
            }
            if show.author.is_none() {
                show.author = batch.author.clone();
            }
            let page_map: HashMap<&str, &youtube::PageVideo> = batch
                .items
                .iter()
                .map(|pv| (pv.video_id.as_str(), pv))
                .collect();
            let mut seen: HashSet<String> = HashSet::new();
            let mut exact_ids: Vec<String> = Vec::new();
            for ep in &mut rss_eps {
                if ep.published.is_some() {
                    exact_ids.push(ep.id.clone());
                }
                if let Some(vid) = ep.video_id.as_deref() {
                    seen.insert(vid.to_string());
                    if let Some(pv) = page_map.get(vid) {
                        ep.duration = ep.duration.or(pv.duration);
                        ep.cover = Some(pv.cover.clone());
                    }
                }
            }
            let mut extra: Vec<youtube::PageVideo> = Vec::new();
            for pv in &batch.items {
                if seen.insert(pv.video_id.clone()) {
                    extra.push(pv.clone());
                }
            }
            let take_n = YT_PAGE_SLICE.saturating_sub(rss_eps.len());
            let (head, tail) = slice_page_items(extra, take_n);
            for pv in &head {
                rss_eps.push(page_video_to_episode(&show.id, pv));
            }
            let cont = build_cont_state(&batch, tail);
            Ok((show, rss_eps, cont, exact_ids))
        }
        (Ok((show, rss_eps)), Err(_)) => {
            let exact_ids = rss_eps.iter().filter(|e| e.published.is_some()).map(|e| e.id.clone()).collect();
            Ok((show, rss_eps, None, exact_ids))
        }
        (Err(rss_err), Ok(batch)) => {
            if batch.items.is_empty() {
                return Err(rss_err);
            }
            let show_id = short_hash(url, 16);
            let show = Show {
                id: show_id.clone(),
                kind: "youtube".into(),
                title: batch.title.clone().unwrap_or_else(|| "YouTube 频道".into()),
                author: batch.author.clone(),
                cover: batch.avatar.clone().or_else(|| batch.items.first().map(|i| i.cover.clone())),
                feed_url: url.to_string(),
                link: batch.link.clone(),
                description: batch.description.clone(),
                updated_at: now_ms(),
                unplayed: 0,
            };
            let (head, tail) = slice_page_items(batch.items.clone(), YT_PAGE_SLICE);
            let eps: Vec<Episode> = head.iter().map(|pv| page_video_to_episode(&show_id, pv)).collect();
            let cont = build_cont_state(&batch, tail);
            Ok((show, eps, cont, Vec::new()))
        }
        (Err(e), Err(_)) => Err(e),
    }
}

fn preserve_youtube_show_meta(existing: &Show, fresh: &mut Show) {
    if existing.kind == "youtube" {
        if !existing.title.trim().is_empty() {
            fresh.title = existing.title.clone();
        }
        if fresh.author.as_deref().is_none_or(|a| a.trim().is_empty()) {
            fresh.author = existing.author.clone();
        }
        if existing.cover.as_deref().is_some_and(|c| c.contains("yt3."))
            && fresh.cover.as_deref().is_none_or(|c| !c.contains("yt3."))
        {
            fresh.cover = existing.cover.clone();
        }
        if fresh.description.is_none() {
            fresh.description = existing.description.clone();
        }
        if fresh.link.is_none() {
            fresh.link = existing.link.clone();
        }
    }
}

struct RefreshOutcome {
    show: Show,
    exact_eps: Vec<Episode>,
    page_eps: Vec<Episode>,
    exact_pub_ids: Vec<String>,
    init_cont: Option<youtube::ContinuationState>,
}

fn read_youtube_cont_info(conn: &rusqlite::Connection, show_id: &str) -> (HashSet<String>, bool) {
    match db::get_blob(conn, show_id, "yt-cont").ok().flatten() {
        Some(raw) => {
            let buffered = serde_json::from_str::<youtube::ContinuationState>(&raw)
                .map(|c| c.buffered.into_iter().map(|v| v.video_id).collect())
                .unwrap_or_default();
            (buffered, true)
        }
        None => (HashSet::new(), false),
    }
}

fn merge_youtube_refresh(
    existing: &Show,
    rss_res: Result<(Show, Vec<Episode>), String>,
    page_res: Result<youtube::PageBatch, String>,
    buffered_vids: &HashSet<String>,
    has_existing_cont: bool,
) -> Result<RefreshOutcome, String> {
    let (rss_pair, rss_err) = match rss_res {
        Ok(pair) => (Some(pair), None),
        Err(e) => (None, Some(e)),
    };
    let (page_batch, page_err) = match page_res {
        Ok(batch) => (Some(batch), None),
        Err(e) => (None, Some(e)),
    };
    if rss_pair.is_none() && page_batch.is_none() {
        return Err(rss_err.or(page_err).unwrap_or_else(|| "YouTube 频道刷新失败".into()));
    }

    let mut show = existing.clone();
    show.updated_at = now_ms();

    let mut exact_eps = Vec::new();
    let mut exact_pub_ids = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut seen_vids = HashSet::new();

    if let Some((rss_show, mut rss_eps)) = rss_pair {
        normalize_episodes_for_show(&existing.id, &mut rss_eps);
        if show.title.trim().is_empty() && !rss_show.title.trim().is_empty() {
            show.title = rss_show.title;
        }
        if show.author.as_deref().is_none_or(|a| a.trim().is_empty()) {
            show.author = rss_show.author;
        }
        if show.cover.is_none() {
            show.cover = rss_show.cover;
        }
        if show.link.is_none() {
            show.link = rss_show.link;
        }
        if show.description.is_none() {
            show.description = rss_show.description;
        }

        let page_map: HashMap<&str, &youtube::PageVideo> = page_batch
            .as_ref()
            .map(|b| b.items.iter().map(|pv| (pv.video_id.as_str(), pv)).collect())
            .unwrap_or_default();

        for mut ep in rss_eps {
            if !seen_ids.insert(ep.id.clone()) {
                continue;
            }
            if let Some(vid) = ep.video_id.as_deref() {
                seen_vids.insert(vid.to_string());
                if let Some(pv) = page_map.get(vid) {
                    ep.duration = ep.duration.or(pv.duration);
                    ep.cover = Some(pv.cover.clone());
                }
            }
            if ep.published.is_some() {
                exact_pub_ids.push(ep.id.clone());
            }
            exact_eps.push(ep);
        }
    }

    let mut page_eps = Vec::new();
    let mut init_cont = None;

    if let Some(batch) = page_batch {
        if let Some(av) = &batch.avatar {
            show.cover = Some(av.clone());
        } else if show.cover.is_none() {
            show.cover = batch.items.first().map(|i| i.cover.clone());
        }
        if let Some(desc) = &batch.description {
            show.description = Some(desc.clone());
        }
        if show.title.trim().is_empty() {
            if let Some(t) = &batch.title {
                if !t.trim().is_empty() {
                    show.title = t.clone();
                }
            }
        }
        if show.author.as_deref().is_none_or(|a| a.trim().is_empty()) {
            show.author = batch.author.clone();
        }
        if show.link.is_none() {
            show.link = batch.link.clone();
        }

        let mut candidates = Vec::new();
        for pv in &batch.items {
            if buffered_vids.contains(&pv.video_id) {
                continue;
            }
            if seen_vids.insert(pv.video_id.clone()) {
                candidates.push(pv.clone());
            }
        }

        if has_existing_cont {
            for pv in &candidates {
                let ep = page_video_to_episode(&existing.id, pv);
                if seen_ids.insert(ep.id.clone()) {
                    page_eps.push(ep);
                }
            }
        } else {
            let take_n = YT_PAGE_SLICE.saturating_sub(exact_eps.len());
            let (head, tail) = slice_page_items(candidates, take_n);
            for pv in &head {
                let ep = page_video_to_episode(&existing.id, pv);
                if seen_ids.insert(ep.id.clone()) {
                    page_eps.push(ep);
                }
            }
            init_cont = build_cont_state(&batch, tail);
        }
    }

    preserve_youtube_show_meta(existing, &mut show);

    if exact_eps.is_empty() && page_eps.is_empty() {
        if let Some(err) = rss_err.or(page_err) {
            return Err(err);
        }
    }

    Ok(RefreshOutcome {
        show,
        exact_eps,
        page_eps,
        exact_pub_ids,
        init_cont,
    })
}

async fn fetch_youtube_refresh(
    existing: &Show,
    buffered_vids: &HashSet<String>,
    has_existing_cont: bool,
) -> Result<RefreshOutcome, String> {
    let rss_fut = async {
        match tokio::time::timeout(
            Duration::from_secs(YT_RSS_REFRESH_TIMEOUT_SECS),
            fetch_feed_with_fallback(&existing.feed_url, "youtube"),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => Err("YouTube RSS 请求超时".into()),
        }
    };
    let page_fut = async {
        match tokio::time::timeout(
            Duration::from_secs(YT_PAGE_REFRESH_TIMEOUT_SECS),
            youtube::fetch_channel_initial(&existing.feed_url),
        )
        .await
        {
            Ok(Ok(batch)) => Ok(batch),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("YouTube 页面请求超时".into()),
        }
    };
    let (rss_res, page_res) = tokio::join!(rss_fut, page_fut);
    merge_youtube_refresh(existing, rss_res, page_res, buffered_vids, has_existing_cont)
}

async fn fetch_show_refresh(
    existing: &Show,
    buffered_vids: &HashSet<String>,
    has_existing_cont: bool,
) -> Result<RefreshOutcome, String> {
    if existing.kind == "youtube" {
        return fetch_youtube_refresh(existing, buffered_vids, has_existing_cont).await;
    }
    let (mut show, mut eps) = fetch_feed_with_fallback(&existing.feed_url, &existing.kind).await?;
    show.id = existing.id.clone();
    show.kind = existing.kind.clone();
    normalize_episodes_for_show(&existing.id, &mut eps);
    Ok(RefreshOutcome {
        show,
        exact_eps: eps,
        page_eps: Vec::new(),
        exact_pub_ids: Vec::new(),
        init_cont: None,
    })
}

fn persist_refresh_outcome(
    state: &AppState,
    outcome: &RefreshOutcome,
) -> Result<(usize, Vec<(String, String)>), String> {
    if outcome.exact_eps.is_empty() && outcome.page_eps.is_empty() {
        return Ok((0, Vec::new()));
    }
    let mut conn = state.db_lock();
    db::upsert_show(&conn, &outcome.show).map_err(|e| e.to_string())?;
    let (new_exact, new_page_targets) =
        db::upsert_refresh_episodes(&mut conn, &outcome.exact_eps, &outcome.page_eps)
            .map_err(|e| e.to_string())?;
    if !outcome.exact_pub_ids.is_empty() {
        let _ = db::mark_episodes_pub_verified(&mut conn, &outcome.exact_pub_ids);
    }
    if let Some(cont) = &outcome.init_cont {
        if let Ok(raw) = serde_json::to_string(cont) {
            let _ = db::set_blob(&conn, &outcome.show.id, "yt-cont", &raw);
        }
    }
    Ok((new_exact.len() + new_page_targets.len(), new_page_targets))
}

async fn calibrate_new_youtube_pub_dates(state: &Arc<AppState>, targets: Vec<(String, String)>) {
    if targets.is_empty() {
        return;
    }
    let capped: Vec<(String, String)> = targets.into_iter().take(MAX_SYNC_PUB_CALIBRATE).collect();
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        for chunk in capped.chunks(3) {
            let mut handles = Vec::with_capacity(chunk.len());
            for (ep_id, vid) in chunk {
                let ep_id = ep_id.clone();
                let vid = vid.clone();
                handles.push(tokio::spawn(async move {
                    (ep_id, youtube::fetch_publish_date(&vid).await)
                }));
            }
            for h in handles {
                if let Ok((ep_id, Some(ts))) = h.await {
                    let conn = state.db_lock();
                    let _ = db::update_episode_published(&conn, &ep_id, Some(ts));
                    let _ = db::set_blob(&conn, &ep_id, "yt-pub-v1", "1");
                }
            }
        }
    })
    .await;
}

pub async fn add_subscription(State(state): State<Arc<AppState>>, Json(body): Json<SubscriptionInput>) -> Response {
    let resolved = match feeds::resolve(&body.input).await {
        Ok(s) => s,
        Err(e) => return api_error(StatusCode::BAD_REQUEST, e.to_string()),
    };

    let (show, eps, yt_cont, exact_ids) = match resolved {
        feeds::Source::YouTubeVideo(video_id) => match single_youtube(&state, &video_id).await {
            Ok(episode) => return Json(json!({ "episode": episode })).into_response(),
            Err(err) => return api_error(StatusCode::BAD_GATEWAY, err),
        },
        feeds::Source::BilibiliVideo(target) => match single_bilibili(&state, &target).await {
            Ok(episode) => return Json(json!({ "episode": episode })).into_response(),
            Err(err) => return api_error(StatusCode::BAD_GATEWAY, err),
        },
        feeds::Source::DirectMedia(url) => match single_direct_media(&state, &url) {
            Ok(episode) => return Json(json!({ "episode": episode })).into_response(),
            Err(err) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, err),
        },
        feeds::Source::XiaoyuzhouEpisode(url) => match feeds::xiaoyuzhou_episode(&url).await {
            Ok(mut ep) => {
                ep.id = short_hash(&format!("single:{}", ep.guid), 20);
                ep.touched_at = Some(now_ms());
                let mut conn = state.db_lock();
                if let Err(e) = db::upsert_episodes(&mut conn, std::slice::from_ref(&ep)) {
                    return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
                }
                let ep = db::get_episode(&conn, &ep.id).ok().flatten().unwrap_or(ep);
                return Json(json!({ "episode": ep })).into_response();
            }
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e.to_string()),
        },
        feeds::Source::Xiaoyuzhou(url) => match feeds::xiaoyuzhou_show(&url).await {
            Ok((s, e)) => (s, e, None, Vec::new()),
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e.to_string()),
        },
        feeds::Source::Feed(url) if url.contains("youtube.com") => match fetch_youtube_initial(&url).await {
            Ok(quad) => quad,
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e),
        },
        feeds::Source::Feed(url) => match fetch_feed_with_fallback(&url, "podcast").await {
            Ok((s, e)) => (s, e, None, Vec::new()),
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e),
        },
    };

    if eps.is_empty() {
        return api_error(StatusCode::UNPROCESSABLE_ENTITY, "这个订阅源里没有可播放的节目");
    }

    let has_more = yt_cont.as_ref().is_some_and(|c| !c.exhausted);

    {
        let mut conn = state.db_lock();
        if let Err(e) = db::upsert_show(&conn, &show) {
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        if let Err(e) = db::upsert_episodes(&mut conn, &eps) {
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        }
        if !exact_ids.is_empty() {
            let _ = db::mark_episodes_pub_verified(&mut conn, &exact_ids);
        }
        if let Some(cont) = yt_cont {
            if let Ok(raw) = serde_json::to_string(&cont) {
                let _ = db::set_blob(&conn, &show.id, "yt-cont", &raw);
            }
        }
    }

    if show.kind == "youtube" {
        spawn_youtube_pub_backfill(state.clone(), show.id.clone());
    }

    Json(json!({ "show": show, "episodesCount": eps.len(), "hasMore": has_more })).into_response()
}

#[derive(Deserialize)]
pub struct SearchQuery {
    term: String,
    country: Option<String>,
}

pub async fn search_shows(Query(q): Query<SearchQuery>) -> Response {
    let term = q.term.trim();
    if term.is_empty() {
        return Json(Vec::<feeds::SearchResult>::new()).into_response();
    }
    let country = q.country.as_deref().filter(|c| !c.trim().is_empty()).unwrap_or("us");
    match feeds::search_podcasts(term, country).await {
        Ok(results) => Json(results).into_response(),
        Err(e) => api_error(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

pub async fn list_shows(State(state): State<Arc<AppState>>) -> Response {
    let conn = state.db_lock();
    match db::list_shows(&conn) {
        Ok(shows) => Json(shows).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub async fn remove_show(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let conn = state.db_lock();
    match db::delete_show(&conn, &id) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub async fn refresh_show(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let (existing, buffered_vids, has_existing_cont) = {
        let conn = state.db_lock();
        let show = match db::get_show(&conn, &id) {
            Ok(Some(s)) => s,
            Ok(None) => return api_error(StatusCode::NOT_FOUND, "订阅源不存在"),
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
        let (buf, has_cont) = if show.kind == "youtube" {
            read_youtube_cont_info(&conn, &show.id)
        } else {
            (HashSet::new(), false)
        };
        (show, buf, has_cont)
    };

    let outcome = match fetch_show_refresh(&existing, &buffered_vids, has_existing_cont).await {
        Ok(o) => o,
        Err(e) => return api_error(StatusCode::BAD_GATEWAY, e),
    };

    let (new_episodes, new_page_targets) = match persist_refresh_outcome(&state, &outcome) {
        Ok(res) => res,
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if existing.kind == "youtube" {
        calibrate_new_youtube_pub_dates(&state, new_page_targets).await;
        spawn_youtube_pub_backfill(state.clone(), existing.id);
    }

    let episodes_count = outcome.exact_eps.len() + outcome.page_eps.len();
    Json(json!({
        "show": outcome.show,
        "episodesCount": episodes_count,
        "newEpisodes": new_episodes
    }))
    .into_response()
}

static REFRESHING_ALL: AtomicBool = AtomicBool::new(false);

struct RefreshAllGuard;
impl Drop for RefreshAllGuard {
    fn drop(&mut self) {
        REFRESHING_ALL.store(false, Ordering::SeqCst);
    }
}

pub async fn refresh_all_shows(State(state): State<Arc<AppState>>) -> Response {
    if REFRESHING_ALL.swap(true, Ordering::SeqCst) {
        return Json(json!({ "shows": 0, "newEpisodes": 0, "failed": 0, "skipped": true })).into_response();
    }
    let _guard = RefreshAllGuard;

    let jobs: Vec<(Show, HashSet<String>, bool)> = {
        let conn = state.db_lock();
        let list = match db::list_shows(&conn) {
            Ok(list) => list,
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
        list.into_iter()
            .map(|s| {
                let (buf, has_cont) = if s.kind == "youtube" {
                    read_youtube_cont_info(&conn, &s.id)
                } else {
                    (HashSet::new(), false)
                };
                (s, buf, has_cont)
            })
            .collect()
    };

    let sem = Arc::new(tokio::sync::Semaphore::new(4));
    let mut handles = Vec::with_capacity(jobs.len());
    for (s, buffered_vids, has_existing_cont) in jobs {
        let sem = sem.clone();
        handles.push(tokio::spawn(async move {
            let Ok(_permit) = sem.acquire().await else {
                return Err(s.title);
            };
            match tokio::time::timeout(
                Duration::from_secs(22),
                fetch_show_refresh(&s, &buffered_vids, has_existing_cont),
            )
            .await
            {
                Ok(Ok(outcome)) => Ok((s, outcome)),
                _ => Err(s.title),
            }
        }));
    }

    let mut refreshed_shows = 0usize;
    let mut failed_shows = 0usize;
    let mut new_episodes = 0usize;
    let mut all_new_page_targets = Vec::new();
    let mut refreshed_yt_ids = Vec::new();

    for h in handles {
        let Ok(Ok((existing, outcome))) = h.await else {
            failed_shows += 1;
            continue;
        };
        if outcome.exact_eps.is_empty() && outcome.page_eps.is_empty() {
            refreshed_shows += 1;
            continue;
        }
        match persist_refresh_outcome(&state, &outcome) {
            Ok((added, page_targets)) => {
                refreshed_shows += 1;
                new_episodes += added;
                if existing.kind == "youtube" {
                    all_new_page_targets.extend(page_targets);
                    refreshed_yt_ids.push(existing.id);
                }
            }
            Err(_) => {
                failed_shows += 1;
            }
        }
    }

    if !all_new_page_targets.is_empty() {
        calibrate_new_youtube_pub_dates(&state, all_new_page_targets).await;
    }
    for sid in refreshed_yt_ids {
        spawn_youtube_pub_backfill(state.clone(), sid);
    }

    Json(json!({
        "shows": refreshed_shows,
        "newEpisodes": new_episodes,
        "failed": failed_shows,
        "skipped": false
    }))
    .into_response()
}

pub async fn load_more_show(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let (show, cont_raw, total_before) = {
        let conn = state.db_lock();
        let show = match db::get_show(&conn, &id) {
            Ok(Some(s)) => s,
            Ok(None) => return api_error(StatusCode::NOT_FOUND, "订阅源不存在"),
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
        let cont = db::get_blob(&conn, &id, "yt-cont").ok().flatten();
        let total = conn
            .query_row("SELECT COUNT(*) FROM episodes WHERE show_id=?1", [&id], |r| r.get::<_, i64>(0))
            .unwrap_or(0);
        (show, cont, total)
    };

    if show.kind != "youtube" {
        return Json(json!({ "added": 0, "total": total_before, "hasMore": false })).into_response();
    }

    let Some(raw) = cont_raw else {
        let batch = match youtube::fetch_channel_initial(&show.feed_url).await {
            Ok(b) => b,
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e.to_string()),
        };
        let existing_vids: HashSet<String> = {
            let conn = state.db_lock();
            db::list_episodes(&conn, Some(&id), 1000)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|e| e.video_id)
                .collect()
        };
        let unseen: Vec<youtube::PageVideo> = batch
            .items
            .iter()
            .filter(|pv| !existing_vids.contains(&pv.video_id))
            .cloned()
            .collect();
        let (head, tail) = slice_page_items(unseen, YT_PAGE_SLICE);
        let eps: Vec<Episode> = head.iter().map(|pv| page_video_to_episode(&show.id, pv)).collect();
        let cont = build_cont_state(&batch, tail);
        let has_more = cont.as_ref().is_some_and(|c| !c.exhausted);

        let (added, total, updated_show) = {
            let mut conn = state.db_lock();
            let mut next_show = show.clone();
            if let Some(av) = &batch.avatar {
                next_show.cover = Some(av.clone());
            }
            if let Some(desc) = &batch.description {
                next_show.description = Some(desc.clone());
            }
            next_show.updated_at = now_ms();
            if let Err(e) = db::upsert_show(&conn, &next_show) {
                return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
            }
            let added = match db::upsert_older_episodes(&mut conn, &eps) {
                Ok(n) => n,
                Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            };
            if let Some(c) = &cont {
                if let Ok(json_str) = serde_json::to_string(c) {
                    let _ = db::set_blob(&conn, &id, "yt-cont", &json_str);
                }
            }
            let total = conn
                .query_row("SELECT COUNT(*) FROM episodes WHERE show_id=?1", [&id], |r| r.get::<_, i64>(0))
                .unwrap_or(total_before);
            let updated_show = db::get_show(&conn, &id).ok().flatten().unwrap_or(next_show);
            (added, total, updated_show)
        };

        spawn_youtube_pub_backfill(state.clone(), id);
        return Json(json!({ "added": added, "total": total, "hasMore": has_more, "show": updated_show })).into_response();
    };

    let mut cont: youtube::ContinuationState = match serde_json::from_str(&raw) {
        Ok(c) => c,
        Err(_) => return Json(json!({ "added": 0, "total": total_before, "hasMore": false })).into_response(),
    };
    if cont.buffered.is_empty() {
        let Some(token) = cont.token.clone().filter(|t| !cont.exhausted && !t.is_empty()) else {
            return Json(json!({ "added": 0, "total": total_before, "hasMore": false })).into_response();
        };
        let (items, next_token) = match youtube::fetch_browse_continuation(&cont.api_key, &cont.client_version, &token).await {
            Ok(pair) => pair,
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e.to_string()),
        };
        cont.buffered = items;
        cont.token = next_token;
    }

    let (head, tail) = slice_page_items(std::mem::take(&mut cont.buffered), YT_PAGE_SLICE);
    cont.buffered = tail;
    cont.exhausted = cont.buffered.is_empty() && cont.token.is_none();
    let eps: Vec<Episode> = head.iter().map(|pv| page_video_to_episode(&show.id, pv)).collect();
    let has_more = !cont.exhausted;

    let (added, total) = {
        let mut conn = state.db_lock();
        let added = match db::upsert_older_episodes(&mut conn, &eps) {
            Ok(n) => n,
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
        if let Ok(json_str) = serde_json::to_string(&cont) {
            let _ = db::set_blob(&conn, &id, "yt-cont", &json_str);
        }
        let total = conn
            .query_row("SELECT COUNT(*) FROM episodes WHERE show_id=?1", [&id], |r| r.get::<_, i64>(0))
            .unwrap_or(total_before);
        (added, total)
    };

    spawn_youtube_pub_backfill(state.clone(), id);
    Json(json!({ "added": added, "total": total, "hasMore": has_more })).into_response()
}

pub async fn mark_show_all_completed(State(state): State<Arc<AppState>>, AxumPath(id): AxumPath<String>) -> Response {
    let conn = state.db_lock();
    match db::mark_show_completed(&conn, &id) {
        Ok(updated) => Json(json!({ "ok": true, "updated": updated })).into_response(),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pv(n: usize) -> youtube::PageVideo {
        youtube::PageVideo {
            video_id: format!("vid_{n}"),
            title: format!("Ep {n}"),
            duration: Some(600.0),
            published: None,
            cover: format!("https://i.ytimg.com/vi/vid_{n}/mqdefault.jpg"),
        }
    }

    #[test]
    fn slices_and_buffers_large_playlist_batches() {
        let items: Vec<_> = (0..100).map(pv).collect();
        let (head, tail) = slice_page_items(items, YT_PAGE_SLICE.saturating_sub(12));
        assert_eq!(head.len(), 18);
        assert_eq!(tail.len(), 82);

        let batch = youtube::PageBatch {
            api_key: Some(String::new()),
            continuation: None,
            ..Default::default()
        };
        let mut cont = build_cont_state(&batch, tail).unwrap();
        assert!(!cont.exhausted);

        let (p2, rest2) = slice_page_items(std::mem::take(&mut cont.buffered), YT_PAGE_SLICE);
        assert_eq!(p2.len(), 30);
        assert_eq!(rest2.len(), 52);
        assert_eq!(p2[0].video_id, "vid_18");
    }

    #[test]
    fn normalizes_fallback_episode_ids_and_deduplicates() {
        let show_id = short_hash("https://www.youtube.com/feeds/videos.xml?playlist_id=UULFabc", 16);
        let wrong_show_id = short_hash("https://www.youtube.com/feeds/videos.xml?channel_id=UCabc", 16);
        let mut eps = vec![
            Episode {
                id: short_hash(&format!("{wrong_show_id}:vid_1"), 20),
                show_id: wrong_show_id.clone(),
                guid: "vid_1".into(),
                title: "Ep 1".into(),
                video_id: Some("vid_1".into()),
                ..Default::default()
            },
            Episode {
                id: short_hash(&format!("{wrong_show_id}:vid_1"), 20),
                show_id: wrong_show_id,
                guid: "vid_1".into(),
                title: "Ep 1 dup".into(),
                video_id: Some("vid_1".into()),
                ..Default::default()
            },
        ];
        normalize_episodes_for_show(&show_id, &mut eps);
        assert_eq!(eps.len(), 1);
        assert_eq!(eps[0].show_id, show_id);
        assert_eq!(eps[0].id, short_hash(&format!("{show_id}:vid_1"), 20));
    }

    #[test]
    fn merge_youtube_refresh_falls_back_on_rss_503_preserves_meta_and_skips_buffered() {
        let existing = Show {
            id: "show_pl".into(),
            kind: "youtube".into(),
            title: "Dwarkesh Podcast".into(),
            author: Some("Dwarkesh Patel".into()),
            cover: Some("https://yt3.ggpht.com/avatar".into()),
            feed_url: "https://www.youtube.com/feeds/videos.xml?playlist_id=PL123".into(),
            link: Some("https://www.youtube.com/playlist?list=PL123".into()),
            description: Some("Original desc".into()),
            updated_at: 100,
            unplayed: 0,
        };
        let batch = youtube::PageBatch {
            title: None,
            author: None,
            avatar: None,
            description: None,
            link: None,
            items: vec![
                youtube::PageVideo {
                    video_id: "new_vid".into(),
                    title: "New Episode".into(),
                    duration: Some(4200.0),
                    published: Some(1_795_000_000_000), // rough relative timestamp
                    cover: "https://i.ytimg.com/vi/new_vid/mqdefault.jpg".into(),
                },
                youtube::PageVideo {
                    video_id: "old_in_db".into(),
                    title: "Existing Episode".into(),
                    duration: Some(3600.0),
                    published: Some(1_794_000_000_000),
                    cover: "https://i.ytimg.com/vi/old_in_db/mqdefault.jpg".into(),
                },
                youtube::PageVideo {
                    video_id: "buffered_old".into(),
                    title: "Buffered Historical".into(),
                    duration: Some(3000.0),
                    published: None,
                    cover: "https://i.ytimg.com/vi/buffered_old/mqdefault.jpg".into(),
                },
            ],
            continuation: Some("NEXT".into()),
            api_key: Some("KEY".into()),
            client_version: Some("2.0".into()),
        };
        let buffered: HashSet<String> = ["buffered_old".to_string()].into_iter().collect();

        let outcome = merge_youtube_refresh(
            &existing,
            Err("请求失败（503）".into()),
            Ok(batch),
            &buffered,
            true,
        )
        .unwrap();

        // Title, author, avatar, and pagination cursor must be preserved
        assert_eq!(outcome.show.title, "Dwarkesh Podcast");
        assert_eq!(outcome.show.author.as_deref(), Some("Dwarkesh Patel"));
        assert_eq!(outcome.show.cover.as_deref(), Some("https://yt3.ggpht.com/avatar"));
        assert!(outcome.init_cont.is_none());

        // Relative timestamps from page scrape must NOT enter exact_pub_ids
        assert!(outcome.exact_eps.is_empty());
        assert!(outcome.exact_pub_ids.is_empty());

        // Buffered historical video is skipped; new + existing page videos are included
        let vids: Vec<&str> = outcome
            .page_eps
            .iter()
            .filter_map(|e| e.video_id.as_deref())
            .collect();
        assert_eq!(vids, vec!["new_vid", "old_in_db"]);
    }

    #[test]
    fn refresh_db_upsert_preserves_exact_published_and_counts_only_brand_new() {
        let path = std::env::temp_dir().join(format!("pdesk-refresh-test-{}.sqlite", uuid::Uuid::new_v4()));
        let _ = std::fs::remove_file(&path);
        {
            let mut conn = db::open(&path).unwrap();
            let show_id = "show_yt".to_string();
            let existing_ep = Episode {
                id: short_hash(&format!("{show_id}:old_vid"), 20),
                show_id: show_id.clone(),
                guid: "old_vid".into(),
                title: "Old Ep".into(),
                published: Some(1_795_804_403_000), // exact timestamp already in DB
                video_id: Some("old_vid".into()),
                ..Default::default()
            };
            db::upsert_episodes(&mut conn, &[existing_ep.clone()]).unwrap();

            let page_eps = vec![
                Episode {
                    id: short_hash(&format!("{show_id}:old_vid"), 20),
                    show_id: show_id.clone(),
                    guid: "old_vid".into(),
                    title: "Old Ep Updated Title".into(),
                    published: Some(1_790_000_000_000), // drifting rough relative timestamp
                    video_id: Some("old_vid".into()),
                    ..Default::default()
                },
                Episode {
                    id: short_hash(&format!("{show_id}:new_vid"), 20),
                    show_id: show_id.clone(),
                    guid: "new_vid".into(),
                    title: "Brand New Ep".into(),
                    published: None,
                    video_id: Some("new_vid".into()),
                    ..Default::default()
                },
            ];

            let (new_exact, new_page) = db::upsert_refresh_episodes(&mut conn, &[], &page_eps).unwrap();
            assert!(new_exact.is_empty());
            assert_eq!(new_page.len(), 1);
            assert_eq!(new_page[0].1, "new_vid");

            // Exact DB published timestamp must NOT be overwritten by page relative timestamp
            let reloaded_old = db::get_episode(&conn, &existing_ep.id).unwrap().unwrap();
            assert_eq!(reloaded_old.published, Some(1_795_804_403_000));
            assert_eq!(reloaded_old.title, "Old Ep Updated Title");

            // Second refresh with same batch reports 0 brand-new items
            let (new_exact2, new_page2) = db::upsert_refresh_episodes(&mut conn, &[], &page_eps).unwrap();
            assert!(new_exact2.is_empty());
            assert!(new_page2.is_empty());
        }
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }
}
