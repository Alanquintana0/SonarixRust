use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use soranix_core::audio_math::EqSettings;
use soranix_core::error::{CoreError, CoreResult};
use soranix_core::soundcloud::{ScCookies, ScWriteDelegate, ScWriteFuture, ScWriteResponse};
use soranix_core::storage::AppPaths;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::{oneshot, Notify};

const EVAL_RPC_JS: &str = include_str!("../../frontend/injected/eval-rpc.js");
const EQ_FRAME_JS: &str = include_str!("../../frontend/injected/eq-frame.js");
const YTM_PRELOAD_JS: &str = include_str!("../../frontend/injected/ytm-preload.js");
const YTM_BRIDGE_JS: &str = include_str!("../../frontend/injected/ytm-bridge.js");
const SPW_PRELOAD_JS: &str = include_str!("../../frontend/injected/spw-preload.js");

const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

pub struct WebviewEvalBroker {
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
}

impl WebviewEvalBroker {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
        })
    }

    pub fn resolve(&self, id: u64, ok: bool, value: Value, error: Option<String>) {
        if let Some(tx) = self.pending.lock().unwrap().remove(&id) {
            let res = if ok {
                Ok(value)
            } else {
                Err(error.unwrap_or_else(|| "eval failed".to_string()))
            };
            let _ = tx.send(res);
        }
    }

    pub async fn eval_async(
        &self,
        win: &WebviewWindow,
        expr_js: &str,
        timeout: Duration,
    ) -> CoreResult<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);

        let bootstrap = format!(
            "if (typeof window.__sxEvalRpc !== 'function') {{ {EVAL_RPC_JS} }}"
        );
        let wrapped = format!(
            "{bootstrap}\nwindow.__sxEvalRpc({id}, async () => {{ return ({expr_js}); }});"
        );
        if let Err(e) = win.eval(&wrapped) {
            self.pending.lock().unwrap().remove(&id);
            return Err(CoreError::internal(format!("webview eval failed: {e}")));
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(CoreError::upstream(e)),
            Ok(Err(_)) => Err(CoreError::internal("webview eval channel closed")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                tracing::warn!("webview eval_async timed out (id={id})");
                Err(CoreError::upstream("webview call timed out"))
            }
        }
    }
}

pub struct PageReady {
    ready: AtomicBool,
    notify: Notify,
    last_url: Mutex<String>,
}

impl PageReady {
    fn new() -> Self {
        Self {
            ready: AtomicBool::new(false),
            notify: Notify::new(),
            last_url: Mutex::new(String::new()),
        }
    }

    fn mark_started(&self, url: &str) {
        self.ready.store(false, Ordering::SeqCst);
        *self.last_url.lock().unwrap() = url.to_string();
    }

    fn mark_finished(&self, url: &str, expected_prefix: &str) {
        *self.last_url.lock().unwrap() = url.to_string();
        if url.starts_with(expected_prefix) {
            self.ready.store(true, Ordering::SeqCst);
            self.notify.notify_waiters();
        }
    }

    fn reset(&self) {
        self.ready.store(false, Ordering::SeqCst);
        *self.last_url.lock().unwrap() = String::new();
    }

    fn last_url(&self) -> String {
        self.last_url.lock().unwrap().clone()
    }

    async fn wait(&self, timeout: Duration) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.notify.notified();
            if self.ready.load(Ordering::SeqCst) {
                return Ok(());
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return Err(self.last_url());
            }
        }
    }
}

fn page_not_ready_err(label: &str, last_url: &str) -> CoreError {
    if last_url.is_empty() {
        CoreError::upstream(format!("{label} page did not finish loading"))
    } else {
        CoreError::upstream(format!(
            "{label} page did not finish loading (last URL: {last_url})"
        ))
    }
}

pub struct WebviewManager {
    pub paths: AppPaths,
    pub broker: Arc<WebviewEvalBroker>,
    pub ytm_logging_in: AtomicBool,
    pub spw_logging_in: AtomicBool,
    pub spw_last_used: Mutex<Option<Instant>>,
    pub sc_signing_in: AtomicBool,
    ytm_ready: PageReady,
    spw_ready: PageReady,
    scw_ready: PageReady,
}

impl WebviewManager {
    pub fn new(paths: AppPaths, broker: Arc<WebviewEvalBroker>) -> Arc<Self> {
        Arc::new(Self {
            paths,
            broker,
            ytm_logging_in: AtomicBool::new(false),
            spw_logging_in: AtomicBool::new(false),
            spw_last_used: Mutex::new(None),
            sc_signing_in: AtomicBool::new(false),
            ytm_ready: PageReady::new(),
            spw_ready: PageReady::new(),
            scw_ready: PageReady::new(),
        })
    }

