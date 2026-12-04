use crate::clipboard;
use crate::config::{AppConfig, ImageClipboardMode};
use crate::notify;
use crate::storage;
use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Multipart, Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Local;
use qrcode::render::svg;
use qrcode::QrCode;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio_util::io::ReaderStream;
use tracing::{error, info, warn};

#[derive(Clone, Serialize)]
pub struct OutboxItem {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub is_text: bool,
    pub text: Option<String>,
    #[serde(skip_serializing)]
    pub path: Option<PathBuf>,
}

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub hostname: String,
    pub image_as_bitmap: Arc<AtomicBool>,
    pub last_activity: Arc<Mutex<String>>,
    pub outbox: Arc<Mutex<Vec<OutboxItem>>>,
}

impl AppState {
    pub fn set_activity(&self, msg: impl Into<String>) {
        if let Ok(mut guard) = self.last_activity.lock() {
            *guard = msg.into();
        }
    }
}

#[derive(Deserialize)]
pub struct AuthQuery {
    pub token: Option<String>,
}

#[derive(Deserialize)]
pub struct UploadQuery {
    pub token: Option<String>,
    pub target: Option<String>,
    pub image_mode: Option<String>,
}

#[derive(Deserialize)]
pub struct TextPayload {
    pub text: String,
    pub target: Option<String>,
}

#[derive(Serialize)]
struct PingResponse {
    service: &'static str,
    status: &'static str,
    hostname: String,
    version: &'static str,
}

#[derive(Serialize)]
struct InfoResponse {
    hostname: String,
    port: u16,
    save_dir: String,
    image_clipboard_mode: ImageClipboardMode,
}

#[derive(Serialize)]
struct UploadResponse {
    ok: bool,
    target: String,
    clipboard_kind: Option<String>,
    count: usize,
    files: Vec<String>,
    message: String,
}

#[derive(Serialize)]
struct ErrorResponse {
    ok: bool,
    error: String,
}

#[derive(Serialize)]
struct PairPayload {
    v: u8,
    name: String,
    hosts: Vec<String>,
    port: u16,
    token: String,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index_page))
        .route("/pair", get(pair_page))
        .route("/api/ping", get(api_ping))
        .route("/api/info", get(api_info))
        .route("/api/upload", post(api_upload))
        .route("/api/text", post(api_text))
        .route("/api/outbox", get(api_outbox))
        .route("/api/outbox/:id", get(api_outbox_download).delete(api_outbox_delete))
        .layer(DefaultBodyLimit::disable())
        .with_state(state)
}

async fn api_outbox(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AuthQuery>,
) -> Response {
    if !is_authorized(&headers, q.token.as_deref(), &state.config.token) {
        return json_error(StatusCode::UNAUTHORIZED, "Invalid or missing token");
    }
    let items = state
        .outbox
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    Json(items).into_response()
}

async fn api_outbox_download(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Query(q): Query<AuthQuery>,
) -> Response {
    if !is_authorized(&headers, q.token.as_deref(), &state.config.token) {
        return json_error(StatusCode::UNAUTHORIZED, "Invalid or missing token");
    }
    let found = state
        .outbox
        .lock()
        .ok()
        .and_then(|g| g.iter().find(|item| item.id == id).cloned());

    let Some(item) = found else {
        return json_error(StatusCode::NOT_FOUND, "Item not found");
    };
    let Some(path) = item.path else {
        return json_error(StatusCode::BAD_REQUEST, "Not a file item");
    };

    let file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => {
            return json_error(StatusCode::NOT_FOUND, format!("File open error: {e}"));
        }
    };
    let size = file.metadata().await.map(|m| m.len()).unwrap_or(item.size);
    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, size.to_string())
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}\"", item.name.replace('"', "_")),
        )
        .body(body)
        .unwrap_or_else(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Response build error"))
}

