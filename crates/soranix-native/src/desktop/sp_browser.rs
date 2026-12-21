// Dependency-free Chromium/Edge Chrome DevTools Protocol (CDP) helper for
// capturing Spotify Free login sessions (sp_dc cookie + web player tokens)
// and headless token refreshes when direct HTTP exchanges fail.
use base64::{engine::general_purpose::STANDARD as B64_STD, Engine};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use url::Url;

const SPOTIFY_LOGIN_URL: &str =
    "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";
const OPEN_SPOTIFY_URL: &str = "https://open.spotify.com/";

#[derive(Debug, Clone, Default)]
pub(super) struct CapturedSpotifySession {
    pub sp_dc: String,
    pub access_token: Option<String>,
    pub expires_in: Option<u64>,
    pub client_id: Option<String>,
    pub client_token: Option<String>,
}

pub(super) fn find_chromium_browser() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let mut candidates = vec![
            PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
            PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
        ];
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            candidates.push(local.join(r"Microsoft\Edge\Application\msedge.exe"));
            candidates.push(local.join(r"Google\Chrome\Application\chrome.exe"));
            candidates.push(local.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"));
        }
        candidates.push(PathBuf::from(
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ));
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ));
        candidates.push(PathBuf::from(
            r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
        ));
        return candidates.into_iter().find(|p| p.is_file());
    }
    #[cfg(target_os = "linux")]
    {
        let path_var = std::env::var_os("PATH")?;
        for name in [
            "chromium",
            "chromium-browser",
            "google-chrome",
            "google-chrome-stable",
            "microsoft-edge",
            "brave-browser",
        ] {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let candidates = [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Arc.app/Contents/MacOS/Arc",
        ];
        return candidates
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file());
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

pub(super) fn find_firefox_browser() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let mut candidates = vec![
            PathBuf::from(r"C:\Program Files\Mozilla Firefox\firefox.exe"),
            PathBuf::from(r"C:\Program Files (x86)\Mozilla Firefox\firefox.exe"),
        ];
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local).join(r"Mozilla Firefox\firefox.exe"));
        }
        return candidates.into_iter().find(|p| p.is_file());
    }
    #[cfg(target_os = "linux")]
    {
        let path_var = std::env::var_os("PATH")?;
        for name in ["firefox", "firefox-esr", "librewolf", "waterfox"] {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let candidates = [
            "/Applications/Firefox.app/Contents/MacOS/firefox",
            "/Applications/LibreWolf.app/Contents/MacOS/librewolf",
            "/Applications/Waterfox.app/Contents/MacOS/waterfox",
        ];
        return candidates
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file());
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

pub(super) fn find_login_browser() -> Option<PathBuf> {
    find_chromium_browser().or_else(find_firefox_browser)
}

fn free_local_port() -> Result<u16, &'static str> {
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|_| "Unable to allocate debug port")?;
    let port = listener
        .local_addr()
        .map_err(|_| "Unable to inspect debug port")?
        .port();
    drop(listener);
    Ok(port)
}

fn encode_ws_frame(opcode: u8, payload: &[u8], mask_key: [u8; 4]) -> Vec<u8> {
    let len = payload.len();
    let mut frame = Vec::with_capacity(2 + 8 + 4 + len);
    frame.push(0x80 | (opcode & 0x0f));
    if len <= 125 {
        frame.push(0x80 | (len as u8));
    } else if len <= 65535 {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask_key);
    for (i, &b) in payload.iter().enumerate() {
        frame.push(b ^ mask_key[i & 3]);
    }
    frame
}

enum DecodedFrame {
    Complete { fin: bool, opcode: u8, payload: Vec<u8> },
    NeedMore,
    Invalid,
}

fn try_decode_ws_frame(buf: &[u8]) -> (DecodedFrame, usize) {
    if buf.len() < 2 {
        return (DecodedFrame::NeedMore, 0);
    }
    let fin = (buf[0] & 0x80) != 0;
    let opcode = buf[0] & 0x0f;
    let masked = (buf[1] & 0x80) != 0;
    let len7 = (buf[1] & 0x7f) as u64;
    let mut pos = 2usize;
    let payload_len = if len7 <= 125 {
        len7 as usize
    } else if len7 == 126 {
        if buf.len() < pos + 2 {
            return (DecodedFrame::NeedMore, 0);
        }
        let n = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
        pos += 2;
        n
    } else {
        if buf.len() < pos + 8 {
            return (DecodedFrame::NeedMore, 0);
        }
        let n = u64::from_be_bytes([
            buf[pos],
            buf[pos + 1],
            buf[pos + 2],
            buf[pos + 3],
            buf[pos + 4],
            buf[pos + 5],
            buf[pos + 6],
            buf[pos + 7],
        ]);
        if n > 32 * 1024 * 1024 {
            return (DecodedFrame::Invalid, 0);
        }
        pos += 8;
        n as usize
    };
    let mask = if masked {
        if buf.len() < pos + 4 {
            return (DecodedFrame::NeedMore, 0);
        }
        let m = [buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]];
        pos += 4;
        Some(m)
    } else {
        None
    };
    if buf.len() < pos + payload_len {
        return (DecodedFrame::NeedMore, 0);
    }
    let mut payload = buf[pos..pos + payload_len].to_vec();
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i & 3];
        }
    }
    (
        DecodedFrame::Complete {
            fin,
            opcode,
            payload,
        },
        pos + payload_len,
    )
}

