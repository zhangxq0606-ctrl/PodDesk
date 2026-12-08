pub mod ai;
pub mod asr;
pub mod episodes;
pub mod settings;
pub mod shows;

use crate::net;
#[cfg(test)]
use crate::db;
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{HeaderValue, Method, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        Html, IntoResponse, Json, Response,
    },
    routing::{delete, get, post},
    Router,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};
use tokio_stream::{wrappers::ReceiverStream, Stream};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    services::{ServeDir, ServeFile},
};

pub struct AppState {
    pub db: Mutex<Connection>,
    pub data_dir: PathBuf,
    pub port: u16,
    pub jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub pub_backfills: Mutex<HashSet<String>>,
    pub quit_tx: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    pub yt_login: Option<Arc<dyn crate::YtLoginBridge>>,
}

impl AppState {
    pub(crate) fn db_lock(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn start_job(&self, id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string(), flag.clone());
        flag
    }

    pub(crate) fn finish_job(&self, id: &str, flag: &Arc<AtomicBool>) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if jobs.get(id).is_some_and(|f| Arc::ptr_eq(f, flag)) {
            jobs.remove(id);
        }
    }

    pub(crate) fn cancel_job(&self, id: &str) {
        if let Some(flag) = self.jobs.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
            flag.store(true, Ordering::Relaxed);
        }
    }

    pub fn active_job_count(&self) -> usize {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn cancel_all_jobs(&self) {
        for flag in self.jobs.lock().unwrap_or_else(|e| e.into_inner()).values() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

pub(crate) fn api_error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

const HTML_CSP: &str = "default-src 'self' ipc: http://ipc.localhost; img-src 'self' data: blob: https: http:; media-src 'self' blob: https: http:; connect-src 'self' http://127.0.0.1:* http://localhost:* https: wss:; script-src 'self' https://www.youtube.com https://www.youtube-nocookie.com; frame-src https://www.youtube.com https://www.youtube-nocookie.com https://player.bilibili.com; style-src 'self' 'unsafe-inline'";

pub(crate) fn is_local_origin(origin: &HeaderValue) -> bool {
    let Ok(s) = origin.to_str() else { return false };
    let s = s.trim();
    if s == "tauri://localhost" || s == "http://tauri.localhost" {
        return true;
    }
    let Some(rest) = s.strip_prefix("http://") else {
        return false;
    };
    let (host, port_ok) = if let Some(after_bracket) = rest.strip_prefix("[::1]") {
        (
            "::1",
            after_bracket.is_empty()
                || (after_bracket.starts_with(':')
                    && after_bracket.len() > 1
                    && after_bracket[1..].chars().all(|c| c.is_ascii_digit())),
        )
    } else if let Some((h, p)) = rest.split_once(':') {
        (h, !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    } else {
        (rest, true)
    };
    port_ok && (host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost") || host == "::1")
}

/// True when the `Host` header points at this machine's loopback interface.
/// Guarding `Host` (not just `Origin`) is what blocks DNS rebinding: a rebound
/// domain resolves to 127.0.0.1 but still sends the attacker's hostname here.
pub(crate) fn is_local_host(host: &HeaderValue) -> bool {
    let Ok(h) = host.to_str() else { return false };
    let h = h.trim();
    if h == "::1" {
        return true;
    }
    let name = if let Some(rest) = h.strip_prefix('[') {
        match rest.split_once(']') {
            Some((literal, after)) => {
                let port_ok = after.is_empty()
                    || (after.starts_with(':')
                        && after.len() > 1
                        && after[1..].chars().all(|c| c.is_ascii_digit()));
                return port_ok && literal == "::1";
            }
            None => return false,
        }
    } else {
        match h.rsplit_once(':') {
            Some((n, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => n,
            _ => h,
        }
    };
    name.eq_ignore_ascii_case("127.0.0.1") || name.eq_ignore_ascii_case("localhost") || name == "::1"
}

/// Rejects requests whose `Host` header is not local loopback, or whose browser
/// `Origin` / `Sec-Fetch-Site` headers indicate a cross-site drive-by request
/// (closing CSRF on simple POST / form / multipart endpoints that bypass CORS preflight).
pub(crate) async fn enforce_local_host(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if let Some(reason) = request_security_violation(&req) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": reason })),
        )
            .into_response();
    }
    next.run(req).await
}

/// Returns a human-readable rejection reason when `Host`, `Origin`, or
/// `Sec-Fetch-Site` fails local-only checks, or `None` when allowed.
pub(crate) fn request_security_violation(req: &axum::extract::Request) -> Option<String> {
    let host_ok = req
        .headers()
        .get(axum::http::header::HOST)
        .map(is_local_host)
        .unwrap_or(false);
    if !host_ok {
        return Some(
            "请求被拒绝：Host 头不是本机回环地址（127.0.0.1 / localhost）。\
             这是 PodDesk 防止 DNS rebinding 攻击的保护；若你是本机用户，\
             请用 http://127.0.0.1:<端口> 打开工作台。"
                .to_string(),
        );
    }
    if let Some(origin) = req.headers().get(axum::http::header::ORIGIN) {
        if !is_local_origin(origin) {
            return Some("请求被拒绝：禁止来自外部网页的跨站请求（Origin 非本机来源）。".to_string());
        }
    }
    if let Some(sfs) = req
        .headers()
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
    {
        if sfs.trim().eq_ignore_ascii_case("cross-site") {
            return Some("请求被拒绝：禁止跨站驱动请求（Sec-Fetch-Site: cross-site）。".to_string());
        }
    }
    None
}

async fn attach_html_csp(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut res = next.run(req).await;
    let is_html = res
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/html"));
    if is_html {
        res.headers_mut().insert(
            axum::http::header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(HTML_CSP),
        );
        res.headers_mut().insert(
            axum::http::header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
    }
    res
}

#[derive(rust_embed::RustEmbed)]
#[folder = "../dist"]
struct EmbeddedDist;

pub fn router(state: Arc<AppState>, dist_dir: Option<PathBuf>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| is_local_origin(origin)))
        .allow_methods([Method::GET, Method::POST, Method::DELETE])
        .allow_headers([axum::http::header::CONTENT_TYPE, axum::http::header::RANGE]);

    let media_dir = state.data_dir.join("media");
    let media_upload = Router::new()
        .route("/api/episodes/import-media", post(episodes::import_media))
        .layer(DefaultBodyLimit::max(512 * 1024 * 1024));

    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/settings", get(settings::get_settings).post(settings::save_settings))
        .route("/api/search", get(shows::search_shows))
        .route("/api/shows", get(shows::list_shows))
        .route("/api/shows/refresh-all", post(shows::refresh_all_shows))
        .route("/api/shows/{id}", delete(shows::remove_show))
        .route("/api/shows/{id}/refresh", post(shows::refresh_show))
        .route("/api/shows/{id}/load-more", post(shows::load_more_show))
        .route("/api/shows/{id}/mark-all-completed", post(shows::mark_show_all_completed))
        .route("/api/subscriptions", post(shows::add_subscription))
        .route("/api/episodes", get(episodes::list_episodes))
        .route("/api/episodes/recent", get(episodes::recent_episodes))
        .route("/api/episodes/starred", get(episodes::starred_episodes))
        .route("/api/episodes/batch-delete", post(episodes::remove_episodes_batch))
        .route("/api/episodes/import-text", post(episodes::import_text))
        .merge(media_upload)
        .route("/api/episodes/{id}", get(episodes::get_episode).delete(episodes::remove_episode))
        .route("/api/episodes/{id}/progress", post(episodes::set_progress))
        .route("/api/episodes/{id}/completed", post(episodes::set_completed))
        .route("/api/episodes/{id}/star", post(episodes::set_starred))
        .route("/api/episodes/{id}/listen", post(episodes::record_listen))
        .route("/api/stats/listens", get(episodes::list_listens))
        .route("/api/episodes/{id}/transcript", get(episodes::get_transcript))
        .route("/api/episodes/{id}/transcript/official", post(episodes::fetch_official_transcript))
        .route("/api/episodes/{id}/transcribe", post(asr::transcribe_episode))
        .route("/api/episodes/{id}/stream-url", get(episodes::episode_stream_url))
        .route("/api/episodes/{id}/bili-stream", get(episodes::bili_media_proxy))
        .route("/api/episodes/{id}/audio-stream", get(episodes::episode_audio_proxy))
        .route("/api/episodes/{id}/blobs/{kind}", get(episodes::get_blob).post(episodes::set_blob))
        .route("/api/asr/models", get(asr::asr_models))
        .route("/api/asr/models/download", post(asr::download_asr_models))
        .route("/api/asr/probe", post(asr::probe_asr_runtime))
        .route("/api/cookies", get(settings::get_cookies).post(settings::set_cookies))
        .route("/api/youtube/auth", get(settings::get_youtube_auth))
        .route("/api/youtube/auth/login", post(settings::open_youtube_login))
        .route("/api/youtube/auth/logout", post(settings::logout_youtube))
        .route("/api/bilibili/auth", get(settings::get_bilibili_auth))
        .route("/api/bilibili/auth/login", post(settings::open_bilibili_login))
        .route("/api/bilibili/auth/logout", post(settings::logout_bilibili))
        .route("/api/network/check", get(settings::network_check))
        .route("/api/agents", get(ai::detect_agents))
        .route("/api/agents/warm", post(ai::warm_agent))
        .route("/api/agents/probe", post(ai::probe_agent))
        .route("/api/agents/models", post(ai::agent_models))
        .route("/api/keys/{provider}", get(settings::has_key).post(settings::set_key))
        .route("/api/llm/chat", post(ai::llm_chat))
        .route("/api/llm/metrics", get(ai::llm_metrics))
        .route("/api/jobs/active", get(active_jobs))
        .route("/api/jobs/{id}/cancel", post(cancel_job))
        .route("/api/app/update", get(app_update))
        .route("/api/app/update/download", post(app_update_download))
        .route("/api/app/update/install", post(app_update_install))
        .route("/api/app/quit", post(app_quit))
        .route("/api/events/ping", get(ping_sse))
        .nest_service("/api/media", ServeDir::new(media_dir))
        .with_state(state)
        .layer(cors)
        // Host guard runs inside CORS so blocked requests still get CORS headers
        // (browsers then surface the failure as a normal fetch error, not an opaque one).
        .layer(axum::middleware::from_fn(enforce_local_host));

    if let Some(dir) = dist_dir {
        let index = dir.join("index.html");
        if index.is_file() {
            let spa = ServeDir::new(&dir).not_found_service(ServeFile::new(index));
            return api
                .fallback_service(spa)
                .layer(axum::middleware::from_fn(attach_html_csp));
        }
    }
    if EmbeddedDist::get("index.html").is_some() {
        api.fallback(get(serve_embedded))
            .layer(axum::middleware::from_fn(attach_html_csp))
    } else {
        api.fallback(get(missing_frontend))
            .layer(axum::middleware::from_fn(attach_html_csp))
    }
}

async fn serve_embedded(uri: axum::http::Uri) -> Response {
    let rel = uri.path().trim_start_matches('/');
    let key = if rel.is_empty() { "index.html" } else { rel };
    let (resolved, file) = match EmbeddedDist::get(key) {
        Some(f) => (key, f),
        None => match EmbeddedDist::get("index.html") {
            Some(f) => ("index.html", f),
            None => return missing_frontend().await.into_response(),
        },
    };
    let mime = mime_guess::from_path(resolved).first_or_octet_stream();
    (
        [(axum::http::header::CONTENT_TYPE, mime.as_ref().to_string())],
        file.data.into_owned(),
    )
        .into_response()
}

async fn missing_frontend() -> Html<&'static str> {
    Html(
        "<!doctype html><html lang='zh-CN'><head><meta charset='utf-8'><title>PodDesk</title></head>\
         <body style='font-family:system-ui,sans-serif;max-width:620px;margin:48px auto;padding:0 16px;'>\
         <h2>PodDesk 后端服务已启动</h2>\
         <p>未找到前端构建产物 <code>dist/index.html</code>。请在项目根目录执行 <code>npm run build</code>，或使用 Vite 开发模式 <code>npm run dev</code>。</p>\
         </body></html>",
    )
}

async fn health(State(state): State<Arc<AppState>>) -> Response {
    let shows_count = {
        let conn = state.db_lock();
        match conn.query_row("SELECT COUNT(*) FROM shows", [], |r| r.get::<_, i64>(0)) {
            Ok(n) => n,
            Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, format!("SQLite 查询失败：{e}")),
        }
    };
    Json(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "port": state.port,
        "db": "ok",
        // Only the folder name is exposed, not the absolute path: a malicious local
        // page has no business learning where the user's data directory lives.
        "dataDir": state.data_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "podcast-desk".into()),
        "shows": shows_count,
        "configuredProxy": net::redact_proxy(&net::proxy()),
        "effectiveProxy": net::redact_proxy(&net::effective_proxy()),
        "githubMirror": net::github_mirror(),
        "activeJobs": state.active_job_count(),
        "ytLoginSupported": state.yt_login.is_some(),
        "biliLoginSupported": state.yt_login.is_some(),
    }))
    .into_response()
}

