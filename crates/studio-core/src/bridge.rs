use crate::assets::scan_project_assets;
use crate::autofix::auto_fix_story;
use crate::bootstrap::story_template;
use crate::doctor::{validate_story, DoctorReport};
use crate::exporter::{detect_best_h264_encoder, EncoderProbe, ExportSession, FramePixelFormat};
use crate::glb_tools::{inspect_glb, normalize_and_optimize_glb, optimize_glb_textures};
use crate::schema::Story;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::Stream;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::convert::Infallible;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, oneshot, Mutex};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;

pub const DEFAULT_BRIDGE_PORT: u16 = 17420;

#[derive(Debug, Clone, Serialize)]
struct BridgeEvent {
    kind: String,
    payload: serde_json::Value,
}

pub struct AppState {
    pub project_dir: PathBuf,
    pub encoder_probe: EncoderProbe,
    events_tx: broadcast::Sender<BridgeEvent>,
    sse_clients: AtomicUsize,
    export_session: Mutex<Option<ExportSession>>,
    pending_storyboard: Mutex<HashMap<String, oneshot::Sender<PathBuf>>>,
    pending_thumbnail: Mutex<HashMap<String, oneshot::Sender<PathBuf>>>,
    pending_video: Mutex<HashMap<String, oneshot::Sender<PathBuf>>>,
    active_job_id: Mutex<Option<String>>,
    req_counter: AtomicU64,
}

impl AppState {
    pub fn story_path(&self) -> PathBuf {
        self.project_dir.join("story.json")
    }
}

#[derive(Debug, Deserialize)]
struct StartExportReq {
    #[serde(default)]
    output_file: Option<String>,
    #[serde(default)]
    format: Option<String>,
}

#[derive(Debug, Deserialize)]
struct McpRenderReq {
    #[serde(default)]
    output_file: Option<String>,
    #[serde(default)]
    safe_zones: Option<bool>,
    #[serde(default)]
    time_secs: Option<f32>,
    #[serde(default)]
    headline: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StoryboardQuery {
    #[serde(default)]
    request_id: Option<String>,
    #[serde(default)]
    output_file: Option<String>,
}

async fn health_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "service": "fastermilender-bridge",
        "project_dir": state.project_dir.display().to_string(),
        "viewport_connected": state.sse_clients.load(Ordering::SeqCst) > 0,
        "encoder": state.encoder_probe,
    }))
}

async fn get_story_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match Story::load(&state.story_path()) {
        Ok(story) => {
            let report: DoctorReport = validate_story(&story, &state.project_dir);
            (StatusCode::OK, Json(json!({ "ok": true, "story": story, "doctor": report })))
        }
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn put_story_handler(
    State(state): State<Arc<AppState>>,
    Json(story): Json<Story>,
) -> impl IntoResponse {
    if let Err(e) = story.save(&state.story_path()) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    let report = validate_story(&story, &state.project_dir);
    let _ = state.events_tx.send(BridgeEvent {
        kind: "story-updated".into(),
        payload: json!({ "source": "studio_ui" }),
    });
    (StatusCode::OK, Json(json!({ "ok": true, "doctor": report })))
}

struct SseClientGuard(Arc<AppState>);
impl Drop for SseClientGuard {
    fn drop(&mut self) {
        self.0.sse_clients.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn events_handler(
    State(state): State<Arc<AppState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    state.sse_clients.fetch_add(1, Ordering::SeqCst);
    let guard = SseClientGuard(state.clone());
    let rx = state.events_tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(move |msg| {
        let _keep = &guard;
        match msg {
            Ok(ev) => {
                let data = serde_json::to_string(&ev.payload).unwrap_or_else(|_| "{}".into());
                Some(Ok(Event::default().event(ev.kind).data(data)))
            }
            Err(_) => None,
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10)))
}

async fn export_start_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<StartExportReq>,
) -> impl IntoResponse {
    let story = match Story::load(&state.story_path()) {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": e.to_string() })),
            )
        }
    };
    let rel = req.output_file.unwrap_or_else(|| "renders/final.mp4".into());
    let out_path = state.project_dir.join(&rel);
    let fmt = match req.format.as_deref() {
        Some("rgba") => FramePixelFormat::RgbaRaw,
        _ => FramePixelFormat::Mjpeg,
    };

    let mut slot = state.export_session.lock().await;
    if slot.is_some() {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "ok": false, "error": "An export session is already running." })),
        );
    }

    match ExportSession::start(
        &story,
        &state.project_dir,
        &out_path,
        fmt,
        Some(&state.encoder_probe.encoder),
    ) {
        Ok(sess) => {
            let encoder = sess.encoder.clone();
            *slot = Some(sess);
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "encoder": encoder,
                    "output_path": out_path.display().to_string(),
                    "total_frames": story.total_frames(),
                })),
            )
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn export_frame_handler(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> impl IntoResponse {
    let mut slot = state.export_session.lock().await;
    let Some(sess) = slot.as_mut() else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "No active export session." })),
        );
    };
    match sess.write_frame(&body) {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "frames_written": sess.frames_written })),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn export_finish_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let sess = state.export_session.lock().await.take();
    let Some(sess) = sess else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "No active export session." })),
        );
    };
    let frames = sess.frames_written;
    match sess.finish() {
        Ok(out_path) => {
            if let Some(job_id) = state.active_job_id.lock().await.take() {
                if let Some(tx) = state.pending_video.lock().await.remove(&job_id) {
                    let _ = tx.send(out_path.clone());
                }
            }
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "frames_written": frames,
                    "output_path": out_path.display().to_string(),
                })),
            )
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

