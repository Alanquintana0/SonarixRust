use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{Read, SeekFrom};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use axum::body::Body;
use axum::extract::{Path as AxumPath, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures_util::TryStreamExt;
use regex::Regex;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_util::io::ReaderStream;
use url::Url;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::local_music::{parse_byte_range, LocalMusicManager};
use crate::local_tags::{mime_by_ext, read_tags};
use crate::stream_cache::{
    CachedStream, StreamBufferCache, MAX_CACHE_BYTES_PER_STREAM, STREAM_CHUNK_SIZE,
};

pub const MAIN_PORT: u16 = 8888;
pub const MAIN_ORIGIN: &str = "http://127.0.0.1:8888";

const PUBLIC_FILES: &[&str] = &[
    "index.html",
    "tauri-bridge.js",
    "i18n.js",
    "locales/languages.json",
    "app.js",
    "search-commands.js",
    "ytm.js",
    "spf.js",
    "local.js",
    "chat.js",
    "navidrome.js",
    "plex.js",
    "radio.js",
    "pandora.js",
    "tunein.js",
    "import-dl.js",
    "skin.js",
    "versions.js",
    "style.css",
    "manifest.json",
    "services.js",
    "remote.js",
    "api.js",
];

const MAX_PROXY_URLS: usize = 512;

#[derive(Default)]
pub struct StreamProxyRegistry {
    by_token: Mutex<HashMap<String, String>>,
    order: Mutex<VecDeque<String>>,
    cache: StreamBufferCache,
}

impl StreamProxyRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn cache(&self) -> &StreamBufferCache {
        &self.cache
    }

    pub fn register_url(&self, upstream_url: &str) -> Option<String> {
        let parsed = Url::parse(upstream_url).ok()?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        let token = Uuid::new_v4().simple().to_string();
        let mut map = self.by_token.lock().unwrap();
        let mut order = self.order.lock().unwrap();
        while order.len() >= MAX_PROXY_URLS {
            if let Some(old) = order.pop_front() {
                map.remove(&old);
            }
        }
        map.insert(token.clone(), upstream_url.to_string());
        order.push_back(token.clone());
        Some(token)
    }

    pub fn proxied_url(&self, port: u16, upstream_url: &str) -> String {
        match self.register_url(upstream_url) {
            Some(tok) => format!("http://127.0.0.1:{port}/proxy/stream/{tok}"),
            None => upstream_url.to_string(),
        }
    }

    pub fn lookup(&self, token: &str) -> Option<String> {
        self.by_token.lock().unwrap().get(token).cloned()
    }
}

#[derive(Clone)]
pub struct HttpServerState {
    pub frontend_dir: PathBuf,
    pub local_music: Arc<LocalMusicManager>,
    pub proxy_registry: Arc<StreamProxyRegistry>,
    pub client: reqwest::Client,
}

pub struct RunningHttpServer {
    pub addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
}

impl RunningHttpServer {
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for RunningHttpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn is_public_asset(rel: &str) -> bool {
    if PUBLIC_FILES.contains(&rel) {
        return true;
    }
    let icon_re = Regex::new(r"^icons/[\w.-]+\.(png|ico|webp)$").unwrap();
    let vendor_re = Regex::new(r"^vendor/[\w.-]+\.js$").unwrap();
    let locale_re = Regex::new(r"^locales/[a-z]{2,3}(?:-[a-z0-9]{2,8})*\.json$").unwrap();
    icon_re.is_match(rel)
        || vendor_re.is_match(rel)
        || locale_re.is_match(&rel.to_ascii_lowercase())
}

fn asset_content_type(rel: &str) -> &'static str {
    let lower = rel.to_ascii_lowercase();
    if lower.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if lower.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if lower.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".ico") {
        "image/x-icon"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

pub fn build_router(state: HttpServerState) -> Router {
    Router::new()
        .route("/lf/{id}", get(handle_local_file))
        .route("/lf-art/{id}", get(handle_local_art))
        .route("/proxy/stream/{token}", get(handle_proxy_stream))
        .route("/proxy/deezer/{*rest}", get(handle_proxy_deezer))
        .fallback(get(handle_static))
        .with_state(state)
}

pub async fn start_http_server(
    port: u16,
    state: HttpServerState,
) -> CoreResult<RunningHttpServer> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| CoreError::internal(format!("bind 127.0.0.1:{port}: {e}")))?;
    let addr = listener.local_addr()?;
    let app = build_router(state);
    let (tx, rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await;
    });
    Ok(RunningHttpServer {
        addr,
        shutdown: Some(tx),
    })
}