struct CdpWs {
    stream: TcpStream,
    buf: Vec<u8>,
    next_id: u64,
}

impl CdpWs {
    async fn connect(ws_url: &str) -> Result<Self, &'static str> {
        let u = Url::parse(ws_url).map_err(|_| "Invalid DevTools WebSocket URL")?;
        if u.scheme() != "ws" {
            return Err("Unsupported DevTools WebSocket scheme");
        }
        let host = u.host_str().unwrap_or("127.0.0.1");
        let port = u.port().unwrap_or(80);
        if host != "127.0.0.1" && host != "localhost" {
            return Err("Refusing non-local DevTools connection");
        }
        let mut path = u.path().to_owned();
        if path.is_empty() {
            path.push('/');
        }
        if let Some(q) = u.query() {
            path.push('?');
            path.push_str(q);
        }
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .map_err(|_| "Unable to connect to browser DevTools")?;
        let key_bytes: [u8; 16] = rand::random();
        let ws_key = B64_STD.encode(key_bytes);
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|_| "Failed to send WebSocket handshake")?;

        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            if buf.len() > 32 * 1024 {
                return Err("WebSocket handshake too large");
            }
            let n = stream
                .read(&mut tmp)
                .await
                .map_err(|_| "Failed reading WebSocket handshake")?;
            if n == 0 {
                return Err("Browser closed DevTools connection");
            }
            buf.extend_from_slice(&tmp[..n]);
        };
        let header_str = std::str::from_utf8(&buf[..header_end])
            .map_err(|_| "Invalid WebSocket handshake")?;
        let status_line = header_str.lines().next().unwrap_or("");
        if !status_line.contains(" 101 ") {
            return Err("DevTools WebSocket upgrade rejected");
        }
        // Preserve any bytes that arrived after \r\n\r\n.
        buf.drain(..header_end);
        Ok(Self {
            stream,
            buf,
            next_id: 1,
        })
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), &'static str> {
        let mask: [u8; 4] = rand::random();
        let frame = encode_ws_frame(opcode, payload, mask);
        self.stream
            .write_all(&frame)
            .await
            .map_err(|_| "Failed to send DevTools message")
    }

    async fn send_text(&mut self, text: &str) -> Result<(), &'static str> {
        self.send_frame(0x1, text.as_bytes()).await
    }

    async fn recv_text(&mut self) -> Result<String, &'static str> {
        let mut frag: Vec<u8> = Vec::new();
        let mut in_frag = false;
        let mut tmp = [0u8; 8192];
        loop {
            let (frame, consumed) = try_decode_ws_frame(&self.buf);
            match frame {
                DecodedFrame::NeedMore => {
                    let n = self
                        .stream
                        .read(&mut tmp)
                        .await
                        .map_err(|_| "DevTools connection interrupted")?;
                    if n == 0 {
                        return Err("Browser closed DevTools connection");
                    }
                    self.buf.extend_from_slice(&tmp[..n]);
                }
                DecodedFrame::Invalid => {
                    return Err("Invalid DevTools WebSocket frame");
                }
                DecodedFrame::Complete {
                    fin,
                    opcode,
                    payload,
                } => {
                    self.buf.drain(..consumed);
                    match opcode {
                        0x8 => return Err("Browser closed DevTools connection"),
                        0x9 => {
                            // Ping -> reply with masked Pong
                            let _ = self.send_frame(0xA, &payload).await;
                        }
                        0xA => {
                            // Pong -> ignore
                        }
                        0x1 | 0x2 => {
                            if fin {
                                let text = String::from_utf8(payload)
                                    .map_err(|_| "Invalid UTF-8 from DevTools")?;
                                return Ok(text);
                            }
                            frag = payload;
                            in_frag = true;
                        }
                        0x0 => {
                            if in_frag {
                                frag.extend_from_slice(&payload);
                                if fin {
                                    let out = std::mem::take(&mut frag);
                                    let text = String::from_utf8(out)
                                        .map_err(|_| "Invalid UTF-8 from DevTools")?;
                                    return Ok(text);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    async fn drain_events(
        &mut self,
        window: Duration,
        on_event: &mut impl FnMut(Value),
    ) -> Result<(), &'static str> {
        let deadline = Instant::now() + window;
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Ok(());
            }
            match tokio::time::timeout(rem, self.recv_text()).await {
                Ok(Ok(txt)) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                        if v.get("method").is_some() {
                            on_event(v);
                        }
                    }
                }
                Ok(Err(e)) => return Err(e),
                Err(_) => return Ok(()),
            }
        }
    }

    async fn call(
        &mut self,
        method: &str,
        params: Value,
        on_event: &mut impl FnMut(Value),
    ) -> Result<Value, &'static str> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let text = serde_json::to_string(&msg).map_err(|_| "Unable to encode DevTools call")?;
        self.send_text(&text).await?;
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err("DevTools request timed out");
            }
            let raw = tokio::time::timeout(rem, self.recv_text())
                .await
                .map_err(|_| "DevTools request timed out")??;
            let Ok(v) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if v.get("error").is_some() {
                    return Err("DevTools command failed");
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
            if v.get("method").is_some() {
                on_event(v);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReqKind {
    Token,
    ClientToken,
}

#[derive(Default)]
struct CdpCaptureState {
    access_token: Option<String>,
    access_token_at: Option<Instant>,
    expires_in: Option<u64>,
    client_id: Option<String>,
    client_token: Option<String>,
    is_anonymous: Option<bool>,
    pending_reqs: HashMap<String, ReqKind>,
    ready_bodies: VecDeque<(String, ReqKind)>,
}

fn is_token_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.contains("open.spotify.com/api/token")
        || lower.contains("open.spotify.com/get_access_token"))
        && !lower.contains("server-time")
}

fn is_client_token_url(url: &str) -> bool {
    url.to_ascii_lowercase()
        .contains("clienttoken.spotify.com/v1/clienttoken")
}

fn is_spotify_host_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.host_str().is_some_and(|h| {
            let h = h.to_ascii_lowercase();
            h == "spotify.com" || h.ends_with(".spotify.com")
        })
    })
}