async fn api_outbox_delete(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Query(q): Query<AuthQuery>,
) -> Response {
    if !is_authorized(&headers, q.token.as_deref(), &state.config.token) {
        return json_error(StatusCode::UNAUTHORIZED, "Invalid or missing token");
    }
    if let Ok(mut guard) = state.outbox.lock() {
        guard.retain(|item| item.id != id);
    }
    Json(serde_json::json!({ "ok": true })).into_response()
}

fn is_authorized(headers: &HeaderMap, query_token: Option<&str>, expected: &str) -> bool {
    if let Some(header_val) = headers.get("x-auth-token").and_then(|v| v.to_str().ok()) {
        if constant_time_eq(header_val.trim(), expected) {
            return true;
        }
    }
    if let Some(qt) = query_token {
        if constant_time_eq(qt.trim(), expected) {
            return true;
        }
    }
    false
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn json_error(status: StatusCode, msg: impl Into<String>) -> Response {
    (
        status,
        Json(ErrorResponse {
            ok: false,
            error: msg.into(),
        }),
    )
        .into_response()
}

async fn api_ping(State(state): State<AppState>) -> Json<PingResponse> {
    Json(PingResponse {
        service: "transfile",
        status: "ok",
        hostname: state.hostname.clone(),
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn api_info(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AuthQuery>,
) -> Response {
    if !is_authorized(&headers, q.token.as_deref(), &state.config.token) {
        return json_error(StatusCode::UNAUTHORIZED, "Invalid or missing token");
    }
    Json(InfoResponse {
        hostname: state.hostname.clone(),
        port: state.config.port,
        save_dir: state.config.save_dir.display().to_string(),
        image_clipboard_mode: state.config.image_clipboard_mode,
    })
    .into_response()
}

async fn api_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AuthQuery>,
    Json(payload): Json<TextPayload>,
) -> Response {
    if !is_authorized(&headers, q.token.as_deref(), &state.config.token) {
        return json_error(StatusCode::UNAUTHORIZED, "Invalid or missing token");
    }

    let target = payload
        .target
        .as_deref()
        .unwrap_or("clipboard")
        .to_ascii_lowercase();

    if target == "folder" {
        let ts = Local::now().format("%Y%m%d_%H%M%S");
        let dest = storage::unique_destination(&state.config.save_dir, &format!("Note_{ts}.txt"));
        if let Err(e) = tokio::fs::write(&dest, payload.text.as_bytes()).await {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to write text file: {e}"),
            );
        }
        let name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Note.txt")
            .to_string();
        let msg = format!("Saved {name} -> Phone files");
        state.set_activity(&msg);
        notify::show_toast(
            state.config.show_notifications,
            "Saved",
            &format!("{name} -> Phone files"),
        );
        return Json(UploadResponse {
            ok: true,
            target: "folder".into(),
            clipboard_kind: None,
            count: 1,
            files: vec![dest.display().to_string()],
            message: format!("Saved text to {name}"),
        })
        .into_response();
    }

    let text_clone = payload.text.clone();
    let res = tokio::task::spawn_blocking(move || clipboard::set_text(&text_clone)).await;
    match res {
        Ok(Ok(())) => {
            let preview: String = payload.text.chars().take(60).collect();
            state.set_activity("Copied text");
            notify::show_toast(
                state.config.show_notifications,
                "Copied text",
                &preview,
            );
            Json(UploadResponse {
                ok: true,
                target: "clipboard".into(),
                clipboard_kind: Some("text".into()),
                count: 1,
                files: vec![],
                message: "Copied text to Windows clipboard".into(),
            })
            .into_response()
        }
        Ok(Err(e)) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Clipboard error: {e}"),
        ),
        Err(e) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Task join error: {e}"),
        ),
    }
}