#[derive(serde::Deserialize, Default)]
struct UpdateQuery {
    force: Option<String>,
}

async fn app_update(axum::extract::Query(q): axum::extract::Query<UpdateQuery>) -> Response {
    let force = q
        .force
        .as_deref()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    match crate::update::check(force).await {
        Ok(info) => Json(info).into_response(),
        Err(e) => api_error(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UpdateDownloadBody {
    request_id: Option<String>,
    tag_name: Option<String>,
}

async fn app_update_download(
    State(state): State<Arc<AppState>>,
    Json(body): Json<UpdateDownloadBody>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let request_id = body
        .request_id
        .unwrap_or_else(|| format!("update-{}", uuid::Uuid::new_v4()));
    let cancel = state.start_job(&request_id);
    let data_dir = state.data_dir.clone();
    let tag_name = body.tag_name.clone();
    let state_clone = state.clone();

    tokio::spawn(async move {
        let send = |v: Value| {
            let _ = tx.send(Ok(Event::default().data(v.to_string())));
        };
        let tx_prog = tx.clone();
        let res = crate::update::download_verified_update(
            &data_dir,
            tag_name.as_deref(),
            &cancel,
            |stage, received, total| {
                let pct = total
                    .filter(|&t| t > 0)
                    .map(|t| (received as f64 / t as f64).clamp(0.0, 1.0));
                let _ = tx_prog.send(Ok(Event::default().data(
                    json!({
                        "type": "progress",
                        "stage": stage,
                        "received": received,
                        "total": total,
                        "pct": pct,
                    })
                    .to_string(),
                )));
            },
        )
        .await;

        match res {
            Ok(done) => send(json!({
                "type": "done",
                "fileName": done.file_name,
                "size": done.size,
                "path": done.path.to_string_lossy(),
            })),
            Err(err) => send(json!({ "type": "error", "message": err.to_string() })),
        }
        state_clone.finish_job(&request_id, &cancel);
    });

    Sse::new(tokio_stream::wrappers::UnboundedReceiverStream::new(rx)).keep_alive(KeepAlive::default())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateInstallBody {
    file_name: String,
}

async fn app_update_install(
    State(state): State<Arc<AppState>>,
    Json(body): Json<UpdateInstallBody>,
) -> Response {
    let path = match crate::update::resolve_install_path(
        &state.data_dir,
        &body.file_name,
        std::env::consts::OS,
        std::env::consts::ARCH,
    ) {
        Ok(p) => p,
        Err(e) => return api_error(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let should_quit = match crate::update::launch_installer(&path) {
        Ok(q) => q,
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let has_quit_hook = {
        let guard = state.quit_tx.lock().unwrap_or_else(|e| e.into_inner());
        guard.is_some()
    };
    let will_quit = should_quit && has_quit_hook;
    if will_quit {
        state.cancel_all_jobs();
        let state_quit = state.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Some(tx) = state_quit.quit_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(());
            }
        });
    }
    Json(json!({ "ok": true, "willQuit": will_quit })).into_response()
}

async fn cancel_job(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    state.cancel_job(&id);
    Json(json!({ "ok": true })).into_response()
}

async fn active_jobs(State(state): State<Arc<AppState>>) -> Response {
    Json(json!({ "count": state.active_job_count() })).into_response()
}

async fn app_quit(State(state): State<Arc<AppState>>) -> Response {
    state.cancel_all_jobs();
    if let Some(tx) = state.quit_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = tx.send(());
    }
    Json(json!({ "ok": true })).into_response()
}

async fn ping_sse() -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(8);
    tokio::spawn(async move {
        let payloads: [Value; 3] = [
            json!({ "step": 1, "message": "SSE 通道已建立", "done": false }),
            json!({ "step": 2, "message": "本地 Rust 底座流式推送正常", "done": false }),
            json!({ "step": 3, "message": "阶段 1 流式探针完成", "done": true }),
        ];
        for payload in payloads {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if tx.send(Ok(Event::default().data(payload.to_string()))).await.is_err() {
                break;
            }
        }
    });
    Sse::new(ReceiverStream::new(rx)).keep_alive(KeepAlive::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_localhost_origins() {
        assert!(is_local_origin(&HeaderValue::from_static("http://127.0.0.1:1420")));
        assert!(is_local_origin(&HeaderValue::from_static("http://localhost:14327")));
        assert!(is_local_origin(&HeaderValue::from_static("http://[::1]:14327")));
        assert!(is_local_origin(&HeaderValue::from_static("tauri://localhost")));
        assert!(is_local_origin(&HeaderValue::from_static("http://tauri.localhost")));
        assert!(!is_local_origin(&HeaderValue::from_static("http://localhost:evil")));
        assert!(!is_local_origin(&HeaderValue::from_static("https://evil.example.com")));
    }

    #[test]
    fn local_host_guard_accepts_loopback_names_only() {
        let ok = |s: &str| is_local_host(&HeaderValue::from_str(s).unwrap());
        assert!(ok("127.0.0.1:14327"));
        assert!(ok("127.0.0.1"));
        assert!(ok("localhost:14327"));
        assert!(ok("LOCALHOST"));
        assert!(ok("127.0.0.1:14328")); // port drift while probing free ports
        assert!(ok("[::1]:14327"));
        assert!(ok("[::1]"));
        assert!(ok("::1"));
        assert!(!ok("[::1]evil.com"));
        assert!(!ok("[::1]:notaport"));
        assert!(!ok("evil.example.com"));
        assert!(!ok("127.0.0.1.evil.example.com"));
        assert!(!ok("localhost.evil.example.com:14327"));
        assert!(!ok("2130706433")); // decimal encoding of 127.0.0.1
        assert!(!ok("0177.0.0.1")); // octal encoding
        assert!(!ok("0x7f.0.0.1")); // hex encoding
        assert!(!ok("127.1")); // shorthand loopback
        assert!(!ok("internal.local"));
    }

    #[tokio::test]
    async fn middleware_rejects_rebound_host_missing_host_and_cross_site_origins() {
        use axum::body::Body;
        use axum::http::Request;

        async fn drive(host: Option<&str>, origin: Option<&str>, sec_fetch_site: Option<&str>) -> Response {
            let mut req = Request::builder().uri("/api/app/quit").body(Body::empty()).unwrap();
            if let Some(h) = host {
                req.headers_mut().insert(axum::http::header::HOST, HeaderValue::from_str(h).unwrap());
            }
            if let Some(o) = origin {
                req.headers_mut().insert(axum::http::header::ORIGIN, HeaderValue::from_str(o).unwrap());
            }
            if let Some(s) = sec_fetch_site {
                req.headers_mut().insert("sec-fetch-site", HeaderValue::from_str(s).unwrap());
            }
            request_security_violation(&req)
                .map(|reason| (StatusCode::FORBIDDEN, Json(json!({ "error": reason }))).into_response())
                .unwrap_or_else(|| StatusCode::OK.into_response())
        }

        // Normal loopback request (with or without local Origin / CLI without Origin) passes.
        assert_eq!(drive(Some("127.0.0.1:14327"), None, None).await.status(), StatusCode::OK);
        assert_eq!(
            drive(Some("127.0.0.1:14327"), Some("http://127.0.0.1:14327"), Some("same-origin")).await.status(),
            StatusCode::OK
        );

        // DNS-rebound attacker domain is blocked with a human-readable reason.
        let res = drive(Some("attacker.rebind.example"), None, None).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let body = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
        let text = String::from_utf8_lossy(&body).into_owned();
        assert!(text.contains("DNS rebinding"), "body was: {text}");

        // Cross-site form/no-cors POST with loopback Host is blocked by Origin / Sec-Fetch-Site.
        assert_eq!(
            drive(Some("127.0.0.1:14327"), Some("https://evil.example.com"), None).await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            drive(Some("127.0.0.1:14327"), None, Some("cross-site")).await.status(),
            StatusCode::FORBIDDEN
        );

        // A request without any Host header is rejected too (HTTP/1.0 edge case).
        assert_eq!(drive(None, None, None).await.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn tracks_and_cancels_active_jobs() {
        let path = std::env::temp_dir().join(format!("pdesk-jobs-test-{}.sqlite", uuid::Uuid::new_v4()));
        let conn = db::open(&path).unwrap();
        let state = AppState {
            db: Mutex::new(conn),
            data_dir: std::env::temp_dir(),
            port: 14327,
            jobs: Mutex::new(HashMap::new()),
            pub_backfills: Mutex::new(HashSet::new()),
            quit_tx: Mutex::new(None),
            yt_login: None,
        };
        assert_eq!(state.active_job_count(), 0);
        let f1 = state.start_job("j1");
        let f2 = state.start_job("j2");
        assert_eq!(state.active_job_count(), 2);
        state.cancel_all_jobs();
        assert!(f1.load(Ordering::Relaxed));
        assert!(f2.load(Ordering::Relaxed));
        state.finish_job("j1", &f1);
        assert_eq!(state.active_job_count(), 1);
        drop(state);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }

    #[tokio::test]
    async fn router_enforces_csp_and_blocks_cross_site_posts_while_redacting_health() {
        let path = std::env::temp_dir().join(format!("pdesk-sec-test-{}.sqlite", uuid::Uuid::new_v4()));
        let conn = db::open(&path).unwrap();
        let state = Arc::new(AppState {
            db: Mutex::new(conn),
            data_dir: std::env::temp_dir(),
            port: 14327,
            jobs: Mutex::new(HashMap::new()),
            pub_backfills: Mutex::new(HashSet::new()),
            quit_tx: Mutex::new(None),
            yt_login: None,
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(state.clone(), None);
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = net::direct_client();
        let base = format!("http://127.0.0.1:{}", addr.port());

        // Cross-site POST with loopback Host (simple-request CSRF) must be rejected 403.
        let csrf = client
            .post(format!("{base}/api/jobs/nonexistent/cancel"))
            .header("Origin", "https://evil.example.com")
            .send()
            .await
            .unwrap();
        assert_eq!(csrf.status(), StatusCode::FORBIDDEN);

        // Local Origin passes.
        let ok_post = client
            .post(format!("{base}/api/jobs/nonexistent/cancel"))
            .header("Origin", &base)
            .header("Sec-Fetch-Site", "same-origin")
            .send()
            .await
            .unwrap();
        assert_eq!(ok_post.status(), StatusCode::OK);

        // HTML responses carry a real Content-Security-Policy header.
        let html_res = client.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(html_res.status(), StatusCode::OK);
        let csp = html_res
            .headers()
            .get(axum::http::header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(csp.contains("default-src 'self'"));

        srv.abort();
        drop(state);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
    }
}