fn header_ci<'a>(headers: &'a Value, name: &str) -> Option<&'a str> {
    let map = headers.as_object()?;
    for (k, v) in map {
        if k.eq_ignore_ascii_case(name) {
            return v.as_str();
        }
    }
    None
}

impl CdpCaptureState {
    fn handle_event(&mut self, ev: Value) {
        let method = ev["method"].as_str().unwrap_or("");
        let params = &ev["params"];
        match method {
            "Network.requestWillBeSent" => {
                let url = params.pointer("/request/url").and_then(Value::as_str).unwrap_or("");
                if !is_spotify_host_url(url) {
                    return;
                }
                let headers = &params["request"]["headers"];
                if self.is_anonymous != Some(true) {
                    if let Some(auth) = header_ci(headers, "authorization") {
                        if let Some(tok) = auth
                            .strip_prefix("Bearer ")
                            .or_else(|| auth.strip_prefix("bearer "))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            self.access_token = Some(tok.to_owned());
                            if self.access_token_at.is_none() {
                                self.access_token_at = Some(Instant::now());
                            }
                        }
                    }
                }
                if let Some(ct) = header_ci(headers, "client-token")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.client_token = Some(ct.to_owned());
                }
            }
            "Network.responseReceived" => {
                let url = params.pointer("/response/url").and_then(Value::as_str).unwrap_or("");
                let req_id = params["requestId"].as_str().unwrap_or("");
                if req_id.is_empty() {
                    return;
                }
                if is_token_url(url) {
                    self.pending_reqs.insert(req_id.to_owned(), ReqKind::Token);
                } else if is_client_token_url(url) {
                    self.pending_reqs
                        .insert(req_id.to_owned(), ReqKind::ClientToken);
                }
            }
            "Network.loadingFinished" => {
                if let Some(req_id) = params["requestId"].as_str() {
                    if let Some(kind) = self.pending_reqs.remove(req_id) {
                        self.ready_bodies.push_back((req_id.to_owned(), kind));
                    }
                }
            }
            "Network.loadingFailed" => {
                if let Some(req_id) = params["requestId"].as_str() {
                    self.pending_reqs.remove(req_id);
                }
            }
            _ => {}
        }
    }

    fn apply_body(&mut self, kind: ReqKind, body_result: &Value) {
        let Some(raw) = body_result["body"].as_str() else {
            return;
        };
        let bytes = if body_result["base64Encoded"].as_bool() == Some(true) {
            match B64_STD.decode(raw) {
                Ok(b) => b,
                Err(_) => return,
            }
        } else {
            raw.as_bytes().to_vec()
        };
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
            return;
        };
        self.parse_body_value(kind, &v);
    }

    fn parse_body_value(&mut self, kind: ReqKind, v: &Value) {
        match kind {
            ReqKind::Token => {
                if let Some(anon) = v["isAnonymous"].as_bool() {
                    self.is_anonymous = Some(anon);
                    if anon {
                        self.access_token = None;
                        self.access_token_at = None;
                        return;
                    }
                }
                if let Some(tok) = v["accessToken"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.access_token = Some(tok.to_owned());
                    self.access_token_at = Some(Instant::now());
                    if let Some(cid) = v["clientId"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        self.client_id = Some(cid.to_owned());
                    }
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    let exp = v["accessTokenExpirationTimestampMs"]
                        .as_u64()
                        .and_then(|ts| ts.checked_sub(now_ms))
                        .map(|ms| (ms / 1000).clamp(60, 86400))
                        .unwrap_or(3600);
                    self.expires_in = Some(exp);
                }
            }
            ReqKind::ClientToken => {
                if let Some(ct) = v
                    .pointer("/granted_token/token")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.client_token = Some(ct.to_owned());
                }
            }
        }
    }

    async fn fetch_ready_bodies(&mut self, ws: &mut CdpWs) {
        while let Some((req_id, kind)) = self.ready_bodies.pop_front() {
            let mut deferred = Vec::new();
            let res = ws
                .call(
                    "Network.getResponseBody",
                    json!({ "requestId": req_id }),
                    &mut |ev| deferred.push(ev),
                )
                .await;
            for ev in deferred {
                self.handle_event(ev);
            }
            if let Ok(val) = res {
                self.apply_body(kind, &val);
            }
        }
    }

    fn into_session(self, sp_dc: String) -> CapturedSpotifySession {
        CapturedSpotifySession {
            sp_dc,
            access_token: if self.is_anonymous == Some(true) {
                None
            } else {
                self.access_token
            },
            expires_in: self.expires_in,
            client_id: self.client_id,
            client_token: self.client_token,
        }
    }
}