async fn storyboard_upload_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<StoryboardQuery>,
    body: Bytes,
) -> impl IntoResponse {
    let rel = q.output_file.unwrap_or_else(|| "previews/storyboard.png".into());
    let out_path = state.project_dir.join(&rel);
    if let Some(parent) = out_path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": e.to_string() })),
            );
        }
    }
    if let Err(e) = fs::write(&out_path, &body) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    let shot_count = Story::load(&state.story_path())
        .map(|s| s.shots.len())
        .unwrap_or(1);
    let exposure = crate::exposure::analyze_storyboard_png(&out_path, shot_count).ok();
    if let Some(req_id) = q.request_id {
        if let Some(tx) = state.pending_storyboard.lock().await.remove(&req_id) {
            let _ = tx.send(out_path.clone());
        }
    }
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "output_path": out_path.display().to_string(),
            "exposure": exposure
        })),
    )
}

async fn mcp_render_storyboard_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<McpRenderReq>,
) -> impl IntoResponse {
    if state.sse_clients.load(Ordering::SeqCst) == 0 {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "ok": false, "error": "No Studio viewport connected." })),
        );
    }
    let id = format!("sb_{}", state.req_counter.fetch_add(1, Ordering::SeqCst));
    let output_file = req
        .output_file
        .unwrap_or_else(|| "previews/storyboard.png".into());
    let (tx, rx) = oneshot::channel();
    state.pending_storyboard.lock().await.insert(id.clone(), tx);
    let _ = state.events_tx.send(BridgeEvent {
        kind: "mcp-render-request".into(),
        payload: json!({
            "action": "storyboard",
            "request_id": id,
            "output_file": output_file,
            "safe_zones": req.safe_zones.unwrap_or(true),
        }),
    });

    match tokio::time::timeout(Duration::from_secs(45), rx).await {
        Ok(Ok(path)) => {
            let shot_count = Story::load(&state.story_path())
                .map(|s| s.shots.len())
                .unwrap_or(1);
            let exposure = crate::exposure::analyze_storyboard_png(&path, shot_count).ok();
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "renderer": "threejs_gpu_viewport",
                    "output_path": path.display().to_string(),
                    "exposure": exposure
                })),
            )
        }
        _ => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({ "ok": false, "error": "Timed out waiting for Studio viewport storyboard." })),
        ),
    }
}

async fn mcp_render_video_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<McpRenderReq>,
) -> impl IntoResponse {
    if state.sse_clients.load(Ordering::SeqCst) == 0 {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "ok": false, "error": "No Studio viewport connected." })),
        );
    }
    let id = format!("vid_{}", state.req_counter.fetch_add(1, Ordering::SeqCst));
    let output_file = req.output_file.unwrap_or_else(|| "renders/final.mp4".into());
    let (tx, rx) = oneshot::channel();
    state.pending_video.lock().await.insert(id.clone(), tx);
    *state.active_job_id.lock().await = Some(id.clone());
    let _ = state.events_tx.send(BridgeEvent {
        kind: "mcp-render-request".into(),
        payload: json!({
            "action": "video",
            "request_id": id,
            "output_file": output_file,
        }),
    });

    match tokio::time::timeout(Duration::from_secs(300), rx).await {
        Ok(Ok(path)) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "renderer": "threejs_gpu_viewport",
                "encoder": state.encoder_probe.encoder,
                "output_path": path.display().to_string(),
            })),
        ),
        _ => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({ "ok": false, "error": "Timed out waiting for Studio viewport video render." })),
        ),
    }
}

