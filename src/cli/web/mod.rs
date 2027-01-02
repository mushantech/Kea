//! Loopback-only transport. The host handles credentials, OS dialogs and
//! streams. The entire workspace renders in one editable, isolated frame.
mod folder;
mod sessions;
use super::live::{self, Access, Live};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use kea::{
    agent::{Effort, Revision, ui},
    config::Model,
    error::{INVALID, Problem, Result},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sessions::Sessions;
use std::{
    convert::Infallible,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{broadcast::error::RecvError, mpsc},
    task::JoinHandle,
};
use tokio_stream::wrappers::ReceiverStream;

const LISTEN: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "Cannot open the local web port. Choose another --port or let the system select one.",
);
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-src 'self'; frame-ancestors 'none'; img-src 'self' data: blob:; media-src blob:; base-uri 'none'; form-action 'none'";
#[derive(Clone)]
struct App {
    home: Live,
    sessions: Arc<Sessions>,
    picking: Arc<tokio::sync::Mutex<()>>,
    host: String,
    nonce: String,
    ui: Option<PathBuf>,
    builtin: bool,
    catalog: Arc<Mutex<Vec<Model>>>,
}
pub(in crate::cli) struct Server {
    pub url: String,
    task: JoinHandle<()>,
    catalog: Arc<Mutex<Vec<Model>>>,
    sessions: Arc<Sessions>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
        self.sessions.close();
    }
}
impl Server {
    pub(super) fn refresh_channel(&self, model: &str) {
        self.catalog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.sessions.refresh_model(model);
    }
    pub async fn shutdown(&self) {
        self.task.abort();
        for room in self.sessions.close() {
            room.shutdown().await;
        }
    }
    pub async fn start(live: Live, port: u16, builtin: bool) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|_| LISTEN)?;
        let host = listener.local_addr()?.to_string();
        let url = format!("http://{host}/");
        let dir = if builtin {
            None
        } else {
            Some(ui::open(live.profile())?)
        };
        let sessions = Arc::new(Sessions::open(live.clone())?);
        let app = App {
            home: live,
            sessions: sessions.clone(),
            picking: Arc::default(),
            host,
            nonce: live::id()?,
            ui: dir,
            builtin,
            catalog: Arc::default(),
        };
        let catalog = app.catalog.clone();
        let router = Router::new()
            .route("/", get(index))
            .route(
                "/shell.js",
                get(async || asset("shell.js", include_bytes!("shell.js").to_vec())),
            )
            .route(
                "/shell.css",
                get(async || asset("shell.css", include_bytes!("shell.css").to_vec())),
            )
            .route("/ui/{*file}", get(personal))
            .route("/builtin/{*file}", get(builtin_asset))
            .route(
                "/navigation.js",
                get(async || asset("navigation.js", include_bytes!("navigation.js").to_vec())),
            )
            .route(
                "/files.js",
                get(async || asset("files.js", include_bytes!("files.js").to_vec())),
            )
            .route(
                "/viewer.css",
                get(async || asset("viewer.css", include_bytes!("viewer.css").to_vec())),
            )
            .route(
                "/session-api.js",
                get(async || asset("session-api.js", include_bytes!("session-api.js").to_vec())),
            )
            .route("/api/sessions", get(list).post(manage))
            .route("/api/folder", post(folder_picker))
            .route("/api/file/{session}", post(project_file))
            .route("/api/reveal/{session}", post(reveal_file))
            .route("/api/interface", get(interface_version))
            .route("/api/stream/{session}", get(stream))
            .route("/api/read/{session}/{view}", get(read))
            .route("/api/context/{session}/{at}", get(checkpoint))
            .route("/api/context/{session}", post(set_context))
            .route("/api/models", get(models))
            .route("/api/action/{session}", post(action))
            .layer(DefaultBodyLimit::max(32 * 1024 * 1024 + 1024))
            .layer(middleware::from_fn_with_state(app.clone(), guard))
            .with_state(app);
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self {
            url,
            task,
            catalog,
            sessions,
        })
    }
    pub fn open(&self) -> bool {
        #[cfg(target_os = "macos")]
        let opener = "/usr/bin/open";
        #[cfg(target_os = "linux")]
        let opener = "/usr/bin/xdg-open";
        #[cfg(windows)]
        let opener = "explorer.exe";
        let Ok(mut p) = Command::new(opener)
            .arg(&self.url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        std::thread::spawn(move || {
            let _ = p.wait();
        });
        true
    }
}

