use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Router;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};

use crate::error::CoreResult;
use crate::mcp::{self, AskFuture, McpAsker, COMMANDS};
use crate::storage::write_private_file;

pub const API_PORT: u16 = 8889;
pub const MAX_BODY: usize = 4096;
pub const MCP_MAX_BODY: usize = 65536;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApiConfig {
    pub on: bool,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiStateView {
    pub on: bool,
    pub running: bool,
    pub error: String,
    pub url: String,
    pub mcp: String,
}

pub type ApiAskSender = Arc<dyn Fn(u64, String, Option<Value>) + Send + Sync>;

pub struct ChannelPageAsker {
    next_id: AtomicU64,
    pending: StdMutex<HashMap<u64, oneshot::Sender<Value>>>,
    sender: StdMutex<Option<ApiAskSender>>,
    timeout: Duration,
}

impl ChannelPageAsker {
    pub fn new(timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            next_id: AtomicU64::new(1),
            pending: StdMutex::new(HashMap::new()),
            sender: StdMutex::new(None),
            timeout,
        })
    }

    pub fn set_sender(&self, sender: ApiAskSender) {
        *self.sender.lock().unwrap() = Some(sender);
    }

    pub fn answer(&self, id: u64, payload: Value) -> bool {
        let tx = self.pending.lock().unwrap().remove(&id);
        if let Some(tx) = tx {
            let _ = tx.send(payload);
            true
        } else {
            false
        }
    }
}

impl McpAsker for ChannelPageAsker {
    fn ask<'a>(&'a self, command: &'a str, value: Option<Value>) -> AskFuture<'a> {
        Box::pin(async move {
            let Some(sender) = self.sender.lock().unwrap().clone() else {
                return json!({ "error": "page_not_ready" });
            };
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = oneshot::channel();
            self.pending.lock().unwrap().insert(id, tx);
            sender(id, command.to_string(), value);
            match tokio::time::timeout(self.timeout, rx).await {
                Ok(Ok(val)) => val,
                _ => {
                    self.pending.lock().unwrap().remove(&id);
                    json!({ "error": "timeout" })
                }
            }
        })
    }
}

pub type ClipboardCopyFn = Arc<dyn Fn(&str) + Send + Sync>;

struct ServerRuntime {
    shutdown: Option<oneshot::Sender<()>>,
    port: u16,
    error: String,
}

pub struct LocalApiManager {
    cfg_path: PathBuf,
    version: String,
    desired_port: u16,
    cfg: StdMutex<ApiConfig>,
    runtime: StdMutex<ServerRuntime>,
    op_lock: Mutex<()>,
    asker: Arc<dyn McpAsker>,
    clipboard: ClipboardCopyFn,
}

impl LocalApiManager {
    pub fn new(
        user_data: PathBuf,
        version: impl Into<String>,
        desired_port: u16,
        asker: Arc<dyn McpAsker>,
        clipboard: ClipboardCopyFn,
    ) -> Arc<Self> {
        let cfg_path = user_data.join("api.json");
        let cfg = load_api_config(&cfg_path);
        Arc::new(Self {
            cfg_path,
            version: version.into(),
            desired_port,
            cfg: StdMutex::new(cfg),
            runtime: StdMutex::new(ServerRuntime {
                shutdown: None,
                port: desired_port,
                error: String::new(),
            }),
            op_lock: Mutex::new(()),
            asker,
            clipboard,
        })
    }

    pub fn token(&self) -> String {
        self.cfg.lock().unwrap().token.clone()
    }

    pub fn state(&self) -> ApiStateView {
        let cfg = self.cfg.lock().unwrap();
        let rt = self.runtime.lock().unwrap();
        let port = rt.port;
        ApiStateView {
            on: cfg.on,
            running: rt.shutdown.is_some(),
            error: rt.error.clone(),
            url: format!("http://127.0.0.1:{port}/api/v1"),
            mcp: format!("http://127.0.0.1:{port}/mcp"),
        }
    }

    pub async fn start_if_enabled(self: &Arc<Self>) {
        if self.cfg.lock().unwrap().on {
            let _ = self.handle("on").await;
        }
    }