fn spawn_story_watcher(project_dir: PathBuf, tx: broadcast::Sender<BridgeEvent>) -> Option<RecommendedWatcher> {
    let target_name = project_dir.join("story.json");
    let mut watcher = notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
        if let Ok(event) = res {
            let relevant = matches!(
                event.kind,
                EventKind::Modify(_) | EventKind::Create(_) | EventKind::Any
            );
            if relevant && event.paths.iter().any(|p| p == &target_name || p.ends_with("story.json")) {
                let _ = tx.send(BridgeEvent {
                    kind: "story-updated".into(),
                    payload: json!({ "source": "file_watcher" }),
                });
            }
        }
    })
    .ok()?;
    let _ = watcher.watch(&project_dir, RecursiveMode::NonRecursive);
    Some(watcher)
}

#[derive(Debug, Deserialize)]
struct TemplateReq {
    template: String,
}

#[derive(Debug, Deserialize)]
struct ImportGlbQuery {
    category: Option<String>,
    filename: String,
    max_dim: Option<u32>,
    normalize: Option<bool>,
    target_height: Option<f32>,
}

async fn thumbnail_upload_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<StoryboardQuery>,
    body: Bytes,
) -> impl IntoResponse {
    let rel = q.output_file.unwrap_or_else(|| "previews/thumbnail.png".into());
    let out_path = state.project_dir.join(&rel);
    if let Some(parent) = out_path.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": e.to_string() })),
            );
        }
    }
    if let Err(e) = fs::write(&out_path, &body) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    if let Some(req_id) = q.request_id {
        if let Some(tx) = state.pending_thumbnail.lock().await.remove(&req_id) {
            let _ = tx.send(out_path.clone());
        }
    }
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "output_path": out_path.display().to_string()
        })),
    )
}

async fn mcp_render_thumbnail_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<McpRenderReq>,
) -> impl IntoResponse {
    if state.sse_clients.load(Ordering::SeqCst) == 0 {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "ok": false, "error": "No Studio viewport connected." })),
        );
    }
    let id = format!("th_{}", state.req_counter.fetch_add(1, Ordering::SeqCst));
    let output_file = req
        .output_file
        .unwrap_or_else(|| "previews/thumbnail.png".into());
    let (tx, rx) = oneshot::channel();
    state.pending_thumbnail.lock().await.insert(id.clone(), tx);
    let _ = state.events_tx.send(BridgeEvent {
        kind: "mcp-render-request".into(),
        payload: json!({
            "action": "thumbnail",
            "request_id": id,
            "output_file": output_file,
            "time_secs": req.time_secs,
            "headline": req.headline,
        }),
    });

    match tokio::time::timeout(Duration::from_secs(45), rx).await {
        Ok(Ok(path)) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "renderer": "threejs_gpu_viewport",
                "output_path": path.display().to_string()
            })),
        ),
        _ => (
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({ "ok": false, "error": "Timed out waiting for Studio viewport thumbnail." })),
        ),
    }
}

async fn assets_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let catalog = scan_project_assets(&state.project_dir);
    Json(json!({ "ok": true, "assets": catalog }))
}

async fn story_autofix_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let mut story = match Story::load(&state.story_path()) {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "ok": false, "error": e.to_string() })),
            )
        }
    };
    let report = auto_fix_story(&mut story, &state.project_dir);
    if let Err(e) = story.save(&state.story_path()) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    let _ = state.events_tx.send(BridgeEvent {
        kind: "story-updated".into(),
        payload: json!({ "source": "autofix" }),
    });
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "story": story,
            "fixes": report.fixes_applied,
            "doctor": report.doctor_after
        })),
    )
}