    pub fn ensure_ytm(self: &Arc<Self>, app: &AppHandle) -> CoreResult<WebviewWindow> {
        if let Some(w) = app.get_webview_window("ytm") {
            return Ok(w);
        }
        self.ytm_ready.reset();
        let url = tauri::Url::parse("https://music.youtube.com/").unwrap();
        let app_ev = app.clone();
        let mgr = Arc::clone(self);
        let w = WebviewWindowBuilder::new(app, "ytm", WebviewUrl::External(url))
            .title("Soranix - YouTube Music")
            .inner_size(1100.0, 760.0)
            .visible(false)
            .user_agent(CHROME_UA)
            .data_directory(self.paths.user_data.join("persist-ytm"))
            .initialization_script(EVAL_RPC_JS)
            .initialization_script(YTM_PRELOAD_JS)
            .initialization_script(YTM_BRIDGE_JS)
            .initialization_script(EQ_FRAME_JS)
            .on_page_load(move |win, payload| {
                let url_str = payload.url().as_str();
                match payload.event() {
                    tauri::webview::PageLoadEvent::Started => {
                        tracing::debug!("ytm page loading: {url_str}");
                        mgr.ytm_ready.mark_started(url_str);
                    }
                    tauri::webview::PageLoadEvent::Finished => {
                        tracing::info!("ytm page loaded: {url_str}");
                        mgr.ytm_ready
                            .mark_finished(url_str, "https://music.youtube.com/");
                        if url_str.starts_with("https://music.youtube.com/")
                            && mgr.ytm_logging_in.swap(false, Ordering::SeqCst)
                        {
                            let _ = win.hide();
                            let _ = app_ev.emit("ytm-event", "login-done");
                        }
                    }
                }
            })
            .build()
            .map_err(|e| CoreError::internal(format!("Cannot create ytm webview: {e}")))?;
        Ok(w)
    }

    pub async fn ytm_call(
        self: &Arc<Self>,
        app: &AppHandle,
        fn_name: &str,
        args: Vec<Value>,
    ) -> CoreResult<Value> {
        match fn_name {
            "stop" => {
                if let Some(w) = app.get_webview_window("ytm") {
                    let _ = w.destroy();
                }
                self.ytm_logging_in.store(false, Ordering::SeqCst);
                self.ytm_ready.reset();
                return Ok(json!(true));
            }
            "login" => {
                let w = self.ensure_ytm(app)?;
                self.ytm_logging_in.store(true, Ordering::SeqCst);
                let login_url = tauri::Url::parse(
                    "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F",
                )
                .unwrap();
                let _ = w.navigate(login_url);
                let _ = w.show();
                let _ = w.set_focus();
                return Ok(json!(true));
            }
            "show" => {
                let w = self.ensure_ytm(app)?;
                let _ = w.show();
                let _ = w.set_focus();
                return Ok(json!(true));
            }
            "logout" => {
                let w = self.ensure_ytm(app)?;
                self.ytm_ready.reset();
                let _ = w.clear_all_browsing_data();
                let _ = w.navigate(tauri::Url::parse("https://music.youtube.com/").unwrap());
                return Ok(json!(true));
            }
            _ => {}
        }

        if self.ytm_logging_in.load(Ordering::SeqCst) {
            return Err(CoreError::upstream("YouTube Music sign-in in progress"));
        }
        let w = self.ensure_ytm(app)?;
        self.ytm_ready
            .wait(Duration::from_secs(15))
            .await
            .map_err(|last_url| page_not_ready_err("YouTube Music", &last_url))?;
        let fn_lit = serde_json::to_string(fn_name)?;
        let args_lit = serde_json::to_string(&args)?;
        let needs_cfg = !matches!(
            fn_name,
            "hello"
                | "state"
                | "play"
                | "pause"
                | "seek"
                | "vol"
                | "next"
                | "prev"
                | "load"
                | "cue"
                | "frame"
        );
        let wait_js = if needs_cfg {
            "const deadline = Date.now() + 6000; while ((!window.__sx || !window.ytcfg?.get) && Date.now() < deadline) await new Promise(r => setTimeout(r, 100));"
        } else {
            ""
        };
        let js = format!(
            "(async () => {{ {wait_js} if (!window.__sx || typeof window.__sx[{fn_lit}] !== 'function') throw new Error('ytm bridge not ready'); return window.__sx[{fn_lit}](...{args_lit}); }})()"
        );
        let res = self
            .broker
            .eval_async(&w, &js, Duration::from_secs(20))
            .await?;
        if fn_name == "hello" && res.get("hasMseAudio").and_then(Value::as_bool) == Some(false) {
            tracing::warn!(
                "YouTube Music webview lacks MSE audio codecs (audio/webm opus / audio/mp4 aac); on Linux install: sudo apt install -y gstreamer1.0-plugins-bad gstreamer1.0-libav"
            );
        }
        Ok(res)
    }

