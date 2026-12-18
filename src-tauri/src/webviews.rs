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

    fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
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

fn is_open_spotify_url(url: &str) -> bool {
    tauri::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https" && u.host_str().is_some_and(|h| h.eq_ignore_ascii_case("open.spotify.com"))
    })
}

fn is_spotify_post_login_landing(url: &str) -> bool {
    let Ok(u) = tauri::Url::parse(url) else {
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

fn is_allowed_spw_popup_url(url: &tauri::Url) -> bool {
    if url.as_str() == "about:blank" {
        return true;
    }
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let h = host.to_ascii_lowercase();
    let matches_suffix = |base: &str| h == base || h.ends_with(&format!(".{base}"));
    matches_suffix("spotify.com")
        || matches_suffix("google.com")
        || matches_suffix("apple.com")
        || matches_suffix("facebook.com")
        || h == "login.microsoftonline.com"
        || h == "login.live.com"
}

fn extract_sp_dc_cookie(cookies: &[tauri::webview::Cookie<'_>]) -> Option<String> {
    cookies.iter().find_map(|c| {
        if c.name() != "sp_dc" {
            return None;
        }
        let val = c.value().trim();
        if val.is_empty() {
            return None;
        }
        let domain_ok = c
            .domain()
            .is_none_or(|d| d.to_ascii_lowercase().contains("spotify.com"));
        if domain_ok {
            Some(val.to_string())
        } else {
            None
        }
    })
}

pub struct WebviewManager {
    pub paths: AppPaths,
    pub broker: Arc<WebviewEvalBroker>,
    pub ytm_logging_in: AtomicBool,
    pub spw_logging_in: AtomicBool,
    pub spw_login_gen: AtomicU64,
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
            spw_login_gen: AtomicU64::new(0),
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

    fn spw_sp_dc_cookie(&self, win: &WebviewWindow) -> Option<String> {
        let open_url = tauri::Url::parse("https://open.spotify.com/").unwrap();
        match win.cookies_for_url(open_url) {
            Ok(cs) => {
                if let Some(dc) = extract_sp_dc_cookie(&cs) {
                    return Some(dc);
                }
            }
            Err(e) => tracing::debug!("spw cookies_for_url failed: {e}"),
        }
        match win.cookies() {
            Ok(cs) => extract_sp_dc_cookie(&cs),
            Err(e) => {
                tracing::debug!("spw cookies() failed: {e}");
                None
            }
        }
    }

    pub fn ensure_spw(self: &Arc<Self>, app: &AppHandle) -> CoreResult<WebviewWindow> {
        *self.spw_last_used.lock().unwrap() = Some(Instant::now());
        if let Some(w) = app.get_webview_window("spw") {
            return Ok(w);
        }
        self.spw_ready.reset();
        let url = tauri::Url::parse("https://open.spotify.com/").unwrap();
        let app_ev = app.clone();
        let app_nw = app.clone();
        let mgr = Arc::clone(self);
        let mgr_nw = Arc::clone(self);
        let mgr_ev = Arc::clone(self);
        let w = WebviewWindowBuilder::new(app, "spw", WebviewUrl::External(url))
            .title("Soranix - Spotify Web Player")
            .inner_size(1100.0, 760.0)
            .visible(false)
            .user_agent(CHROME_UA)
            .data_directory(self.paths.user_data.join("persist-spw"))
            .initialization_script(EVAL_RPC_JS)
            .initialization_script(SPW_PRELOAD_JS)
            .on_new_window(move |url, _features| {
                if is_open_spotify_url(url.as_str()) {
                    if let Some(spw) = app_nw.get_webview_window("spw") {
                        mgr_nw.spw_ready.reset();
                        let _ = spw.navigate(url);
                    }
                    return tauri::webview::NewWindowResponse::Deny;
                }
                if mgr_nw.spw_logging_in.load(Ordering::SeqCst) && is_allowed_spw_popup_url(&url) {
                    return tauri::webview::NewWindowResponse::Allow;
                }
                tauri::webview::NewWindowResponse::Deny
            })
            .on_page_load(move |_win, payload| {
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
                    }
                }
            })
            .build()
            .map_err(|e| CoreError::internal(format!("Cannot create spw webview: {e}")))?;

        let w_ev = w.clone();
        w.on_window_event(move |event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = w_ev.hide();
                if mgr_ev.spw_logging_in.swap(false, Ordering::SeqCst) {
                    mgr_ev.spw_login_gen.fetch_add(1, Ordering::SeqCst);
                    let _ = app_ev.emit("spw-event", "login-cancel");
                }
            }
            tauri::WindowEvent::Destroyed => {
                mgr_ev.spw_ready.reset();
                if mgr_ev.spw_logging_in.swap(false, Ordering::SeqCst) {
                    mgr_ev.spw_login_gen.fetch_add(1, Ordering::SeqCst);
                    let _ = app_ev.emit("spw-event", "login-cancel");
                }
            }
            _ => {}
        });

        let app_idle = app.clone();
        let mgr_idle = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                let Some(w) = app_idle.get_webview_window("spw") else {
                    break;
                };
                if w.is_visible().unwrap_or(false)
                    || mgr_idle.spw_logging_in.load(Ordering::SeqCst)
                {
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

    async fn wait_spw_open_ready(&self, w: &WebviewWindow) -> CoreResult<()> {
        if w.url()
            .map(|u| !is_open_spotify_url(u.as_str()))
            .unwrap_or(false)
        {
            self.spw_ready.reset();
            let _ = w.navigate(tauri::Url::parse("https://open.spotify.com/").unwrap());
        }
        self.spw_ready
            .wait(Duration::from_secs(15))
            .await
            .map_err(|last_url| page_not_ready_err("Spotify web player", &last_url))
    }

    pub async fn spw_call(
        self: &Arc<Self>,
        app: &AppHandle,
        fn_name: &str,
        args: Vec<Value>,
    ) -> CoreResult<Value> {
        match fn_name {
            "stop" => {
                self.spw_login_gen.fetch_add(1, Ordering::SeqCst);
                self.spw_logging_in.store(false, Ordering::SeqCst);
                if let Some(w) = app.get_webview_window("spw") {
                    let _ = w.destroy();
                }
                self.spw_ready.reset();
                return Ok(json!(true));
            }
            "logout" => {
                self.spw_login_gen.fetch_add(1, Ordering::SeqCst);
                self.spw_logging_in.store(false, Ordering::SeqCst);
                self.spw_ready.reset();
                if let Some(w) = app.get_webview_window("spw") {
                    let _ = w.clear_all_browsing_data();
                    let _ = w.destroy();
                } else {
                    let _ = std::fs::remove_dir_all(self.paths.user_data.join("persist-spw"));
                }
                return Ok(json!(true));
            }
            "login" => {
                let w = self.ensure_spw(app)?;
                let gen = self.spw_login_gen.fetch_add(1, Ordering::SeqCst) + 1;
                self.spw_logging_in.store(true, Ordering::SeqCst);
                let mut prev_dc = self.spw_sp_dc_cookie(&w);
                self.spw_ready.reset();
                let u = tauri::Url::parse(
                    "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F",
                )
                .unwrap();
                let _ = w.navigate(u);
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();

                let app_poll = app.clone();
                let mgr = Arc::clone(self);
                tauri::async_runtime::spawn(async move {
                    let mut dc_first_seen: Option<Instant> = None;
                    let mut last_nav_to_open: Option<Instant> = None;
                    let mut open_entered_at: Option<Instant> = None;
                    let mut auth_seen_without_ct: u8 = 0;
                    let mut reloaded_once = false;

                    for _ in 0..1000 {
                        tokio::time::sleep(Duration::from_millis(600)).await;
                        if mgr.spw_login_gen.load(Ordering::SeqCst) != gen
                            || !mgr.spw_logging_in.load(Ordering::SeqCst)
                        {
                            return;
                        }
                        *mgr.spw_last_used.lock().unwrap() = Some(Instant::now());

                        let Some(win) = app_poll.get_webview_window("spw") else {
                            if mgr.spw_login_gen.load(Ordering::SeqCst) == gen
                                && mgr.spw_logging_in.swap(false, Ordering::SeqCst)
                            {
                                let _ = app_poll.emit("spw-event", "login-cancel");
                            }
                            return;
                        };

                        let cur_dc = mgr.spw_sp_dc_cookie(&win);
                        let cur_url = win
                            .url()
                            .map(|u| u.to_string())
                            .unwrap_or_else(|_| mgr.spw_ready.last_url());

                        let Some(dc) = cur_dc else {
                            prev_dc = None;
                            dc_first_seen = None;
                            open_entered_at = None;
                            auth_seen_without_ct = 0;
                            continue;
                        };

                        let first_seen = *dc_first_seen.get_or_insert_with(Instant::now);
                        let dc_is_fresh = prev_dc.as_deref() != Some(dc.as_str());

                        if !is_open_spotify_url(&cur_url) {
                            open_entered_at = None;
                            auth_seen_without_ct = 0;
                            let post_landing = is_spotify_post_login_landing(&cur_url);
                            if post_landing || dc_is_fresh {
                                if !post_landing && first_seen.elapsed() < Duration::from_millis(1500)
                                {
                                    continue;
                                }
                                let can_nav = last_nav_to_open
                                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(6));
                                if can_nav {
                                    tracing::info!(
                                        "spw login detected sp_dc at {cur_url}; navigating to open.spotify.com"
                                    );
                                    mgr.spw_ready.reset();
                                    let _ = win.navigate(
                                        tauri::Url::parse("https://open.spotify.com/").unwrap(),
                                    );
                                    last_nav_to_open = Some(Instant::now());
                                }
                            }
                            continue;
                        }

                        let entered = *open_entered_at.get_or_insert_with(Instant::now);
                        if !mgr.spw_ready.is_ready() && entered.elapsed() < Duration::from_secs(4) {
                            continue;
                        }

                        let probe = mgr
                            .broker
                            .eval_async(
                                &win,
                                "window.__sxw ? window.__sxw.status() : null",
                                Duration::from_secs(4),
                            )
                            .await;

                        match probe {
                            Ok(val) => {
                                let signed_in =
                                    val.get("signedIn").and_then(Value::as_bool).unwrap_or(false);
                                let has_ct = val
                                    .get("hasClientToken")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let is_anon = val
                                    .get("isAnonymous")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);

                                if signed_in && !is_anon {
                                    if !has_ct && auth_seen_without_ct < 2 {
                                        auth_seen_without_ct += 1;
                                        continue;
                                    }
                                    if mgr.spw_login_gen.load(Ordering::SeqCst) == gen
                                        && mgr.spw_logging_in.swap(false, Ordering::SeqCst)
                                    {
                                        tracing::info!("spw login completed cleanly on open.spotify.com");
                                        *mgr.spw_last_used.lock().unwrap() = Some(Instant::now());
                                        let _ = win.hide();
                                        if let Some(main) = app_poll.get_webview_window("main") {
                                            let _ = main.set_focus();
                                        }
                                        let _ = app_poll.emit("spw-event", "login-done");
                                    }
                                    return;
                                } else if !is_anon
                                    && dc_is_fresh
                                    && !reloaded_once
                                    && entered.elapsed() >= Duration::from_secs(10)
                                {
                                    reloaded_once = true;
                                    tracing::info!("spw login reloading open.spotify.com to finalize session");
                                    mgr.spw_ready.reset();
                                    let _ = win.eval("location.reload()");
                                }
                            }
                            Err(e) => {
                                tracing::debug!("spw login probe pending: {e}");
                            }
                        }
                    }

                    if mgr.spw_login_gen.load(Ordering::SeqCst) == gen
                        && mgr.spw_logging_in.swap(false, Ordering::SeqCst)
                    {
                        if let Some(win) = app_poll.get_webview_window("spw") {
                            let _ = win.hide();
                        }
                        let _ = app_poll.emit("spw-event", "login-timeout");
                    }
                });

                return Ok(json!(true));
            }
            "show" => {
                let w = self.ensure_spw(app)?;
                let _ = w.show();
                let _ = w.set_focus();
                return Ok(json!(true));
            }
            "hide" => {
                self.spw_login_gen.fetch_add(1, Ordering::SeqCst);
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
                if self.spw_sp_dc_cookie(&w).is_none() {
                    return Ok(json!({ "signedIn": false, "noCookie": true }));
                }
                if self.spw_logging_in.load(Ordering::SeqCst) {
                    return Ok(json!({ "signedIn": false, "loggingIn": true }));
                }
                self.wait_spw_open_ready(&w).await?;
                self.broker
                    .eval_async(
                        &w,
                        "window.__sxw ? (async () => { await window.__sxw.waitAuth(10000); return window.__sxw.status(); })() : { signedIn: false }",
                        Duration::from_secs(15),
                    )
                    .await
            }
            "hashes" => {
                if self.spw_logging_in.load(Ordering::SeqCst) {
                    return Err(CoreError::upstream("Spotify sign-in in progress"));
                }
                self.wait_spw_open_ready(&w).await?;
                self.broker
                    .eval_async(&w, "window.__sxw.listHashes()", Duration::from_secs(20))
                    .await
            }
            "webApi" => {
                if self.spw_logging_in.load(Ordering::SeqCst) {
                    return Err(CoreError::upstream("Spotify sign-in in progress"));
                }
                self.wait_spw_open_ready(&w).await?;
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
                self.wait_spw_open_ready(&w).await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::webview::Cookie;

    #[test]
    fn test_is_open_spotify_url() {
        assert!(is_open_spotify_url("https://open.spotify.com/"));
        assert!(is_open_spotify_url("https://open.spotify.com/collection/tracks"));
        assert!(is_open_spotify_url("https://OPEN.SPOTIFY.COM/search"));
        assert!(!is_open_spotify_url("http://open.spotify.com/"));
        assert!(!is_open_spotify_url("https://accounts.spotify.com/en/login"));
        assert!(!is_open_spotify_url("https://open.spotify.com.evil.com/"));
        assert!(!is_open_spotify_url("not-a-url"));
    }

    #[test]
    fn test_is_spotify_post_login_landing() {
        assert!(is_spotify_post_login_landing("https://accounts.spotify.com/en/status"));
        assert!(is_spotify_post_login_landing("https://accounts.spotify.com/status"));
        assert!(is_spotify_post_login_landing("https://accounts.spotify.com/es-419/status/"));
        assert!(is_spotify_post_login_landing("https://www.spotify.com/us/"));
        assert!(is_spotify_post_login_landing("https://www.spotify.com/"));
        assert!(!is_spotify_post_login_landing("https://accounts.spotify.com/en/login"));
        assert!(!is_spotify_post_login_landing("https://accounts.spotify.com/authorize"));
        assert!(!is_spotify_post_login_landing("https://open.spotify.com/"));
    }

    #[test]
    fn test_is_allowed_spw_popup_url() {
        assert!(is_allowed_spw_popup_url(&tauri::Url::parse("about:blank").unwrap()));
        assert!(is_allowed_spw_popup_url(&tauri::Url::parse("https://accounts.google.com/o/oauth2/v2/auth").unwrap()));
        assert!(is_allowed_spw_popup_url(&tauri::Url::parse("https://appleid.apple.com/auth/authorize").unwrap()));
        assert!(is_allowed_spw_popup_url(&tauri::Url::parse("https://www.facebook.com/v12.0/dialog/oauth").unwrap()));
        assert!(is_allowed_spw_popup_url(&tauri::Url::parse("https://accounts.spotify.com/en/login").unwrap()));
        assert!(is_allowed_spw_popup_url(&tauri::Url::parse("https://login.microsoftonline.com/common/oauth2/v2.0/authorize").unwrap()));
        assert!(!is_allowed_spw_popup_url(&tauri::Url::parse("http://accounts.google.com/").unwrap()));
        assert!(!is_allowed_spw_popup_url(&tauri::Url::parse("https://evil-google.com/").unwrap()));
        assert!(!is_allowed_spw_popup_url(&tauri::Url::parse("https://example.com/").unwrap()));
    }

    #[test]
    fn test_extract_sp_dc_cookie() {
        let other = Cookie::build(("sp_t", "abc")).domain(".spotify.com").build();
        let empty = Cookie::build(("sp_dc", "   ")).domain(".spotify.com").build();
        let foreign = Cookie::build(("sp_dc", "bad")).domain(".example.com").build();
        let valid = Cookie::build(("sp_dc", "AQB123xyz")).domain(".spotify.com").build();
        let valid_nodomain = Cookie::build(("sp_dc", "AQB_NODOM")).build();

        assert_eq!(extract_sp_dc_cookie(&[other.clone(), empty.clone(), foreign.clone()]), None);
        assert_eq!(
            extract_sp_dc_cookie(&[other, empty, foreign, valid]),
            Some("AQB123xyz".to_string())
        );
        assert_eq!(
            extract_sp_dc_cookie(&[valid_nodomain]),
            Some("AQB_NODOM".to_string())
        );
    }
}