async fn api_upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<UploadQuery>,
    mut multipart: Multipart,
) -> Response {
    if !is_authorized(&headers, q.token.as_deref(), &state.config.token) {
        return json_error(StatusCode::UNAUTHORIZED, "Invalid or missing token");
    }

    let target = q
        .target
        .as_deref()
        .unwrap_or("folder")
        .to_ascii_lowercase();
    let to_clipboard = target == "clipboard";

    let default_image_mode = if state.image_as_bitmap.load(Ordering::Relaxed) {
        ImageClipboardMode::Bitmap
    } else {
        ImageClipboardMode::File
    };
    let image_mode = match q.image_mode.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("file") => ImageClipboardMode::File,
        Some("bitmap") => ImageClipboardMode::Bitmap,
        _ => default_image_mode,
    };

    let dest_dir = if to_clipboard {
        &state.config.clipboard_cache_dir
    } else {
        &state.config.save_dir
    };

    if let Err(e) = state.config.ensure_dirs() {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Storage directory error: {e}"),
        );
    }

    let mut saved_paths: Vec<PathBuf> = Vec::new();
    let mut text_parts: Vec<String> = Vec::new();

    loop {
        let next_field = match multipart.next_field().await {
            Ok(f) => f,
            Err(e) => {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    format!("Malformed multipart upload: {e}"),
                );
            }
        };
        let Some(mut field) = next_field else {
            break;
        };

        let field_name = field.name().unwrap_or("").to_string();
        let file_name_opt = field.file_name().map(str::to_string);

        if file_name_opt.is_none() && field_name == "text" {
            if let Ok(txt) = field.text().await {
                if !txt.trim().is_empty() {
                    text_parts.push(txt);
                }
            }
            continue;
        }

        let raw_name = file_name_opt.unwrap_or_else(|| {
            let ts = Local::now().format("%Y%m%d_%H%M%S");
            format!("upload_{ts}.bin")
        });
        let dest_path = storage::unique_destination(dest_dir, &raw_name);

        let file = match tokio::fs::File::create(&dest_path).await {
            Ok(f) => f,
            Err(e) => {
                error!("Failed creating {}: {e}", dest_path.display());
                return json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Failed to create file: {e}"),
                );
            }
        };
        let mut writer = BufWriter::with_capacity(128 * 1024, file);

        loop {
            match field.chunk().await {
                Ok(Some(chunk)) => {
                    if let Err(e) = writer.write_all(&chunk).await {
                        let _ = tokio::fs::remove_file(&dest_path).await;
                        return json_error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            format!("Disk write error: {e}"),
                        );
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    let _ = tokio::fs::remove_file(&dest_path).await;
                    return json_error(
                        StatusCode::BAD_REQUEST,
                        format!("Upload stream interrupted: {e}"),
                    );
                }
            }
        }

        if let Err(e) = writer.flush().await {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Disk flush error: {e}"),
            );
        }

        info!("Received file -> {}", dest_path.display());
        saved_paths.push(dest_path);
    }

    // Handle text-only multipart upload
    if saved_paths.is_empty() && !text_parts.is_empty() {
        let combined = text_parts.join("\n");
        if to_clipboard {
            let txt_clone = combined.clone();
            match tokio::task::spawn_blocking(move || clipboard::set_text(&txt_clone)).await {
                Ok(Ok(())) => {
                    state.set_activity("Copied text");
                    notify::show_toast(
                        state.config.show_notifications,
                        "Copied text",
                        &combined.chars().take(60).collect::<String>(),
                    );
                    return Json(UploadResponse {
                        ok: true,
                        target: "clipboard".into(),
                        clipboard_kind: Some("text".into()),
                        count: 1,
                        files: vec![],
                        message: "Copied text to Windows clipboard".into(),
                    })
                    .into_response();
                }
                Ok(Err(e)) => {
                    return json_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("Clipboard error: {e}"),
                    );
                }
                Err(e) => {
                    return json_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("Task join error: {e}"),
                    );
                }
            }
        } else {
            let ts = Local::now().format("%Y%m%d_%H%M%S");
            let dest = storage::unique_destination(&state.config.save_dir, &format!("Note_{ts}.txt"));
            if let Err(e) = tokio::fs::write(&dest, combined.as_bytes()).await {
                return json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Failed to save text file: {e}"),
                );
            }
            saved_paths.push(dest);
        }
    }

    if saved_paths.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "No files or text received");
    }

    if !to_clipboard {
        let display_names: Vec<String> = saved_paths
            .iter()
            .map(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_string()
            })
            .collect();
        let summary = if display_names.len() == 1 {
            format!("Saved {} -> Phone files", display_names[0])
        } else {
            format!("Saved {} files -> Phone files", display_names.len())
        };
        state.set_activity(&summary);
        notify::show_toast(
            state.config.show_notifications,
            "Saved",
            &summary,
        );
        return Json(UploadResponse {
            ok: true,
            target: "folder".into(),
            clipboard_kind: None,
            count: saved_paths.len(),
            files: saved_paths.iter().map(|p| p.display().to_string()).collect(),
            message: summary,
        })
        .into_response();
    }

    // Clipboard mode:
    // 1) Single raster image + ImageClipboardMode::Bitmap -> CF_DIB (falls back to CF_HDROP if decode fails)
    // 2) Multiple files or non-image (video/pdf/zip) -> CF_HDROP FileDropList
    let is_single_bitmap = saved_paths.len() == 1
        && image_mode == ImageClipboardMode::Bitmap
        && storage::is_supported_raster_image(&saved_paths[0]);

    let paths_for_task = saved_paths.clone();
    let clip_result = tokio::task::spawn_blocking(move || -> anyhow::Result<&'static str> {
        if is_single_bitmap {
            let img_path = &paths_for_task[0];
            match image::open(img_path) {
                Ok(img) => {
                    clipboard::set_image(&img)?;
                    let _ = std::fs::remove_file(img_path);
                    return Ok("bitmap");
                }
                Err(e) => {
                    warn!("Image decode failed ({}), falling back to CF_HDROP: {e}", img_path.display());
                }
            }
        }
        clipboard::set_files(&paths_for_task)?;
        Ok("files")
    })
    .await;

    match clip_result {
        Ok(Ok(kind)) => {
            let summary = if kind == "bitmap" {
                "Copied image".to_string()
            } else if saved_paths.len() == 1 {
                let name = saved_paths[0]
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file");
                format!("Copied {name}")
            } else {
                format!("Copied {} files", saved_paths.len())
            };
            state.set_activity(&summary);
            notify::show_toast(
                state.config.show_notifications,
                "Clipboard ready",
                &summary,
            );
            Json(UploadResponse {
                ok: true,
                target: "clipboard".into(),
                clipboard_kind: Some(kind.into()),
                count: saved_paths.len(),
                files: if kind == "bitmap" {
                    vec![]
                } else {
                    saved_paths.iter().map(|p| p.display().to_string()).collect()
                },
                message: summary,
            })
            .into_response()
        }
        Ok(Err(e)) => {
            error!("Clipboard failed: {e}");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Clipboard error: {e}"),
            )
        }
        Err(e) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Task join error: {e}"),
        ),
    }
}