    pub async fn handle(self: &Arc<Self>, fn_name: &str) -> CoreResult<ApiStateView> {
        let _guard = self.op_lock.lock().await;
        match fn_name {
            "on" => {
                {
                    let mut cfg = self.cfg.lock().unwrap();
                    cfg.on = true;
                    if cfg.token.is_empty() {
                        cfg.token = gen_token();
                    }
                    save_api_config(&self.cfg_path, &cfg)?;
                }
                self.start_server().await;
            }
            "off" => {
                {
                    let mut cfg = self.cfg.lock().unwrap();
                    cfg.on = false;
                    save_api_config(&self.cfg_path, &cfg)?;
                }
                self.stop_server();
            }
            "new-token" => {
                let mut cfg = self.cfg.lock().unwrap();
                cfg.token = gen_token();
                save_api_config(&self.cfg_path, &cfg)?;
            }
            "copy-token" => {
                let tok = self.cfg.lock().unwrap().token.clone();
                if !tok.is_empty() {
                    (self.clipboard)(&tok);
                }
            }
            s if s.starts_with("copy-mcp:") => {
                let client = &s["copy-mcp:".len()..];
                let tok = self.cfg.lock().unwrap().token.clone();
                let port = self.runtime.lock().unwrap().port;
                let snippet = mcp::setup(client, &format!("http://127.0.0.1:{port}/mcp"), &tok);
                if !snippet.is_empty() {
                    (self.clipboard)(&snippet);
                }
            }
            _ => {}
        }
        Ok(self.state())
    }

    pub fn stop_server(&self) {
        let mut rt = self.runtime.lock().unwrap();
        if let Some(tx) = rt.shutdown.take() {
            let _ = tx.send(());
        }
        rt.error.clear();
    }

    async fn start_server(self: &Arc<Self>) {
        if self.runtime.lock().unwrap().shutdown.is_some() {
            return;
        }
        let bind_addr = SocketAddr::from(([127, 0, 0, 1], self.desired_port));
        match TcpListener::bind(bind_addr).await {
            Ok(listener) => {
                let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(self.desired_port);
                let (tx, rx) = oneshot::channel::<()>();
                {
                    let mut rt = self.runtime.lock().unwrap();
                    rt.shutdown = Some(tx);
                    rt.port = actual_port;
                    rt.error.clear();
                }
                let app_state = Arc::clone(self);
                let router = Router::new()
                    .route("/mcp", any(handle_mcp))
                    .fallback(any(handle_rest))
                    .with_state(app_state);
                tokio::spawn(async move {
                    let _ = axum::serve(listener, router)
                        .with_graceful_shutdown(async {
                            let _ = rx.await;
                        })
                        .await;
                });
            }
            Err(e) => {
                let mut rt = self.runtime.lock().unwrap();
                rt.error = if e.kind() == std::io::ErrorKind::AddrInUse {
                    "port".to_string()
                } else {
                    "failed".to_string()
                };
            }
        }
    }
}

fn load_api_config(path: &PathBuf) -> ApiConfig {
    let Ok(text) = fs::read_to_string(path) else {
        return ApiConfig::default();
    };
    let Ok(mut cfg) = serde_json::from_str::<ApiConfig>(&text) else {
        return ApiConfig::default();
    };
    if !is_valid_token(&cfg.token) {
        cfg.token.clear();
    }
    cfg
}

fn save_api_config(path: &std::path::Path, cfg: &ApiConfig) -> CoreResult<()> {
    write_private_file(path, serde_json::to_string_pretty(cfg)?.as_bytes())
}

fn is_valid_token(tok: &str) -> bool {
    tok.len() == 64 && tok.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn gen_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn same_token(given: &str, expected: &str) -> bool {
    if given.is_empty() || expected.is_empty() {
        return false;
    }
    let ha = Sha256::digest(given.as_bytes());
    let hb = Sha256::digest(expected.as_bytes());
    let mut diff = 0u8;
    for (x, y) in ha.iter().zip(hb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn json_response(status: StatusCode, body: Value, extra: Option<(&'static str, &str)>) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some((k, v)) = extra {
        if let (Ok(kn), Ok(hv)) = (
            header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            headers.insert(kn, hv);
        }
    }
    (status, headers, body.to_string()).into_response()
}

fn check_security(headers: &HeaderMap, port: u16, saved_token: &str) -> Option<Response> {
    if headers.contains_key(header::ORIGIN) {
        return Some(json_response(
            StatusCode::FORBIDDEN,
            json!({ "error": "forbidden" }),
            None,
        ));
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let ok_host = host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}");
    if !ok_host {
        return Some(json_response(
            StatusCode::FORBIDDEN,
            json!({ "error": "forbidden" }),
            None,
        ));
    }

    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let given = auth
        .split_once(' ')
        .filter(|(scheme, rest)| scheme.eq_ignore_ascii_case("bearer") && !rest.is_empty() && !rest.contains(' '))
        .map(|(_, tok)| tok)
        .unwrap_or("");

    if !same_token(given, saved_token) {
        return Some(json_response(
            StatusCode::UNAUTHORIZED,
            json!({ "error": "unauthorized" }),
            Some(("WWW-Authenticate", "Bearer")),
        ));
    }
    None
}

async fn read_json_body(body: Body, max: usize) -> Result<Value, (StatusCode, &'static str)> {
    let bytes = to_bytes(body, max)
        .await
        .map_err(|_| (StatusCode::PAYLOAD_TOO_LARGE, "body_too_large"))?;
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice::<Value>(&bytes)
        .map_err(|_| (StatusCode::BAD_REQUEST, "invalid_json"))
}

fn map_asker_error(err: &str) -> StatusCode {
    match err {
        "player_not_ready" | "page_not_ready" => StatusCode::SERVICE_UNAVAILABLE,
        "nothing_to_play" => StatusCode::CONFLICT,
        "timeout" => StatusCode::GATEWAY_TIMEOUT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn handle_mcp(
    State(mgr): State<Arc<LocalApiManager>>,
    method: Method,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let port = mgr.runtime.lock().unwrap().port;
    let token = mgr.token();
    if let Some(resp) = check_security(&headers, port, &token) {
        return resp;
    }
    if method != Method::POST {
        return json_response(
            StatusCode::METHOD_NOT_ALLOWED,
            json!({ "error": "method_not_allowed" }),
            Some(("Allow", "POST")),
        );
    }

    let msg = match read_json_body(body, MCP_MAX_BODY).await {
        Ok(v) => v,
        Err((StatusCode::PAYLOAD_TOO_LARGE, _)) => {
            return json_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                json!({ "error": "body_too_large" }),
                None,
            );
        }
        Err(_) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": "Parse error" }
                }),
                None,
            );
        }
    };

    let res = mcp::answer(msg, &headers, mgr.asker.as_ref(), &mgr.version).await;
    let status = StatusCode::from_u16(res.status).unwrap_or(StatusCode::OK);
    match res.body {
        Some(v) => json_response(status, v, None),
        None => {
            let mut h = HeaderMap::new();
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            (status, h).into_response()
        }
    }
}