fn extract_sp_dc_from_cdp(cookies_val: &Value) -> Option<String> {
    let list = cookies_val["cookies"].as_array()?;
    for c in list {
        if c["name"].as_str() != Some("sp_dc") {
            continue;
        }
        let val = c["value"].as_str().unwrap_or("").trim();
        if val.is_empty() {
            continue;
        }
        let domain = c["domain"].as_str().unwrap_or("").to_ascii_lowercase();
        if domain.contains("spotify.com") {
            return Some(val.to_owned());
        }
    }
    None
}

fn is_open_spotify_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case("open.spotify.com"))
    })
}

fn is_spotify_post_login_landing(url: &str) -> bool {
    let Ok(u) = Url::parse(url) else {
        return false;
    };
    if u.scheme() != "https" {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("www.spotify.com") {
        return true;
    }
    if host.eq_ignore_ascii_case("accounts.spotify.com") {
        let p = u.path().trim_end_matches('/');
        return p == "/status" || p.ends_with("/status");
    }
    false
}

async fn find_page_ws_url(
    port: u16,
    child: &mut tokio::process::Child,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<String, &'static str> {
    let c = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .no_proxy()
        .build()
        .map_err(|_| "Network unavailable")?;
    let list_url = format!("http://127.0.0.1:{port}/json/list");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if cancel.is_some_and(|f| f.load(Ordering::Relaxed)) {
            return Err("Spotify sign-in was cancelled.");
        }
        if let Ok(Some(_)) = child.try_wait() {
            return Err("Spotify sign-in was cancelled.");
        }
        if Instant::now() >= deadline {
            return Err("Timed out starting Spotify sign-in window.");
        }
        if let Ok(resp) = c.get(&list_url).send().await {
            if let Ok(list) = resp.json::<Value>().await {
                if let Some(ws) = list.as_array().and_then(|arr| {
                    arr.iter().find_map(|t| {
                        (t["type"].as_str() == Some("page"))
                            .then(|| t["webSocketDebuggerUrl"].as_str().map(String::from))
                            .flatten()
                    })
                }) {
                    return Ok(ws);
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn cdp_call_state(
    ws: &mut CdpWs,
    state: &mut CdpCaptureState,
    method: &str,
    params: Value,
) -> Result<Value, &'static str> {
    let mut deferred = Vec::new();
    let res = ws.call(method, params, &mut |ev| deferred.push(ev)).await;
    for ev in deferred {
        state.handle_event(ev);
    }
    res
}

async fn shutdown_browser(ws: Option<&mut CdpWs>, child: &mut tokio::process::Child) {
    if let Some(ws) = ws {
        let mut noop = |_ev: Value| {};
        let _ = tokio::time::timeout(
            Duration::from_millis(600),
            ws.call("Browser.close", json!({}), &mut noop),
        )
        .await;
    }
    let _ = tokio::time::timeout(Duration::from_millis(800), child.wait()).await;
    let _ = child.kill().await;
    let _ = child.wait().await;
}

fn is_cookie_val_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'=')
}

fn extract_sp_dc_from_sqlite_bytes(bytes: &[u8]) -> Option<String> {
    let needle = b"sp_dc";
    let mut best: Option<String> = None;
    let mut i = 0;
    while i + needle.len() < bytes.len() {
        let Some(rel) = bytes[i..].windows(needle.len()).position(|w| w == needle) else {
            break;
        };
        let start = i + rel + needle.len();
        let mut end = start;
        while end < bytes.len() && is_cookie_val_byte(bytes[end]) && end - start < 512 {
            end += 1;
        }
        let val_len = end - start;
        if val_len >= 60 {
            let tail_end = (end + 32).min(bytes.len());
            if let Ok(s) = std::str::from_utf8(&bytes[start..end]) {
                let has_host = s.ends_with(".spotify.com")
                    || s.ends_with("spotify.com")
                    || bytes[end..tail_end]
                        .windows(b"spotify.com".len())
                        .any(|w| w == b"spotify.com");
                if has_host {
                    let trimmed = s
                        .trim_end_matches(".spotify.com")
                        .trim_end_matches("spotify.com");
                    if trimmed.len() >= 60 {
                        best = Some(trimmed.to_owned());
                    }
                }
            }
        }
        i = start;
    }
    best
}

fn scan_firefox_profile_sp_dc(profile_dir: &std::path::Path) -> Option<String> {
    for name in ["cookies.sqlite-wal", "cookies.sqlite"] {
        if let Ok(bytes) = std::fs::read(profile_dir.join(name)) {
            if let Some(dc) = extract_sp_dc_from_sqlite_bytes(&bytes) {
                return Some(dc);
            }
        }
    }
    None
}

async fn capture_spotify_login_firefox(
    browser: PathBuf,
    cancel: Arc<AtomicBool>,
) -> Result<CapturedSpotifySession, &'static str> {
    let profile = tempfile::Builder::new()
        .prefix("soranix-sp-ff-")
        .tempdir()
        .map_err(|_| "Unable to create browser profile directory")?;
    let _ = std::fs::write(
        profile.path().join("user.js"),
        "user_pref(\"browser.shell.checkDefaultBrowser\", false);\n\
         user_pref(\"toolkit.telemetry.reportingpolicy.firstRun\", false);\n\
         user_pref(\"datareporting.policy.firstRunURL\", \"\");\n\
         user_pref(\"browser.startup.homepage_override.mstone\", \"ignore\");\n\
         user_pref(\"browser.sessionstore.interval\", 2000);\n",
    );

    let mut cmd = tokio::process::Command::new(&browser);
    cmd.arg("--new-instance")
        .arg("--no-remote")
        .arg("--profile")
        .arg(profile.path())
        .arg(SPOTIFY_LOGIN_URL)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|_| "Could not open Firefox Spotify sign-in window.")?;

    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err("Spotify sign-in cancelled.");
        }
        if let Some(dc) = scan_firefox_profile_sp_dc(profile.path()) {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let final_dc = scan_firefox_profile_sp_dc(profile.path()).unwrap_or(dc);
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Ok(CapturedSpotifySession {
                sp_dc: final_dc,
                ..Default::default()
            });
        }
        if let Ok(Some(_)) = child.try_wait() {
            if let Some(dc) = scan_firefox_profile_sp_dc(profile.path()) {
                return Ok(CapturedSpotifySession {
                    sp_dc: dc,
                    ..Default::default()
                });
            }
            return Err("Spotify sign-in window closed before login completed.");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
    Err("Spotify sign-in timed out.")
}