async fn guard(State(app): State<App>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let read = |key: &str| headers.get(key).and_then(|h| h.to_str().ok());
    let path = req.uri().path();
    let api = path.starts_with("/api/");
    let ui = path.starts_with("/ui/") || path.starts_with("/builtin/");
    let origin = format!("http://{}", app.host);
    let origin_ok = match read("origin") {
        None => req.method() == "GET" || req.method() == "HEAD",
        Some(value) => value == origin || ui && value == "null",
    };
    if read("host") != Some(app.host.as_str())
        || !origin_ok
        || (!ui && read("sec-fetch-site").is_some_and(|s| !matches!(s, "none" | "same-origin")))
        || (api && read("x-kea-local") != Some(app.nonce.as_str()))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    if ui {
        let csp = format!(
            "sandbox allow-scripts allow-forms; default-src 'none'; script-src {origin}/ui/ {origin}/builtin/ 'unsafe-inline' 'wasm-unsafe-eval'; style-src {origin}/ui/ {origin}/builtin/ 'unsafe-inline'; img-src {origin}/ui/ {origin}/builtin/ data: blob:; media-src {origin}/ui/ {origin}/builtin/ data: blob:; font-src {origin}/ui/ {origin}/builtin/ data:; connect-src {origin}/ui/ {origin}/builtin/; frame-ancestors {origin}; base-uri 'none'; form-action 'none'"
        );
        if let Ok(value) = HeaderValue::from_str(&csp) {
            h.insert(header::CONTENT_SECURITY_POLICY, value);
        }
        h.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("null"),
        );
    } else {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(POLICY),
        );
        h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    response
}
async fn revision(root: Option<PathBuf>) -> String {
    tokio::task::spawn_blocking(move || root.map(|p| ui::revision(&p)).unwrap_or_default())
        .await
        .unwrap_or_default()
}
async fn interface_version(State(app): State<App>) -> Json<Value> {
    Json(json!({"revision":revision(app.ui).await}))
}
async fn index(State(app): State<App>, request: Request) -> Response {
    let version = if app.builtin || request.uri().query() == Some("builtin") {
        String::new()
    } else {
        revision(app.ui.clone()).await
    };
    let builtin = app.builtin
        || request.uri().query() == Some("builtin")
        || app.ui.as_deref().is_none_or(ui::is_builtin);
    let shell = include_str!("shell.html")
        .replace("__KEA_NONCE__", &app.nonce)
        .replace("__KEA_REVISION__", &version)
        .replace("__KEA_SOURCE__", if builtin { "builtin" } else { "ui" });
    Html(shell).into_response()
}
async fn personal(State(app): State<App>, Path(file): Path<String>) -> Response {
    let Some(root) = app.ui.as_deref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(handle) = ui::open_asset(root, &file) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    asset(&file, stream_file(handle))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRequest {
    path: String,
}

async fn reveal_file(
    State(app): State<App>,
    Path(session): Path<String>,
    Json(input): Json<FileRequest>,
) -> Response {
    let room = match app.sessions.room(&session) {
        Ok(room) => room,
        Err(e) => return fail(e),
    };
    let result = tokio::task::spawn_blocking(move || {
        let (path, _handle) = kea::agent::library::checked_file(
            room.profile(),
            room.name(),
            room.options().workspace.as_deref(),
            &input.path,
        )
        .map_err(|_| {
            Problem(
                StatusCode::NOT_FOUND,
                "File unavailable. Check the relative path in this project, then retry.",
            )
        })?;
        folder::reveal(&path)
    })
    .await;
    match result {
        Ok(Ok(())) => Json(json!({"requested":true})).into_response(),
        Ok(Err(e)) => fail(e),
        Err(_) => fail(kea::error::STORAGE),
    }
}

/// Project bytes never become executable UI assets. The host fetches them
/// with its private header, then passes a File to the active renderer.
async fn project_file(
    State(app): State<App>,
    Path(session): Path<String>,
    Json(input): Json<FileRequest>,
) -> Response {
    let room = match app.sessions.room(&session) {
        Ok(room) => room,
        Err(error) => return fail(error),
    };
    let opened = tokio::task::spawn_blocking(move || {
        let handle = kea::agent::library::open_file(
            room.profile(),
            room.name(),
            room.options().workspace.as_deref(),
            &input.path,
        )?;
        Ok::<_, Problem>((input.path, handle))
    })
    .await;
    let (path, handle) = match opened {
        Ok(Ok(file)) => file,
        Ok(Err(_)) => {
            return fail(Problem(
                StatusCode::NOT_FOUND,
                "File unavailable. Check the relative path in this project, then retry.",
            ));
        }
        Err(_) => return fail(kea::error::STORAGE),
    };
    let mut response = asset(&path, stream_file(handle));
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment"),
    );
    response
}