async fn handle_rest(
    State(mgr): State<Arc<LocalApiManager>>,
    req: Request,
) -> Response {
    let port = mgr.runtime.lock().unwrap().port;
    let token = mgr.token();
    if let Some(resp) = check_security(req.headers(), port, &token) {
        return resp;
    }

    let path = req.uri().path().to_string();
    let method = req.method().clone();

    let Some(cmd) = path.strip_prefix("/api/v1/") else {
        return json_response(StatusCode::NOT_FOUND, json!({ "error": "not_found" }), None);
    };
    if cmd.is_empty() || !cmd.bytes().all(|b| b.is_ascii_lowercase()) {
        return json_response(StatusCode::NOT_FOUND, json!({ "error": "not_found" }), None);
    }

    if cmd == "status" {
        if method != Method::GET {
            return json_response(
                StatusCode::METHOD_NOT_ALLOWED,
                json!({ "error": "method_not_allowed" }),
                Some(("Allow", "GET")),
            );
        }
        let ans = mgr.asker.ask("status", None).await;
        if let Some(err) = ans.get("error").and_then(Value::as_str) {
            return json_response(map_asker_error(err), json!({ "error": err }), None);
        }
        return json_response(
            StatusCode::OK,
            ans.get("status").cloned().unwrap_or(Value::Null),
            None,
        );
    }

    if COMMANDS.contains(&cmd) {
        if method != Method::POST {
            return json_response(
                StatusCode::METHOD_NOT_ALLOWED,
                json!({ "error": "method_not_allowed" }),
                Some(("Allow", "POST")),
            );
        }
        let ans = mgr.asker.ask(cmd, None).await;
        if let Some(err) = ans.get("error").and_then(Value::as_str) {
            return json_response(map_asker_error(err), json!({ "error": err }), None);
        }
        return json_response(StatusCode::OK, json!({ "ok": true }), None);
    }

    if cmd == "volume" {
        if method != Method::POST {
            return json_response(
                StatusCode::METHOD_NOT_ALLOWED,
                json!({ "error": "method_not_allowed" }),
                Some(("Allow", "POST")),
            );
        }
        let parsed = match read_json_body(req.into_body(), MAX_BODY).await {
            Ok(v) => v,
            Err((status, msg)) => {
                return json_response(status, json!({ "error": msg }), None);
            }
        };
        let Some(vol) = parsed
            .get("volume")
            .and_then(Value::as_f64)
            .filter(|&v| v.is_finite() && (0.0..=100.0).contains(&v))
        else {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "error": "volume_must_be_0_to_100" }),
                None,
            );
        };
        let ans = mgr.asker.ask("volume", Some(json!(vol))).await;
        if let Some(err) = ans.get("error").and_then(Value::as_str) {
            return json_response(map_asker_error(err), json!({ "error": err }), None);
        }
        return json_response(StatusCode::OK, json!({ "ok": true }), None);
    }

    json_response(StatusCode::NOT_FOUND, json!({ "error": "not_found" }), None)
}