    pub fn ensure_spw(self: &Arc<Self>, app: &AppHandle) -> CoreResult<WebviewWindow> {
        *self.spw_last_used.lock().unwrap() = Some(Instant::now());
        if let Some(w) = app.get_webview_window("spw") {
            return Ok(w);
        }
        self.spw_ready.reset();
        let url = tauri::Url::parse("https://open.spotify.com/").unwrap();
        let app_ev = app.clone();
        let mgr = Arc::clone(self);
        let w = WebviewWindowBuilder::new(app, "spw", WebviewUrl::External(url))
            .title("Soranix - Spotify Web Player")
            .inner_size(1100.0, 760.0)
            .visible(false)
            .user_agent(CHROME_UA)
            .initialization_script(EVAL_RPC_JS)
            .initialization_script(SPW_PRELOAD_JS)
            .on_page_load(move |win, payload| {
                let url_str = payload.url().as_str();
                match payload.event() {
                    tauri::webview::PageLoadEvent::Started => {
                        tracing::debug!("spw page loading: {url_str}");
                        mgr.spw_ready.mark_started(url_str);
                    }
                    tauri::webview::PageLoadEvent::Finished => {
                        tracing::info!("spw page loaded: {url_str}");
                        mgr.spw_ready
                            .mark_finished(url_str, "https://open.spotify.com/");
                        if url_str.starts_with("https://open.spotify.com/")
                            && mgr.spw_logging_in.load(Ordering::SeqCst)
                        {
                            let has_dc = win
                                .cookies()
                                .map(|cs| cs.iter().any(|c| c.name() == "sp_dc"))
                                .unwrap_or(false);
                            if has_dc {
                                mgr.spw_logging_in.store(false, Ordering::SeqCst);
                                let _ = win.hide();
                                let _ = app_ev.emit("spw-event", "login-done");
                            }
                        }
                    }
                }
            })
            .build()
            .map_err(|e| CoreError::internal(format!("Cannot create spw webview: {e}")))?;

        let app_idle = app.clone();
        let mgr_idle = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                let Some(w) = app_idle.get_webview_window("spw") else {
                    break;
                };
                if w.is_visible().unwrap_or(false) {
                    continue;
                }
                let expired = mgr_idle
                    .spw_last_used
                    .lock()
                    .unwrap()
                    .is_some_and(|t| t.elapsed() >= Duration::from_secs(60));
                if expired {
                    mgr_idle.spw_ready.reset();
                    let _ = w.destroy();
                    break;
                }
            }
        });

        Ok(w)
    }

    pub async fn spw_call(
        self: &Arc<Self>,
        app: &AppHandle,
        fn_name: &str,
        args: Vec<Value>,
    ) -> CoreResult<Value> {
        match fn_name {
            "stop" => {
                if let Some(w) = app.get_webview_window("spw") {
                    let _ = w.destroy();
                }
                self.spw_logging_in.store(false, Ordering::SeqCst);
                self.spw_ready.reset();
                return Ok(json!(true));
            }
            "logout" => {
                if let Some(w) = app.get_webview_window("spw") {
                    let _ = w.clear_all_browsing_data();
                    let _ = w.destroy();
                }
                self.spw_logging_in.store(false, Ordering::SeqCst);
                self.spw_ready.reset();
                return Ok(json!(true));
            }
            "login" => {
                let w = self.ensure_spw(app)?;
                self.spw_logging_in.store(true, Ordering::SeqCst);
                let u = tauri::Url::parse(
                    "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F",
                )
                .unwrap();
                let _ = w.navigate(u);
                let _ = w.show();
                let _ = w.set_focus();
                return Ok(json!(true));
            }
            "show" => {
                let w = self.ensure_spw(app)?;
                let _ = w.show();
                let _ = w.set_focus();
                return Ok(json!(true));
            }
            "hide" => {
                self.spw_logging_in.store(false, Ordering::SeqCst);
                if let Some(w) = app.get_webview_window("spw") {
                    let _ = w.hide();
                }
                return Ok(json!(true));
            }
            "reload" => {
                let w = self.ensure_spw(app)?;
                self.spw_ready.reset();
                let _ = w.eval("location.reload()");
                return Ok(json!(true));
            }
            _ => {}
        }

        let w = self.ensure_spw(app)?;
        match fn_name {
            "status" => {
                let has_dc = w
                    .cookies()
                    .map(|cs| cs.iter().any(|c| c.name() == "sp_dc"))
                    .unwrap_or(false);
                if !has_dc {
                    return Ok(json!({ "signedIn": false, "noCookie": true }));
                }
                if self.spw_logging_in.load(Ordering::SeqCst) {
                    return Ok(json!({ "signedIn": false }));
                }
                self.spw_ready
                    .wait(Duration::from_secs(15))
                    .await
                    .map_err(|last_url| page_not_ready_err("Spotify web player", &last_url))?;
                self.broker
                    .eval_async(
                        &w,
                        "window.__sxw ? window.__sxw.status() : { signedIn: false }",
                        Duration::from_secs(10),
                    )
                    .await
            }
            "hashes" => {
                if self.spw_logging_in.load(Ordering::SeqCst) {
                    return Err(CoreError::upstream("Spotify sign-in in progress"));
                }
                self.spw_ready
                    .wait(Duration::from_secs(15))
                    .await
                    .map_err(|last_url| page_not_ready_err("Spotify web player", &last_url))?;
                self.broker
                    .eval_async(&w, "window.__sxw.listHashes()", Duration::from_secs(20))
                    .await
            }
            "webApi" => {
                if self.spw_logging_in.load(Ordering::SeqCst) {
                    return Err(CoreError::upstream("Spotify sign-in in progress"));
                }
                self.spw_ready
                    .wait(Duration::from_secs(15))
                    .await
                    .map_err(|last_url| page_not_ready_err("Spotify web player", &last_url))?;
                let m = serde_json::to_string(args.first().and_then(Value::as_str).unwrap_or("GET"))?;
                let p = serde_json::to_string(args.get(1).and_then(Value::as_str).unwrap_or(""))?;
                let b = serde_json::to_string(args.get(2).unwrap_or(&Value::Null))?;
                self.broker
                    .eval_async(
                        &w,
                        &format!("window.__sxw.webApi({m}, {p}, {b})"),
                        Duration::from_secs(20),
                    )
                    .await
            }
            "query" => {
                let name = args.first().and_then(Value::as_str).unwrap_or("");
                if !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric())
                    || name.is_empty()
                    || name.len() > 60
                {
                    return Err(CoreError::validation("bad Pathfinder operation name"));
                }
                if self.spw_logging_in.load(Ordering::SeqCst) {
                    return Err(CoreError::upstream("Spotify sign-in in progress"));
                }
                self.spw_ready
                    .wait(Duration::from_secs(15))
                    .await
                    .map_err(|last_url| page_not_ready_err("Spotify web player", &last_url))?;
                let n = serde_json::to_string(name)?;
                let v = serde_json::to_string(args.get(1).unwrap_or(&json!({})))?;
                self.broker
                    .eval_async(
                        &w,
                        &format!("window.__sxw.query({n}, {v})"),
                        Duration::from_secs(20),
                    )
                    .await
            }
            _ => Err(CoreError::validation("unknown Spotify web call")),
        }
    }

    pub fn ensure_scw(self: &Arc<Self>, app: &AppHandle) -> CoreResult<WebviewWindow> {
        if let Some(w) = app.get_webview_window("scw") {
            return Ok(w);
        }
        self.scw_ready.reset();
        let url = tauri::Url::parse("https://soundcloud.com/").unwrap();
        let mgr = Arc::clone(self);
        let w = WebviewWindowBuilder::new(app, "scw", WebviewUrl::External(url))
            .title("Soranix - SoundCloud")
            .inner_size(1000.0, 780.0)
            .visible(false)
            .user_agent(CHROME_UA)
            .data_directory(self.paths.user_data.join("persist-sc"))
            .initialization_script(EVAL_RPC_JS)
            .on_page_load(move |_win, payload| {
                let url_str = payload.url().as_str();
                match payload.event() {
                    tauri::webview::PageLoadEvent::Started => {
                        tracing::debug!("scw page loading: {url_str}");
                        mgr.scw_ready.mark_started(url_str);
                    }
                    tauri::webview::PageLoadEvent::Finished => {
                        tracing::info!("scw page loaded: {url_str}");
                        mgr.scw_ready
                            .mark_finished(url_str, "https://soundcloud.com/");
                    }
                }
            })
            .build()
            .map_err(|e| CoreError::internal(format!("Cannot create scw webview: {e}")))?;
        Ok(w)
    }

    pub fn sync_sc_cookies_from_webview(&self, app: &AppHandle) -> Option<ScCookies> {
        let w = app.get_webview_window("scw")?;
        let list = w.cookies().ok()?;
        let mut out = ScCookies::default();
        for c in list {
            let domain = c.domain().unwrap_or("");
            if !domain.contains("soundcloud.com") {
                continue;
            }
            if c.name() == "oauth_token" {
                out.oauth_token = Some(c.value().to_string());
                out.oauth_exp = Some(soranix_core::soundcloud::sc_token_exp(c.value()));
            } else if c.name() == "datadome" {
                out.datadome = Some(c.value().to_string());
            } else {
                out.extra.insert(c.name().to_string(), c.value().to_string());
            }
        }
        Some(out)
    }

    pub fn ytm_cookie_header(&self, app: &AppHandle) -> Option<String> {
        let w = app.get_webview_window("ytm")?;
        let list = w.cookies().ok()?;
        let pairs: Vec<String> = list
            .into_iter()
            .filter(|c| c.domain().is_some_and(|d| d.contains("youtube.com")))
            .map(|c| format!("{}={}", c.name(), c.value()))
            .collect();
        if pairs.is_empty() {
            None
        } else {
            Some(pairs.join("; "))
        }
    }
}

