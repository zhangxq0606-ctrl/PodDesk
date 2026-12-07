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

pub(crate) fn is_local_origin(origin: &HeaderValue) -> bool {
    let Ok(s) = origin.to_str() else { return false };
    s.starts_with("http://127.0.0.1:")
        || s.starts_with("http://localhost:")
        || s == "http://127.0.0.1"
        || s == "http://localhost"
        || s == "tauri://localhost"
}

/// True when the `Host` header points at this machine's loopback interface.
/// Guarding `Host` (not just `Origin`) is what blocks DNS rebinding: a rebound
/// domain resolves to 127.0.0.1 but still sends the attacker's hostname here.
pub(crate) fn is_local_host(host: &HeaderValue) -> bool {
    let Ok(h) = host.to_str() else { return false };
    let h = h.trim();
    // Bare IPv6 loopback has no port; short-circuit before the `name:port` split,
    // whose "digits after the last colon" rule would otherwise misread `::1`.
    if h == "::1" {
        return true;
    }
    // Split off the port only for bracketed IPv6 (`[::1]:14327`) or plain
    // `name:port` shapes; a bare `::1` must survive intact.
    let name = if let Some(rest) = h.strip_prefix('[') {
        match rest.split_once(']') {
            Some((literal, after)) => {
                // `[::1]` or `[::1]:port` — the literal alone decides.
                return {
                    let _ = after;
                    literal == "::1"
                };
            }
            None => h,
        }
    } else {
        match h.rsplit_once(':') {
            // `name:port` — strip the port when what follows the last colon is digits.
            Some((n, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => n,
            // Bare IPv6 (`::1`) or bare name (`localhost`) — no port to strip.
            _ => h,
        }
    };
    let name = name.trim_start_matches('[').trim_end_matches(']');
    name.eq_ignore_ascii_case("127.0.0.1")
        || name.eq_ignore_ascii_case("localhost")
        || name == "::1"
}

/// Rejects requests whose `Host` header does not name the local loopback.
/// Tauri's WebView may talk to the local server with either an HTTP origin on
/// loopback or `tauri://localhost`; both are allowed via [`is_local_origin`],
/// and browsers omit `Origin` for plain top-level navigations, which CORS
/// ignores anyway. Requests with no `Host` header at all are rejected.
pub(crate) async fn enforce_local_host(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if let Some(reason) = host_violation(&req) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": reason })),
        )
            .into_response();
    }
    next.run(req).await
}

/// The human-readable rejection reason when the Host header is not loopback,
/// or `None` when the request may proceed. Split from the middleware so tests
/// can exercise it without a full router stack.
pub(crate) fn host_violation(req: &axum::extract::Request) -> Option<String> {
    let ok = req
        .headers()
        .get(axum::http::header::HOST)
        .map(is_local_host)
        .unwrap_or(false);
    if ok {
        return None;
    }
    Some("请求被拒绝：Host 头不是本机回环地址（127.0.0.1 / localhost）。\
          这是 PodDesk 防止 DNS rebinding 攻击的保护；若你是本机用户，\
          请用 http://127.0.0.1:<端口> 打开工作台。".to_string())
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
            return api.fallback_service(spa);
        }
    }
    if EmbeddedDist::get("index.html").is_some() {
        api.fallback(get(serve_embedded))
    } else {
        api.fallback(get(missing_frontend))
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
        "configuredProxy": net::proxy(),
        "effectiveProxy": net::effective_proxy(),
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

    async fn health_probe() -> &'static str {
        "ok"
    }

    #[test]
    fn allows_only_localhost_origins() {
        assert!(is_local_origin(&HeaderValue::from_static("http://127.0.0.1:1420")));
        assert!(is_local_origin(&HeaderValue::from_static("http://localhost:14327")));
        assert!(is_local_origin(&HeaderValue::from_static("tauri://localhost")));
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
        assert!(ok("::1"));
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
    async fn middleware_rejects_rebound_host_and_missing_host() {
        use axum::body::Body;
        use axum::http::Request;

        async fn drive(host: Option<&str>) -> Response {
            let mut req = Request::builder().uri("/api/health").body(Body::empty()).unwrap();
            if let Some(h) = host {
                req.headers_mut().insert(axum::http::header::HOST, HeaderValue::from_str(h).unwrap());
            }
            host_violation(&req).map(|reason| {
                (StatusCode::FORBIDDEN, Json(json!({ "error": reason }))).into_response()
            }).unwrap_or_else(|| StatusCode::OK.into_response())
        }

        // Normal loopback request passes through.
        let res = drive(Some("127.0.0.1:14327")).await;
        assert_eq!(res.status(), StatusCode::OK);

        // DNS-rebound attacker domain is blocked with a human-readable reason.
        let res = drive(Some("attacker.rebind.example")).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let body = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
        let text = String::from_utf8_lossy(&body).into_owned();
        assert!(text.contains("DNS rebinding"), "body was: {text}");

        // A request without any Host header is rejected too (HTTP/1.0 edge case).
        let res = drive(None).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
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
}