pub async fn is_our_server(client: &reqwest::Client, port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/manifest.json");
    let Ok(res) = client
        .get(url)
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await
    else {
        return false;
    };
    if !res.status().is_success() {
        return false;
    }
    res.text()
        .await
        .is_ok_and(|t| t.contains("\"Soranix\""))
}

async fn handle_static(State(state): State<HttpServerState>, req: Request) -> Response {
    let raw_path = req.uri().path();
    let decoded = match urlencoding::decode(raw_path) {
        Ok(s) => s.into_owned(),
        Err(_) => return (StatusCode::BAD_REQUEST, "Bad request").into_response(),
    };
    let trimmed = decoded.trim_start_matches('/');
    let rel = if trimmed.is_empty() {
        "index.html"
    } else {
        trimmed
    };

    if rel.contains("..") || rel.contains('\\') || !is_public_asset(rel) {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }

    let full = state.frontend_dir.join(rel);
    let Ok(bytes) = fs::read(&full) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };

    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(asset_content_type(rel)),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    (StatusCode::OK, headers, bytes).into_response()
}

async fn handle_local_art(
    State(state): State<HttpServerState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !id.chars().all(|c| c.is_ascii_digit()) {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    let Some(fp) = state.local_music.path_for_id(&id) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let path = PathBuf::from(&fp);
    let tags = match tokio::task::spawn_blocking(move || read_tags(&path, true)).await {
        Ok(Ok(t)) => t,
        _ => return (StatusCode::NOT_FOUND, "No cover").into_response(),
    };

    if let Some(cover) = tags.cover {
        let mut headers = HeaderMap::new();
        let mime = if cover.mime.is_empty() {
            "image/jpeg".to_string()
        } else {
            cover.mime
        };
        if let Ok(hv) = HeaderValue::from_str(&mime) {
            headers.insert(header::CONTENT_TYPE, hv);
        }
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("max-age=3600"),
        );
        return (StatusCode::OK, headers, cover.data).into_response();
    }

    if !tags.folder_cover.is_empty() {
        let fc = Path::new(&tags.folder_cover);
        if let Ok(bytes) = fs::read(fc) {
            let mime = if tags.folder_cover.to_ascii_lowercase().ends_with(".png") {
                "image/png"
            } else {
                "image/jpeg"
            };
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("max-age=3600"),
            );
            return (StatusCode::OK, headers, bytes).into_response();
        }
    }

    (StatusCode::NOT_FOUND, "No cover").into_response()
}