pub(super) async fn capture_spotify_login(
    cancel: Arc<AtomicBool>,
) -> Result<CapturedSpotifySession, &'static str> {
    let Some(browser) = find_chromium_browser() else {
        if let Some(ff) = find_firefox_browser() {
            return capture_spotify_login_firefox(ff, cancel).await;
        }
        return Err("No Chromium or Firefox browser found.");
    };
    let port = free_local_port()?;
    let profile = tempfile::tempdir().map_err(|_| "Unable to create browser profile directory")?;

    let mut cmd = tokio::process::Command::new(&browser);
    cmd.arg(format!("--app={SPOTIFY_LOGIN_URL}"))
        .arg(format!("--user-data-dir={}", profile.path().display()))
        .arg(format!("--remote-debugging-port={port}"))
        .arg("--window-size=540,780")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-extensions")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|_| "Could not open Spotify sign-in window.")?;

    let ws_url = match find_page_ws_url(port, &mut child, Some(&cancel)).await {
        Ok(u) => u,
        Err(e) => {
            shutdown_browser(None, &mut child).await;
            return Err(e);
        }
    };
    let mut ws = match CdpWs::connect(&ws_url).await {
        Ok(w) => w,
        Err(e) => {
            shutdown_browser(None, &mut child).await;
            return Err(e);
        }
    };

    let mut state = CdpCaptureState::default();
    let _ = cdp_call_state(&mut ws, &mut state, "Network.enable", json!({})).await;
    let _ = cdp_call_state(&mut ws, &mut state, "Page.enable", json!({})).await;

    let started = Instant::now();
    let mut dc_first_seen: Option<Instant> = None;
    let mut last_nav_open: Option<Instant> = None;
    let mut open_entered_at: Option<Instant> = None;
    let mut reloaded_once = false;
    let mut final_sp_dc: Option<String> = None;

    let result = loop {
        if cancel.load(Ordering::Relaxed) {
            break Err("Spotify sign-in was cancelled.");
        }
        if let Ok(Some(_)) = child.try_wait() {
            break Err("Spotify sign-in was cancelled.");
        }
        if started.elapsed() >= Duration::from_secs(300) {
            break Err("Spotify sign-in timed out.");
        }

        let mut deferred = Vec::new();
        let drain_res = ws
            .drain_events(Duration::from_millis(250), &mut |ev| deferred.push(ev))
            .await;
        for ev in deferred {
            state.handle_event(ev);
        }
        if drain_res.is_err() {
            break Err("Spotify sign-in was cancelled.");
        }
        state.fetch_ready_bodies(&mut ws).await;

        let cookies_val = match cdp_call_state(&mut ws, &mut state, "Storage.getCookies", json!({}))
            .await
        {
            Ok(v) => v,
            Err(_) => cdp_call_state(&mut ws, &mut state, "Network.getAllCookies", json!({}))
                .await
                .unwrap_or(Value::Null),
        };
        let sp_dc = extract_sp_dc_from_cdp(&cookies_val);
        let cur_url = cdp_call_state(
            &mut ws,
            &mut state,
            "Runtime.evaluate",
            json!({ "expression": "location.href", "returnByValue": true }),
        )
        .await
        .ok()
        .and_then(|v| v.pointer("/result/value").and_then(Value::as_str).map(String::from))
        .unwrap_or_default();

        let Some(dc) = sp_dc else {
            dc_first_seen = None;
            open_entered_at = None;
            tokio::time::sleep(Duration::from_millis(250)).await;
            continue;
        };
        final_sp_dc = Some(dc.clone());
        let first_seen = *dc_first_seen.get_or_insert_with(Instant::now);

        if !is_open_spotify_url(&cur_url) {
            open_entered_at = None;
            let post_landing = is_spotify_post_login_landing(&cur_url);
            if post_landing || first_seen.elapsed() >= Duration::from_millis(1200) {
                let can_nav = last_nav_open.is_none_or(|t| t.elapsed() >= Duration::from_secs(6));
                if can_nav {
                    let _ = cdp_call_state(
                        &mut ws,
                        &mut state,
                        "Page.navigate",
                        json!({ "url": OPEN_SPOTIFY_URL }),
                    )
                    .await;
                    last_nav_open = Some(Instant::now());
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
            continue;
        }

        let entered = *open_entered_at.get_or_insert_with(Instant::now);
        if state.access_token.is_some() && state.is_anonymous != Some(true) {
            let ct_ready = state.client_token.is_some();
            let waited_enough = state
                .access_token_at
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(2));
            if ct_ready || waited_enough {
                break Ok(state.into_session(dc));
            }
        } else if !reloaded_once && entered.elapsed() >= Duration::from_secs(8) {
            reloaded_once = true;
            let _ = cdp_call_state(&mut ws, &mut state, "Page.reload", json!({})).await;
        } else if entered.elapsed() >= Duration::from_secs(18) {
            break Ok(state.into_session(dc));
        }

        tokio::time::sleep(Duration::from_millis(250)).await;
    };

    shutdown_browser(Some(&mut ws), &mut child).await;
    drop(profile);
    if result.is_err() {
        if let Some(dc) = final_sp_dc {
            if !cancel.load(Ordering::Relaxed) && started.elapsed() >= Duration::from_secs(300) {
                return Ok(CapturedSpotifySession {
                    sp_dc: dc,
                    ..Default::default()
                });
            }
        }
    }
    result
}