pub fn collect_candidate_ips() -> Vec<String> {
    let mut ips: Vec<String> = Vec::new();
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in ifaces {
            if let IpAddr::V4(v4) = ip {
                if v4.is_loopback() || v4.is_link_local() {
                    continue;
                }
                let s = v4.to_string();
                if !ips.contains(&s) {
                    ips.push(s);
                }
            }
        }
    }
    // Prefer typical Wi-Fi LAN subnets first (192.168.*, 10.*), then Tailscale (100.*)
    ips.sort_by_key(|ip| {
        if ip.starts_with("192.168.") {
            0
        } else if ip.starts_with("10.") {
            1
        } else if ip.starts_with("172.") {
            2
        } else if ip.starts_with("100.") {
            3
        } else {
            4
        }
    });
    ips
}

async fn pair_page(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Response {
    if !addr.ip().is_loopback() {
        return (
            StatusCode::FORBIDDEN,
            "Pairing page is only accessible from this Windows PC (127.0.0.1).",
        )
            .into_response();
    }

    let hosts = collect_candidate_ips();
    let payload = PairPayload {
        v: 1,
        name: state.hostname.clone(),
        hosts: hosts.clone(),
        port: state.config.port,
        token: state.config.token.clone(),
    };
    let json = serde_json::to_string(&payload).unwrap_or_default();
    let qr_svg = QrCode::new(json.as_bytes())
        .map(|code| {
            code.render::<svg::Color>()
                .min_dimensions(240, 240)
                .dark_color(svg::Color("#000000"))
                .light_color(svg::Color("#ffffff"))
                .build()
        })
        .unwrap_or_else(|_| "<p>QR error</p>".into());

    let primary_host = hosts.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    let hosts_html = hosts
        .iter()
        .map(|ip| format!("<code>{ip}:{}</code>", state.config.port))
        .collect::<Vec<_>>()
        .join(" ");

    let web_url = format!("http://{primary_host}:{}/?token={}", state.config.port, state.config.token);

    let html = format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Pair</title>
<style>
  * {{ box-sizing: border-box; }}
  body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; background:#000; color:#ededed; margin:0; min-height:100vh; display:flex; align-items:center; justify-content:center; padding:24px; }}
  .wrap {{ max-width:360px; width:100%; display:flex; flex-direction:column; align-items:center; gap:20px; text-align:center; }}
  .qr {{ background:#fff; padding:14px; border-radius:12px; display:inline-flex; }}
  .meta {{ width:100%; display:flex; flex-direction:column; gap:10px; font-size:13px; color:#888; }}
  code {{ background:#141414; color:#ededed; padding:6px 10px; border-radius:8px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size:12px; word-break:break-all; display:inline-block; }}
  .row {{ display:flex; gap:8px; width:100%; }}
  .btn {{ flex:1; background:#fff; color:#000; padding:10px 14px; border-radius:8px; text-decoration:none; font-weight:600; font-size:13px; border:none; cursor:pointer; text-align:center; }}
  .btn.sec {{ background:#161616; color:#ededed; }}
</style>
</head>
<body>
  <div class="wrap">
    <svg width="28" height="28" viewBox="0 0 48 48" fill="none" aria-hidden="true">
      <rect width="48" height="48" rx="10" fill="#141414"/>
      <path d="M24 11L15 20H21V30H27V20H33L24 11ZM14 34V37H34V34H14Z" fill="#FFFFFF"/>
    </svg>
    <div class="qr">{qr_svg}</div>
    <div class="meta">
      <div>{hosts_html}</div>
      <div><code id="tok">{}</code></div>
      <div><code>{}</code></div>
    </div>
    <div class="row">
      <button class="btn sec" onclick="navigator.clipboard.writeText(document.getElementById('tok').innerText);this.innerText='Copied'">Copy token</button>
      <a class="btn" href="{web_url}">Web UI</a>
    </div>
  </div>
</body>
</html>"##,
        state.config.token,
        state.config.save_dir.display()
    );

    Html(html).into_response()
}

async fn index_page(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<AuthQuery>,
) -> Response {
    let authorized = addr.ip().is_loopback()
        || is_authorized(&headers, q.token.as_deref(), &state.config.token);

    if !authorized {
        return (StatusCode::UNAUTHORIZED, Html("Unauthorized")).into_response();
    }

    let token_js = serde_json::to_string(&state.config.token).unwrap_or_else(|_| "\"\"".into());
    let html = format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>{}</title>
<style>
  * {{ box-sizing: border-box; }}
  body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; background:#000; color:#ededed; margin:0; padding:24px 18px; }}
  .wrap {{ max-width:440px; margin:0 auto; display:flex; flex-direction:column; gap:14px; }}
  .top {{ display:flex; align-items:center; justify-content:space-between; }}
  .status {{ font-size:12px; color:#888; }}
  .row {{ display:flex; gap:10px; }}
  button, .picker {{ flex:1; padding:11px 14px; border-radius:8px; border:none; font-weight:600; font-size:14px; cursor:pointer; text-align:center; }}
  .primary {{ background:#fff; color:#000; }}
  .secondary {{ background:#161616; color:#ededed; }}
  .picker {{ display:block; background:#141414; color:#a1a1aa; font-weight:500; }}
  input[type=file] {{ display:none; }}
  textarea {{ width:100%; min-height:88px; border-radius:8px; border:none; background:#141414; color:#ededed; padding:12px; font-size:14px; outline:none; resize:vertical; }}
  progress {{ width:100%; height:4px; display:none; accent-color:#fff; }}
</style>
</head>
<body>
<div class="wrap">
  <div class="top">
    <svg width="26" height="26" viewBox="0 0 48 48" fill="none" aria-hidden="true">
      <rect width="48" height="48" rx="10" fill="#141414"/>
      <path d="M24 11L15 20H21V30H27V20H33L24 11ZM14 34V37H34V34H14Z" fill="#FFFFFF"/>
    </svg>
    <span class="status" id="status">Ready · {}</span>
  </div>
  <label class="picker" id="pickLabel">
    Select files
    <input id="files" type="file" multiple onchange="updateCount()" />
  </label>
  <div class="row">
    <button class="primary" onclick="sendFiles('clipboard')">Clipboard</button>
    <button class="secondary" onclick="sendFiles('folder')">Phone files</button>
  </div>
  <progress id="prog" value="0" max="100"></progress>
  <textarea id="txt" placeholder="Text or URL"></textarea>
  <div class="row">
    <button class="primary" onclick="sendText('clipboard')">Copy text</button>
    <button class="secondary" onclick="sendText('folder')">Save .txt</button>
  </div>
</div>
<script>
const TOKEN = {token_js};
const statusEl = document.getElementById('status');
const prog = document.getElementById('prog');

function updateCount() {{
  const n = document.getElementById('files').files.length;
  document.getElementById('pickLabel').childNodes[0].nodeValue = n ? (n + ' selected ') : 'Select files ';
}}

function sendFiles(target) {{
  const input = document.getElementById('files');
  if (!input.files.length) {{ statusEl.textContent = 'No files selected'; return; }}
  const fd = new FormData();
  for (const f of input.files) fd.append('file', f, f.name);
  const xhr = new XMLHttpRequest();
  xhr.open('POST', '/api/upload?target=' + encodeURIComponent(target));
  xhr.setRequestHeader('X-Auth-Token', TOKEN);
  prog.style.display = 'block';
  xhr.upload.onprogress = e => {{
    if (e.lengthComputable) prog.value = Math.round((e.loaded / e.total) * 100);
  }};
  xhr.onload = () => {{
    prog.style.display = 'none';
    try {{
      const j = JSON.parse(xhr.responseText);
      statusEl.textContent = j.ok ? j.message : j.error;
    }} catch {{
      statusEl.textContent = 'HTTP ' + xhr.status;
    }}
  }};
  xhr.onerror = () => {{ prog.style.display = 'none'; statusEl.textContent = 'Connection error'; }};
  statusEl.textContent = 'Sending...';
  xhr.send(fd);
}}

async function sendText(target) {{
  const text = document.getElementById('txt').value;
  if (!text.trim()) {{ statusEl.textContent = 'Empty text'; return; }}
  const r = await fetch('/api/text', {{
    method: 'POST',
    headers: {{ 'Content-Type': 'application/json', 'X-Auth-Token': TOKEN }},
    body: JSON.stringify({{ text, target }})
  }});
  const j = await r.json();
  statusEl.textContent = j.ok ? j.message : j.error;
}}
</script>
</body>
</html>"##,
        state.hostname, state.hostname
    );

    Html(html).into_response()
}