async fn handle_local_file(
    State(state): State<HttpServerState>,
    AxumPath(id): AxumPath<String>,
    method: Method,
    req_headers: HeaderMap,
) -> Response {
    if !id.chars().all(|c| c.is_ascii_digit()) {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    let Some(fp) = state.local_music.path_for_id(&id) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let path = PathBuf::from(&fp);
    let Ok(meta) = tokio::fs::metadata(&path).await else {
        return (StatusCode::NOT_FOUND, "File moved or deleted").into_response();
    };
    let total = meta.len();
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let etag = format!("\"lf-{id}-{total}-{mtime_secs}\"");
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let content_type = mime_by_ext(&ext).unwrap_or("application/octet-stream");

    if let Some(range_val) = req_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
    {
        let Some((start, end)) = parse_byte_range(range_val, total) else {
            let mut h = HeaderMap::new();
            if let Ok(hv) = HeaderValue::from_str(&format!("bytes */{total}")) {
                h.insert(header::CONTENT_RANGE, hv);
            }
            return (StatusCode::RANGE_NOT_SATISFIABLE, h).into_response();
        };
        let len = end - start + 1;
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        h.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=3600"),
        );
        if let Ok(hv) = HeaderValue::from_str(&etag) {
            h.insert(header::ETAG, hv);
        }
        h.insert(
            header::CONTENT_LENGTH,
            HeaderValue::from_str(&len.to_string()).unwrap(),
        );
        h.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")).unwrap(),
        );
        if method == Method::HEAD {
            return (StatusCode::PARTIAL_CONTENT, h, Body::empty()).into_response();
        }
        let Ok(mut file) = tokio::fs::File::open(&path).await else {
            return (StatusCode::NOT_FOUND, "File moved or deleted").into_response();
        };
        if file.seek(SeekFrom::Start(start)).await.is_err() {
            return (StatusCode::INTERNAL_SERVER_ERROR, "Seek error").into_response();
        }
        let limited = file.take(len);
        let stream = ReaderStream::with_capacity(limited, STREAM_CHUNK_SIZE);
        return (StatusCode::PARTIAL_CONTENT, h, Body::from_stream(stream)).into_response();
    }

    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    if let Ok(hv) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, hv);
    }
    h.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&total.to_string()).unwrap(),
    );
    if method == Method::HEAD {
        return (StatusCode::OK, h, Body::empty()).into_response();
    }
    let Ok(file) = tokio::fs::File::open(&path).await else {
        return (StatusCode::NOT_FOUND, "File moved or deleted").into_response();
    };
    let stream = ReaderStream::with_capacity(file, STREAM_CHUNK_SIZE);
    (StatusCode::OK, h, Body::from_stream(stream)).into_response()
}

fn add_proxy_cors_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("cross-origin"),
    );
}

fn serve_cached_stream(
    cached: &Arc<CachedStream>,
    method: &Method,
    range_header: Option<&str>,
) -> Response {
    let mut headers = HeaderMap::new();
    add_proxy_cors_headers(&mut headers);
    if let Ok(hv) = HeaderValue::from_str(&cached.content_type) {
        headers.insert(header::CONTENT_TYPE, hv);
    }
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    if let Ok(hv) = HeaderValue::from_str(&cached.etag) {
        headers.insert(header::ETAG, hv);
    }

    let total = cached.total_len;
    if let Some(range_val) = range_header {
        let Some((start, end)) = parse_byte_range(range_val, total) else {
            let mut h = HeaderMap::new();
            add_proxy_cors_headers(&mut h);
            if let Ok(hv) = HeaderValue::from_str(&format!("bytes */{total}")) {
                h.insert(header::CONTENT_RANGE, hv);
            }
            return (StatusCode::RANGE_NOT_SATISFIABLE, h).into_response();
        };
        let len = end - start + 1;
        headers.insert(
            header::CONTENT_LENGTH,
            HeaderValue::from_str(&len.to_string()).unwrap(),
        );
        headers.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")).unwrap(),
        );
        if *method == Method::HEAD {
            return (StatusCode::PARTIAL_CONTENT, headers, Body::empty()).into_response();
        }
        let stream = Arc::clone(cached).byte_stream(start, end);
        return (StatusCode::PARTIAL_CONTENT, headers, Body::from_stream(stream)).into_response();
    }

    headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&total.to_string()).unwrap(),
    );
    if *method == Method::HEAD || total == 0 {
        return (StatusCode::OK, headers, Body::empty()).into_response();
    }
    let stream = Arc::clone(cached).byte_stream(0, total - 1);
    (StatusCode::OK, headers, Body::from_stream(stream)).into_response()
}