pub(super) async fn headless_spotify_token(
    sp_dc: &str,
) -> Result<CapturedSpotifySession, &'static str> {
    let browser = find_chromium_browser().ok_or("No Chromium-based browser found.")?;
    let port = free_local_port()?;
    let profile = tempfile::tempdir().map_err(|_| "Unable to create browser profile directory")?;

    let mut cmd = tokio::process::Command::new(&browser);
    cmd.arg("--headless=new")
        .arg(format!("--user-data-dir={}", profile.path().display()))
        .arg(format!("--remote-debugging-port={port}"))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-gpu")
        .arg("--disable-extensions")
        .arg("--mute-audio")
        .arg("about:blank")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x08000000);
    }

    let mut child = cmd
        .spawn()
        .map_err(|_| "Could not start headless browser for Spotify session.")?;

    let ws_url = match find_page_ws_url(port, &mut child, None).await {
        Ok(u) => u,
        Err(e) => {
            shutdown_browser(None, &mut child).await;
            return Err(e);
        }
    };
    let mut ws = match CdpWs::connect(&ws_url).await {
        Ok(w) => w,
        Err(e) => {
            shutdown_browser(None, &mut child).await;
            return Err(e);
        }
    };

    let mut state = CdpCaptureState::default();
    let _ = cdp_call_state(&mut ws, &mut state, "Network.enable", json!({})).await;
    let _ = cdp_call_state(
        &mut ws,
        &mut state,
        "Network.setCookie",
        json!({
            "name": "sp_dc",
            "value": sp_dc,
            "domain": ".spotify.com",
            "path": "/",
            "secure": true,
            "httpOnly": true,
            "sameSite": "None"
        }),
    )
    .await;
    let _ = cdp_call_state(
        &mut ws,
        &mut state,
        "Page.navigate",
        json!({ "url": OPEN_SPOTIFY_URL }),
    )
    .await;

    let started = Instant::now();
    let result = loop {
        if started.elapsed() >= Duration::from_secs(16) {
            break Err("Could not refresh Spotify web session via browser.");
        }
        let mut deferred = Vec::new();
        let drain_res = ws
            .drain_events(Duration::from_millis(250), &mut |ev| deferred.push(ev))
            .await;
        for ev in deferred {
            state.handle_event(ev);
        }
        if drain_res.is_err() {
            break Err("Headless browser closed unexpectedly.");
        }
        state.fetch_ready_bodies(&mut ws).await;

        if state.is_anonymous == Some(true) {
            break Err("Spotify rejected this sp_dc cookie. Sign in again.");
        }
        if state.access_token.is_some() {
            let ct_ready = state.client_token.is_some();
            let waited = state
                .access_token_at
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(1500));
            if ct_ready || waited {
                break Ok(state.into_session(sp_dc.to_owned()));
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    };

    shutdown_browser(Some(&mut ws), &mut child).await;
    drop(profile);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_server_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let len = payload.len();
        let mut out = Vec::new();
        out.push((if fin { 0x80 } else { 0 }) | (opcode & 0x0f));
        if len <= 125 {
            out.push(len as u8);
        } else if len <= 65535 {
            out.push(126);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            out.push(127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn ws_frame_encode_decode_roundtrip() {
        // Masked client frame (short)
        let mask = [0x12, 0x34, 0x56, 0x78];
        let payload = b"hello cdp";
        let frame = encode_ws_frame(0x1, payload, mask);
        let (decoded, used) = try_decode_ws_frame(&frame);
        assert_eq!(used, frame.len());
        match decoded {
            DecodedFrame::Complete {
                fin,
                opcode,
                payload: p,
            } => {
                assert!(fin);
                assert_eq!(opcode, 0x1);
                assert_eq!(p, payload);
            }
            _ => panic!("expected complete short frame"),
        }

        // 16-bit extended length
        let med = vec![b'a'; 300];
        let frame_med = encode_ws_frame(0x1, &med, mask);
        let (decoded, used) = try_decode_ws_frame(&frame_med);
        assert_eq!(used, frame_med.len());
        match decoded {
            DecodedFrame::Complete { payload: p, .. } => assert_eq!(p, med),
            _ => panic!("expected complete medium frame"),
        }

        // Unmasked 16-bit server frame & truncated detection
        let srv = encode_server_frame(true, 0x1, &med);
        assert!(matches!(
            try_decode_ws_frame(&srv[..srv.len() - 5]).0,
            DecodedFrame::NeedMore
        ));
        let (decoded, used) = try_decode_ws_frame(&srv);
        assert_eq!(used, srv.len());
        match decoded {
            DecodedFrame::Complete { payload: p, .. } => assert_eq!(p, med),
            _ => panic!("expected complete server frame"),
        }

        // 64-bit extended length header
        let mut big = vec![0x81, 127];
        big.extend_from_slice(&(70_000u64).to_be_bytes());
        assert!(matches!(try_decode_ws_frame(&big).0, DecodedFrame::NeedMore));
        big.extend(std::iter::repeat_n(b'x', 70_000));
        let (decoded, used) = try_decode_ws_frame(&big);
        assert_eq!(used, big.len());
        match decoded {
            DecodedFrame::Complete { payload: p, .. } => assert_eq!(p.len(), 70_000),
            _ => panic!("expected complete 64-bit frame"),
        }
    }

    #[tokio::test]
    async fn ws_fragmented_and_ping_handling() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req = [0u8; 1024];
            let _ = sock.read(&mut req).await.unwrap();
            sock.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n")
                .await
                .unwrap();
            // Send ping, then fragmented text message across two frames
            sock.write_all(&encode_server_frame(true, 0x9, b"hi"))
                .await
                .unwrap();
            sock.write_all(&encode_server_frame(false, 0x1, b"{\"ok\":"))
                .await
                .unwrap();
            sock.write_all(&encode_server_frame(true, 0x0, b"true}"))
                .await
                .unwrap();
            // Verify client sent masked Pong
            let mut pong_buf = [0u8; 32];
            let n = sock.read(&mut pong_buf).await.unwrap();
            let (frame, _) = try_decode_ws_frame(&pong_buf[..n]);
            match frame {
                DecodedFrame::Complete { opcode, payload, .. } => {
                    assert_eq!(opcode, 0xA);
                    assert_eq!(payload, b"hi");
                }
                _ => panic!("expected pong frame"),
            }
        });

        let mut ws = CdpWs::connect(&format!("ws://127.0.0.1:{}/devtools/page/1", addr.port()))
            .await
            .unwrap();
        let txt = ws.recv_text().await.unwrap();
        assert_eq!(txt, "{\"ok\":true}");
        server.await.unwrap();
    }

    #[test]
    fn extract_sp_dc_checks_domain_and_value() {
        let val = json!({
            "cookies": [
                { "name": "sp_dc", "value": "wrong_host", "domain": "example.com" },
                { "name": "sp_dc", "value": "   ", "domain": ".spotify.com" },
                { "name": "other", "value": "123", "domain": ".spotify.com" },
                { "name": "sp_dc", "value": "AQD_REAL_COOKIE", "domain": ".spotify.com" }
            ]
        });
        assert_eq!(
            extract_sp_dc_from_cdp(&val).as_deref(),
            Some("AQD_REAL_COOKIE")
        );
        let empty = json!({ "cookies": [{ "name": "sp_dc", "value": "x", "domain": "evil.com" }] });
        assert!(extract_sp_dc_from_cdp(&empty).is_none());
    }

    #[test]
    fn parse_cdp_token_and_client_token_bodies() {
        let mut st = CdpCaptureState::default();
        st.parse_body_value(
            ReqKind::Token,
            &json!({
                "accessToken": "tok_user_1",
                "isAnonymous": false,
                "clientId": "cid_abc",
                "accessTokenExpirationTimestampMs": 9_999_999_999_999u64
            }),
        );
        assert_eq!(st.access_token.as_deref(), Some("tok_user_1"));
        assert_eq!(st.client_id.as_deref(), Some("cid_abc"));
        assert_eq!(st.is_anonymous, Some(false));
        assert!(st.expires_in.unwrap() >= 60);

        st.parse_body_value(
            ReqKind::ClientToken,
            &json!({ "granted_token": { "token": "ct_xyz" } }),
        );
        assert_eq!(st.client_token.as_deref(), Some("ct_xyz"));

        // Anonymous token clears prior access token and flags anonymous.
        st.parse_body_value(
            ReqKind::Token,
            &json!({ "accessToken": "tok_anon", "isAnonymous": true }),
        );
        assert_eq!(st.is_anonymous, Some(true));
        assert!(st.access_token.is_none());
        let sess = st.into_session("dc_val".into());
        assert!(sess.access_token.is_none());
    }

    #[test]
    fn extract_sp_dc_from_sqlite_bytes_finds_latest_cookie() {
        let old_val = format!("AQ{}", "a".repeat(80));
        let new_val = format!("AQ{}", "b".repeat(120));
        let mut raw = Vec::new();
        raw.extend_from_slice(b"\x00\x05sp_dc");
        raw.extend_from_slice(old_val.as_bytes());
        raw.extend_from_slice(b".spotify.com/\x00");
        raw.extend_from_slice(b"junk_noise");
        raw.extend_from_slice(b"\x00\x05sp_dc");
        raw.extend_from_slice(new_val.as_bytes());
        raw.extend_from_slice(b".spotify.com/\x00");
        assert_eq!(
            extract_sp_dc_from_sqlite_bytes(&raw).as_deref(),
            Some(new_val.as_str())
        );
        let mut wrong = Vec::new();
        wrong.extend_from_slice(b"sp_dc");
        wrong.extend_from_slice(new_val.as_bytes());
        wrong.extend_from_slice(b"example.com");
        assert!(extract_sp_dc_from_sqlite_bytes(&wrong).is_none());
    }
}