async fn story_template_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TemplateReq>,
) -> impl IntoResponse {
    let story = match story_template(&req.template) {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "error": e })),
            )
        }
    };
    if let Err(e) = story.save(&state.story_path()) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    let doctor = validate_story(&story, &state.project_dir);
    let _ = state.events_tx.send(BridgeEvent {
        kind: "story-updated".into(),
        payload: json!({ "source": "template", "template": req.template }),
    });
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "story": story, "doctor": doctor })),
    )
}

async fn import_glb_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<ImportGlbQuery>,
    body: Bytes,
) -> impl IntoResponse {
    let cat = match q.category.as_deref() {
        Some("envs") => "envs",
        Some("animations") => "animations",
        _ => "characters",
    };
    let clean_name = Path::new(&q.filename)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "imported.glb".to_string());
    let dest = state.project_dir.join(cat).join(&clean_name);
    if let Some(parent) = dest.parent() {
        if let Err(e) = fs::create_dir_all(parent) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "ok": false, "error": e.to_string() })),
            );
        }
    }
    if let Err(e) = fs::write(&dest, &body) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        );
    }
    let max_dim = q.max_dim.unwrap_or(1024).clamp(256, 2048);
    let do_norm = q.normalize.unwrap_or(true) && cat != "animations";
    let norm_rep = if do_norm {
        let th = q.target_height.or(if cat == "characters" { Some(1.75) } else { None });
        normalize_and_optimize_glb(&dest, &dest, th, true, true, max_dim).ok()
    } else {
        None
    };
    let opt = if norm_rep.is_none() {
        optimize_glb_textures(&dest, &dest, max_dim).ok()
    } else {
        None
    };
    match inspect_glb(&dest) {
        Ok(ins) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "path": format!("{cat}/{clean_name}"),
                "normalize": norm_rep,
                "optimize": opt,
                "inspect": ins
            })),
        ),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e.to_string() })),
        ),
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);
    let project_files = ServeDir::new(&state.project_dir);
    let dist_dir = if Path::new("dist").is_dir() {
        Some(PathBuf::from("dist"))
    } else {
        state.project_dir.ancestors().find_map(|anc| {
            let candidate = anc.join("dist");
            candidate.is_dir().then_some(candidate)
        })
    };

    let mut router = Router::new()
        .route("/api/health", get(health_handler))
        .route("/api/assets", get(assets_handler))
        .route(
            "/api/assets/import-glb",
            post(import_glb_handler).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/story", get(get_story_handler).put(put_story_handler))
        .route("/api/story/autofix", post(story_autofix_handler))
        .route("/api/story/template", post(story_template_handler))
        .route("/api/events", get(events_handler))
        .route("/api/export/start", post(export_start_handler))
        .route(
            "/api/export/frame",
            post(export_frame_handler).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route("/api/export/finish", post(export_finish_handler))
        .route(
            "/api/storyboard/upload",
            post(storyboard_upload_handler).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route(
            "/api/thumbnail/upload",
            post(thumbnail_upload_handler).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route("/api/mcp/storyboard", post(mcp_render_storyboard_handler))
        .route("/api/mcp/thumbnail", post(mcp_render_thumbnail_handler))
        .route("/api/mcp/video", post(mcp_render_video_handler))
        .nest_service("/project", project_files);

    if let Some(dist) = dist_dir {
        router = router.fallback_service(ServeDir::new(dist));
    }

    router.layer(cors).with_state(state)
}

/// Runs the localhost/dual-stack bridge server until cancelled.
pub async fn run_bridge_server(project_dir: &Path, port: u16) -> std::io::Result<()> {
    let (events_tx, _) = broadcast::channel(64);
    let _watcher = spawn_story_watcher(project_dir.to_path_buf(), events_tx.clone());
    let state = Arc::new(AppState {
        project_dir: project_dir.to_path_buf(),
        encoder_probe: detect_best_h264_encoder(),
        events_tx,
        sse_clients: AtomicUsize::new(0),
        export_session: Mutex::new(None),
        pending_storyboard: Mutex::new(HashMap::new()),
        pending_thumbnail: Mutex::new(HashMap::new()),
        pending_video: Mutex::new(HashMap::new()),
        active_job_id: Mutex::new(None),
        req_counter: AtomicU64::new(1),
    });

    let app = build_router(state);
    let listener = match tokio::net::TcpListener::bind((std::net::Ipv6Addr::UNSPECIFIED, port)).await
    {
        Ok(l) => l,
        Err(_) => tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await?,
    };
    axum::serve(listener, app).await
}