async fn handle_proxy_stream(
    State(state): State<HttpServerState>,
    AxumPath(token): AxumPath<String>,
    method: Method,
    req_headers: HeaderMap,
) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return (StatusCode::METHOD_NOT_ALLOWED, "Method not allowed").into_response();
    }
    let Some(upstream) = state.proxy_registry.lookup(&token) else {
        return (StatusCode::NOT_FOUND, "Unknown stream token").into_response();
    };

    let range_header = req_headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let cached_opt = state.proxy_registry.cache().get(&token);

    if let Some(ref cached) = cached_opt {
        if method == Method::HEAD {
            return serve_cached_stream(cached, &method, range_header);
        }
        match range_header {
            None => return serve_cached_stream(cached, &method, None),
            Some(r) => {
                let Some((start, _end)) = parse_byte_range(r, cached.total_len) else {
                    return serve_cached_stream(cached, &method, Some(r));
                };
                if cached.should_serve_range(start) {
                    return serve_cached_stream(cached, &method, Some(r));
                }
            }
        }
    }

    if method == Method::HEAD {
        let mut builder = state
            .client
            .head(&upstream)
            .header(header::USER_AGENT, "Soranix/1.0");
        if let Some(range) = range_header {
            builder = builder.header(header::RANGE, range);
        }
        let Ok(resp) = builder.send().await else {
            return (StatusCode::BAD_GATEWAY, "Upstream stream unreachable").into_response();
        };
        let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
        let mut headers = HeaderMap::new();
        add_proxy_cors_headers(&mut headers);
        for key in [
            header::CONTENT_TYPE,
            header::CONTENT_LENGTH,
            header::CONTENT_RANGE,
            header::ACCEPT_RANGES,
            header::ETAG,
        ] {
            if let Some(val) = resp.headers().get(&key) {
                headers.insert(key, val.clone());
            }
        }
        return (status, headers, Body::empty()).into_response();
    }

    let can_populate_cache = cached_opt.is_none()
        && match range_header {
            None => true,
            Some(r) => r.trim().starts_with("bytes=0-"),
        };

    let mut builder = state
        .client
        .get(&upstream)
        .header(header::USER_AGENT, "Soranix/1.0");
    if !can_populate_cache {
        if let Some(range) = range_header {
            builder = builder.header(header::RANGE, range);
        }
    }

    let Ok(resp) = builder.send().await else {
        return (StatusCode::BAD_GATEWAY, "Upstream stream unreachable").into_response();
    };

    if can_populate_cache && resp.status().is_success() {
        let content_len = resp
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let is_icy = resp.headers().contains_key("icy-metaint");
        if let Some(total_len) = content_len {
            if total_len > 0 && total_len <= MAX_CACHE_BYTES_PER_STREAM && !is_icy {
                let content_type = resp
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("application/octet-stream")
                    .to_string();
                let accept_ranges = resp
                    .headers()
                    .get(header::ACCEPT_RANGES)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.eq_ignore_ascii_case("bytes"));
                let cached = state.proxy_registry.cache().insert_from_response(
                    &token,
                    content_type,
                    total_len,
                    accept_ranges,
                    resp,
                );
                return serve_cached_stream(&cached, &method, range_header);
            }
        }
    }

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let mut headers = HeaderMap::new();
    add_proxy_cors_headers(&mut headers);
    for key in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::ETAG,
    ] {
        if let Some(val) = resp.headers().get(&key) {
            headers.insert(key, val.clone());
        }
    }

    let stream = resp.bytes_stream().map_err(std::io::Error::other);
    (status, headers, Body::from_stream(stream)).into_response()
}

async fn handle_proxy_deezer(
    State(state): State<HttpServerState>,
    AxumPath(rest): AxumPath<String>,
    req: Request,
) -> Response {
    let rest_clean = rest.trim_start_matches('/');
    let valid_path = rest_clean == "search/artist"
        || (rest_clean.starts_with("artist/") && rest_clean.ends_with("/related"));
    if !valid_path || rest_clean.contains("..") {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    let query = req
        .uri()
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let url = format!("https://api.deezer.com/{rest_clean}{query}");
    let Ok(resp) = state.client.get(&url).send().await else {
        return (StatusCode::BAD_GATEWAY, "Deezer unreachable").into_response();
    };
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let Ok(bytes) = resp.bytes().await else {
        return (StatusCode::BAD_GATEWAY, "Deezer read error").into_response();
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    (status, headers, bytes).into_response()
}

/// Helper used by `local_tags` sync code; kept here if needed.
#[allow(dead_code)]
fn _unused_read_check(f: &mut fs::File) {
    let mut b = [0u8; 1];
    let _ = f.read(&mut b);
}