pub struct TauriScWriteDelegate {
    pub app: AppHandle,
    pub webviews: Arc<WebviewManager>,
}

impl ScWriteDelegate for TauriScWriteDelegate {
    fn write_request<'a>(
        &'a self,
        method: &'a str,
        url: &'a str,
        oauth_token: &'a str,
        body: Option<Value>,
    ) -> ScWriteFuture<'a> {
        Box::pin(async move {
            let w = self.webviews.ensure_scw(&self.app)?;
            self.webviews
                .scw_ready
                .wait(Duration::from_secs(15))
                .await
                .map_err(|last_url| page_not_ready_err("SoundCloud", &last_url))?;
            let m_lit = serde_json::to_string(method)?;
            let u_lit = serde_json::to_string(url)?;
            let t_lit = serde_json::to_string(oauth_token)?;
            let b_lit = match body {
                Some(b) => serde_json::to_string(&b.to_string())?,
                None => "undefined".to_string(),
            };
            let js = format!(
                "(async () => {{
                    const dd = (document.cookie.match(/(?:^|; )datadome=([^;]+)/) || [])[1] || '';
                    const h = {{ Accept: 'application/json', Authorization: 'OAuth ' + {t_lit} }};
                    if (dd) h['x-datadome-clientid'] = decodeURIComponent(dd);
                    const body = {b_lit};
                    if (body !== undefined) h['Content-Type'] = 'application/json';
                    const r = await fetch({u_lit}, {{ method: {m_lit}, credentials: 'include', headers: h, body }});
                    return {{ status: r.status, text: await r.text() }};
                }})()"
            );
            let res = self
                .webviews
                .broker
                .eval_async(&w, &js, Duration::from_secs(20))
                .await?;
            let status = res.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
            let text = res
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Ok(ScWriteResponse { status, text })
        })
    }
}

pub fn apply_eq(app: &AppHandle, eq: &EqSettings) {
    let Ok(json_str) = serde_json::to_string(eq) else {
        return;
    };
    let js = format!(
        "(() => {{ if (!window.__sxEq) {{ {EQ_FRAME_JS} }} window.__sxEq && window.__sxEq.set({json_str}); }})();"
    );
    for label in ["main", "ytm"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.eval(&js);
        }
    }
}

pub fn apply_audio_out(app: &AppHandle, name: &str) {
    let Ok(name_lit) = serde_json::to_string(name) else {
        return;
    };
    let js = format!("window.__sxEq && window.__sxEq.setSink({name_lit});");
    for label in ["main", "ytm"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.eval(&js);
        }
    }
}

pub fn query_audio_stats<'a>(
    app: &'a AppHandle,
    broker: &'a WebviewEvalBroker,
) -> Pin<Box<dyn Future<Output = Value> + Send + 'a>> {
    Box::pin(async move {
        let Some(main) = app.get_webview_window("main") else {
            return Value::Null;
        };
        broker
            .eval_async(
                &main,
                "window.__sxEq ? window.__sxEq.stats : null",
                Duration::from_secs(3),
            )
            .await
            .unwrap_or(Value::Null)
    })
}