// Stream only from the checked descriptor. Backpressure bounds Rust memory
// even when a project supplies a large image, video or data file.
fn stream_file(mut handle: std::fs::File) -> Body {
    let (tx, rx) = mpsc::channel(2);
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        loop {
            let mut chunk = vec![0u8; 64 * 1024];
            match handle.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => chunk.truncate(n),
                Err(e) => {
                    let _ = tx.blocking_send(Err(e));
                    break;
                }
            }
            if tx.blocking_send(Ok(chunk)).is_err() {
                break;
            }
        }
    });
    Body::from_stream(ReceiverStream::new(rx))
}
async fn builtin_asset(Path(file): Path<String>) -> Response {
    match ui::builtin(&file) {
        Ok(bytes) => asset(&file, bytes),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
fn asset(name: &str, bytes: impl Into<Body>) -> Response {
    let extension = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match extension.as_str() {
        "html" => "text/html; charset=utf-8",
        "mjs" | "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "wasm" => "application/wasm",
        "webmanifest" => "application/manifest+json",
        _ => "text/plain; charset=utf-8",
    };
    ([(header::CONTENT_TYPE, mime)], bytes.into()).into_response()
}

fn fail(error: Problem) -> Response {
    (error.0, Json(json!({"error":error.1}))).into_response()
}
async fn list(State(app): State<App>) -> Json<Value> {
    Json(app.sessions.list())
}
async fn manage(State(app): State<App>, Json(input): Json<sessions::Edit>) -> Response {
    match app.sessions.edit(input) {
        Ok(id) => Json(json!({"id":id})).into_response(),
        Err(e) => fail(e),
    }
}
async fn read(State(app): State<App>, Path((name, view)): Path<(String, String)>) -> Response {
    let result = app
        .sessions
        .room(&name)
        .and_then(|room| match view.as_str() {
            "original" => room.read(true),
            "current" => room.read(false),
            "context" => room.context(),
            _ => Err(INVALID),
        });
    match result {
        Ok(data) => Json(data).into_response(),
        Err(e) => fail(e),
    }
}
async fn checkpoint(State(app): State<App>, Path((name, at)): Path<(String, String)>) -> Response {
    match app
        .sessions
        .room(&name)
        .and_then(|room| kea::agent::checkpoint(room.profile(), room.name(), &at))
    {
        Ok(data) => Json(data).into_response(),
        Err(e) => fail(e),
    }
}
async fn set_context(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(change): Json<kea::agent::ContextChange>,
) -> Response {
    match app
        .sessions
        .room(&name)
        .and_then(|room| room.set_context(change))
    {
        Ok(data) => Json(data).into_response(),
        Err(e) => fail(e),
    }
}
async fn folder_picker(State(app): State<App>) -> Response {
    let Ok(guard) = app.picking.try_lock_owned() else {
        return fail(kea::error::BUSY);
    };
    match tokio::task::spawn_blocking(move || {
        let _guard = guard;
        folder::choose()
    })
    .await
    {
        Ok(Ok(path)) => Json(json!({"path":path})).into_response(),
        Ok(Err(e)) => fail(e),
        Err(_) => fail(kea::error::STORAGE),
    }
}
async fn models(State(app): State<App>) -> Response {
    match app.home.models().await {
        Ok(list) => {
            let data = Json(json!({"models":list}));
            *app.catalog.lock().unwrap_or_else(|e| e.into_inner()) = list;
            data.into_response()
        }
        Err(e) => fail(e),
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Send {
        id: String,
        text: String,
        access: Access,
    },
    Steer {
        target: String,
        id: String,
        text: String,
        access: Access,
    },
    Revise {
        id: String,
        text: String,
        access: Access,
        revision: Revision,
    },
    Resume {
        id: String,
        from: String,
        access: Access,
    },
    Work {
        work: kea::agent::Work,
    },
    Retry {
        id: String,
        ticket: String,
    },
    Stop {
        id: String,
    },
    Access {
        access: Access,
    },
    Effort {
        effort: Effort,
    },
    Model {
        id: String,
    },
}
async fn action(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(input): Json<Action>,
) -> Response {
    let room = match app.sessions.room(&name) {
        Ok(room) => room,
        Err(e) => return fail(e),
    };
    let r = match input {
        Action::Send { id, text, access } => room.start(id, text, access),
        Action::Steer {
            target,
            id,
            text,
            access,
        } => room.steer(&target, &id, &text, access),
        Action::Revise {
            id,
            text,
            access,
            revision,
        } => room.submit(id, text, access, Some(revision), None),
        Action::Resume { id, from, access } => room.resume(id, from, access),
        Action::Work { work } => room.set_work(work),
        Action::Retry { id, ticket } => room.retry(&id, &ticket),
        Action::Stop { id } => room.stop(&id),
        Action::Access { access } => room.configure(Some(access), None),
        Action::Effort { effort } => room.configure(None, Some(effort)),
        Action::Model { id } => {
            let items = app.catalog.lock().unwrap_or_else(|e| e.into_inner());
            items
                .iter()
                .find(|m| m.id == id)
                .ok_or(INVALID)
                .and_then(|m| room.select(m))
                .map(|()| app.sessions.refresh_model(&id))
        }
    };
    match r {
        Ok(()) => Json(json!({"accepted":true})).into_response(),
        Err(e) => fail(e),
    }
}
/// Reuse only metadata from a requested /models lookup. Reconnecting the
/// browser must not trigger provider requests or change generation limits.
fn with_window(app: &App, mut event: Value) -> Value {
    let catalog = app.catalog.lock().unwrap_or_else(|e| e.into_inner());
    if event.get("channelId").is_none()
        && matches!(event["kind"].as_str(), Some("snapshot" | "settings"))
        && let Some(model) = catalog.iter().find(|m| event["model"] == m.id)
    {
        model.describe(&mut event);
    }
    event
}

async fn stream(State(app): State<App>, Path(name): Path<String>) -> Response {
    let room = match app.sessions.room(&name) {
        Ok(room) => room,
        Err(e) => return fail(e),
    };
    let (tx, rx) = mpsc::channel::<std::result::Result<String, Infallible>>(32);
    tokio::spawn(async move {
        let (snapshot, mut updates) = room.subscribe();
        let line = |event: &Value| Ok(format!("{event}\n"));
        if tx.send(line(&with_window(&app, snapshot))).await.is_err() {
            return;
        }
        loop {
            let item = tokio::select! {
                _=tx.closed()=>break,
                _=tokio::time::sleep(Duration::from_secs(15))=>Ok("\n".into()),
                next=updates.recv()=>match next{
                    Ok(event) if matches!(event["kind"].as_str(), Some("settings" | "snapshot")) =>
                        line(&with_window(&app, Arc::unwrap_or_clone(event))),
                    Ok(event)=>line(&event),
                    Err(RecvError::Closed)=>break,
                    Err(RecvError::Lagged(_))=>{
                        let (snapshot,new)=room.subscribe();
                        updates=new;
                        line(&with_window(&app, snapshot))
                    }
                }
            };
            if tx.send(item).await.is_err() {
                break;
            }
        }
    });
    (
        [(header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8")],
        Body::from_stream(ReceiverStream::new(rx)),
    )
        .into_response()
}
