use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use soranix_core::audio_math::EqSettings;
use soranix_core::config::{GpuConfig, TrayConfig};
use soranix_core::http_server::MAIN_ORIGIN;
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition, PhysicalSize,
    WebviewUrl, WebviewWindowBuilder,
};

const EVAL_RPC_JS: &str = include_str!("../../frontend/injected/eval-rpc.js");
const EQ_FRAME_JS: &str = include_str!("../../frontend/injected/eq-frame.js");

#[derive(Debug, Clone, Deserialize)]
pub struct ShapeRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlayerRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default)]
    #[allow(dead_code)]
    pub dragging: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayMetric {
    pub id: usize,
    pub primary: bool,
    pub scale_factor: f64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub fx: f64,
    pub fy: f64,
    pub fw: f64,
    pub fh: f64,
}

pub struct SpanInfo {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub displays: Vec<DisplayMetric>,
}

pub struct AppRuntimeState {
    pub normal_on_top: AtomicBool,
    pub visualizer_fullscreen: AtomicBool,
    pub page_over: AtomicBool,
    pub polled_over: AtomicBool,
    pub cursor_poll_works: AtomicBool,
    pub app_quitting: AtomicBool,
    pub shape_rects: Mutex<Vec<ShapeRect>>,
    pub capture_target: Mutex<String>,
    pub start_link: Mutex<String>,
    pub tray_cfg: Mutex<TrayConfig>,
    pub gpu_cfg: Mutex<GpuConfig>,
    pub gpu_off_now: bool,
    pub eq_settings: Mutex<EqSettings>,
    pub audio_out: Mutex<String>,
    pub osd_seq: Mutex<u64>,
}

impl AppRuntimeState {
    pub fn new(
        start_link: String,
        tray_cfg: TrayConfig,
        gpu_cfg: GpuConfig,
        gpu_off_now: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            normal_on_top: AtomicBool::new(false),
            visualizer_fullscreen: AtomicBool::new(false),
            page_over: AtomicBool::new(true),
            polled_over: AtomicBool::new(false),
            cursor_poll_works: AtomicBool::new(false),
            app_quitting: AtomicBool::new(false),
            shape_rects: Mutex::new(Vec::new()),
            capture_target: Mutex::new("page".to_string()),
            start_link: Mutex::new(start_link),
            tray_cfg: Mutex::new(tray_cfg),
            gpu_cfg: Mutex::new(gpu_cfg),
            gpu_off_now,
            eq_settings: Mutex::new(EqSettings::default()),
            audio_out: Mutex::new(String::new()),
            osd_seq: Mutex::new(0),
        })
    }
}

pub fn create_main_window(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window("main").is_some() {
        return Ok(());
    }
    let sp = compute_span(app);
    let url = tauri::Url::parse(&format!("{MAIN_ORIGIN}/")).expect("valid main origin");
    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("Soranix")
        .position(sp.left as f64, sp.top as f64)
        .inner_size(sp.width.max(800) as f64, sp.height.max(600) as f64)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .skip_taskbar(cfg!(windows))
        .visible(false)
        .initialization_script(EVAL_RPC_JS)
        .initialization_script(EQ_FRAME_JS)
        .on_page_load(|_win, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                tracing::info!("Main window loaded {}", payload.url());
            }
        });
    builder.build()?;
    Ok(())
}

pub fn compute_span(app: &AppHandle) -> SpanInfo {
    let monitors = app.available_monitors().unwrap_or_default();
    let primary = app.primary_monitor().ok().flatten();
    if monitors.is_empty() {
        return SpanInfo {
            left: 0,
            top: 0,
            width: 1280,
            height: 800,
            displays: vec![DisplayMetric {
                id: 0,
                primary: true,
                scale_factor: 1.0,
                x: 0.0,
                y: 0.0,
                w: 1280.0,
                h: 800.0,
                fx: 0.0,
                fy: 0.0,
                fw: 1280.0,
                fh: 800.0,
            }],
        };
    }

    let mut left = i32::MAX;
    let mut top = i32::MAX;
    let mut right = i32::MIN;
    let mut bottom = i32::MIN;

    let active_monitors: Vec<_> = if cfg!(target_os = "macos") && monitors.len() > 1 {
        if let Some(p) = primary.as_ref() {
            vec![p.clone()]
        } else {
            vec![monitors[0].clone()]
        }
    } else {
        monitors.clone()
    };

    for m in &active_monitors {
        let pos = m.position();
        let size = m.size();
        left = left.min(pos.x);
        top = top.min(pos.y);
        right = right.max(pos.x + size.width as i32);
        bottom = bottom.max(pos.y + size.height as i32);
    }

    let primary_pos = primary.as_ref().map(|p| *p.position());
    let primary_size = primary.as_ref().map(|p| *p.size());
    let mut displays = Vec::with_capacity(active_monitors.len());

    for (idx, m) in active_monitors.iter().enumerate() {
        let sf = m.scale_factor().max(1.0);
        let pos = m.position();
        let size = m.size();
        let wa = m.work_area();
        let is_primary = primary_pos.is_some_and(|pp| pp.x == pos.x && pp.y == pos.y)
            && primary_size.is_some_and(|ps| ps.width == size.width && ps.height == size.height);
        displays.push(DisplayMetric {
            id: idx,
            primary: is_primary || (idx == 0 && primary.is_none()),
            scale_factor: sf,
            x: (wa.position.x - left) as f64 / sf,
            y: (wa.position.y - top) as f64 / sf,
            w: wa.size.width as f64 / sf,
            h: wa.size.height as f64 / sf,
            fx: (pos.x - left) as f64 / sf,
            fy: (pos.y - top) as f64 / sf,
            fw: size.width as f64 / sf,
            fh: size.height as f64 / sf,
        });
    }

    SpanInfo {
        left,
        top,
        width: (right - left).max(1) as u32,
        height: (bottom - top).max(1) as u32,
        displays,
    }
}

pub fn get_displays(app: &AppHandle) -> Vec<DisplayMetric> {
    compute_span(app).displays
}

pub fn fit_main_window(app: &AppHandle) {
    let sp = compute_span(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_position(PhysicalPosition::new(sp.left, sp.top));
        let _ = w.set_size(PhysicalSize::new(sp.width, sp.height));
    }
    let _ = app.emit("displays", &sp.displays);
}

pub fn ensure_host_window(app: &AppHandle) {
    if !cfg!(windows) || app.get_webview_window("host").is_some() {
        return;
    }
    let html = "<!doctype html><html><body style='margin:0;background:transparent;'></body></html>";
    if let Ok(url) = tauri::Url::parse(&format!("data:text/html,{}", urlencoding::encode(html))) {
        let _ = WebviewWindowBuilder::new(app, "host", WebviewUrl::External(url))
            .title("Soranix")
            .inner_size(275.0, 232.0)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .maximizable(false)
            .visible(false)
            .build();
    }
}

pub fn show_player(app: &AppHandle) {
    #[cfg(windows)]
    if let Some(host) = app.get_webview_window("host") {
        let _ = host.unminimize();
        let _ = host.show();
    }
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
        let _ = main.emit("layer-shown", true);
    }
}

pub fn hide_to_tray(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
        let _ = main.emit("layer-shown", false);
    }
    #[cfg(windows)]
    if let Some(host) = app.get_webview_window("host") {
        let _ = host.hide();
    }
}

pub fn minimize_player(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.emit("fullscreen-exit", ());
        if cfg!(windows) {
            let _ = main.hide();
        } else {
            let _ = main.minimize();
        }
        let _ = main.emit("layer-shown", false);
    }
    #[cfg(windows)]
    if let Some(host) = app.get_webview_window("host") {
        let _ = host.minimize();
    }
}

pub fn close_player(app: &AppHandle, rt: &AppRuntimeState) {
    let close_tray = rt.tray_cfg.lock().unwrap().close_tray;
    if close_tray && app.tray_by_id("soranix-tray").is_some() {
        hide_to_tray(app);
    } else {
        rt.app_quitting.store(true, Ordering::SeqCst);
        app.exit(0);
    }
}

pub fn set_on_top(app: &AppHandle, rt: &AppRuntimeState, on: bool) {
    rt.normal_on_top.store(on, Ordering::SeqCst);
    if !rt.visualizer_fullscreen.load(Ordering::SeqCst) {
        if let Some(main) = app.get_webview_window("main") {
            let _ = main.set_always_on_top(on);
        }
    }
}

pub fn apply_hover(app: &AppHandle, rt: &AppRuntimeState) {
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    let visible = main.is_visible().unwrap_or(false);
    let fs = rt.visualizer_fullscreen.load(Ordering::SeqCst);
    let over =
        rt.polled_over.load(Ordering::SeqCst) || (!fs && rt.page_over.load(Ordering::SeqCst));
    let can_click_through = rt.cursor_poll_works.load(Ordering::SeqCst);
    let ignore = can_click_through && (!visible || !over);
    let _ = main.set_ignore_cursor_events(ignore);
}

pub fn set_ui_hover(app: &AppHandle, rt: &AppRuntimeState, over: bool) {
    rt.page_over.store(over, Ordering::SeqCst);
    apply_hover(app, rt);
}

pub fn set_layer_shape(
    app: &AppHandle,
    rt: &AppRuntimeState,
    rects: Vec<ShapeRect>,
    fullscreen: bool,
) {
    *rt.shape_rects.lock().unwrap() = rects;
    let was_fs = rt.visualizer_fullscreen.swap(fullscreen, Ordering::SeqCst);
    if was_fs != fullscreen {
        if let Some(main) = app.get_webview_window("main") {
            let top = if fullscreen {
                true
            } else {
                rt.normal_on_top.load(Ordering::SeqCst)
            };
            let _ = main.set_always_on_top(top);
        }
    }
    apply_hover(app, rt);
}

pub fn update_player_rect(app: &AppHandle, rect: Option<PlayerRect>) {
    if !cfg!(windows) {
        return;
    }
    let Some(r) = rect else { return };
    ensure_host_window(app);
    if let (Some(main), Some(host)) = (
        app.get_webview_window("main"),
        app.get_webview_window("host"),
    ) {
        if let Ok(pos) = main.outer_position() {
            let sf = main.scale_factor().unwrap_or(1.0);
            let x = pos.x + (r.x * sf).round() as i32;
            let y = pos.y + (r.y * sf).round() as i32;
            let _ = host.set_position(PhysicalPosition::new(x, y));
            let _ = host.set_size(LogicalSize::new(r.w.max(1.0), r.h.max(1.0)));
        }
    }
}

pub fn update_taskbar_song(app: &AppHandle, song: Option<Value>) {
    let target = if cfg!(windows) {
        ensure_host_window(app);
        app.get_webview_window("host")
    } else {
        app.get_webview_window("main")
    };
    let Some(win) = target else {
        return;
    };
    let Some(s) = song else {
        let _ = win.set_title("Soranix");
        let _ = win.set_progress_bar(ProgressBarState {
            status: Some(ProgressBarStatus::None),
            progress: None,
        });
        return;
    };
    let title: String = s
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Soranix")
        .chars()
        .take(200)
        .collect();
    let _ = win.set_title(if title.is_empty() { "Soranix" } else { &title });

    let dur = s.get("dur").and_then(Value::as_f64).unwrap_or(0.0);
    let pos = s.get("pos").and_then(Value::as_f64).unwrap_or(0.0);
    let paused = s.get("paused").and_then(Value::as_bool).unwrap_or(false);
    if dur > 0.0 {
        let pct = ((pos / dur) * 100.0).clamp(0.0, 100.0).round() as u64;
        let _ = win.set_progress_bar(ProgressBarState {
            status: Some(if paused {
                ProgressBarStatus::Paused
            } else {
                ProgressBarStatus::Normal
            }),
            progress: Some(pct),
        });
    } else {
        let _ = win.set_progress_bar(ProgressBarState {
            status: Some(ProgressBarStatus::None),
            progress: None,
        });
    }
}

pub fn show_song_popup(app: &AppHandle, rt: &AppRuntimeState, song: Option<Value>) {
    if rt.visualizer_fullscreen.load(Ordering::SeqCst) {
        return;
    }
    let Some(s) = song else { return };
    let title = s.get("title").and_then(Value::as_str).unwrap_or("").trim();
    if title.is_empty() {
        return;
    }
    let artist = s.get("artist").and_then(Value::as_str).unwrap_or("").trim();
    let bg = sanitize_hex(s.get("bg").and_then(Value::as_str), "#000000");
    let fg = sanitize_hex(s.get("fg").and_then(Value::as_str), "#00e000");
    let hi = sanitize_hex(s.get("hi").and_then(Value::as_str), "#ffffff");
    let img = s
        .get("img")
        .and_then(Value::as_str)
        .filter(|u| u.starts_with("https://") || u.starts_with(&format!("{MAIN_ORIGIN}/")))
        .unwrap_or("");

    let img_tag = if img.is_empty() {
        String::new()
    } else {
        format!(
            "<img src=\"{}\" style=\"width:56px;height:56px;object-fit:cover;border-radius:3px;flex:none;\">",
            escape_html(img)
        )
    };
    let html = format!(
        "<!doctype html><html><head><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src https: {MAIN_ORIGIN}; style-src 'unsafe-inline';\"></head>\
         <body style=\"margin:0;padding:8px 10px;background:{bg};color:{fg};font-family:sans-serif;display:flex;align-items:center;gap:10px;border:1px solid {fg};border-radius:4px;box-sizing:border-box;width:340px;height:76px;overflow:hidden;\">\
         {img_tag}<div style=\"min-width:0;flex:1;\">\
         <div style=\"color:{hi};font-size:13px;font-weight:700;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;\">{}</div>\
         <div style=\"font-size:11px;opacity:0.9;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;margin-top:3px;\">{}</div>\
         </div></body></html>",
        escape_html(title),
        escape_html(artist),
    );

    let (x, y) = if let Ok(Some(m)) = app.primary_monitor() {
        let sf = m.scale_factor().max(1.0);
        let wa = m.work_area();
        (
            (wa.position.x as f64 + wa.size.width as f64) / sf - 356.0,
            (wa.position.y as f64 + wa.size.height as f64) / sf - 92.0,
        )
    } else {
        (40.0, 40.0)
    };

    let data_url = format!("data:text/html,{}", urlencoding::encode(&html));
    let Ok(parsed_url) = tauri::Url::parse(&data_url) else {
        return;
    };

    if let Some(osd) = app.get_webview_window("osd") {
        let _ = osd.set_position(LogicalPosition::new(x, y));
        let _ = osd.navigate(parsed_url);
        let _ = osd.show();
    } else if let Ok(osd) = WebviewWindowBuilder::new(app, "osd", WebviewUrl::External(parsed_url))
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .focused(false)
        .shadow(false)
        .inner_size(340.0, 76.0)
        .position(x, y)
        .build()
    {
        let _ = osd.set_ignore_cursor_events(true);
    }

    {
        let mut g = rt.osd_seq.lock().unwrap();
        *g += 1;
    }
    let app_h = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        if let Some(osd) = app_h.get_webview_window("osd") {
            let _ = osd.hide();
        }
    });
}

pub fn open_spotify_login(app: &AppHandle, raw_url: &str) {
    if !raw_url.starts_with("https://accounts.spotify.com/") {
        return;
    }
    let Ok(url) = tauri::Url::parse(raw_url) else {
        return;
    };
    if let Some(existing) = app.get_webview_window("login") {
        let _ = existing.navigate(url);
        let _ = existing.show();
        let _ = existing.set_focus();
        return;
    }

    let app_nav = app.clone();
    let app_load = app.clone();
    let Ok(win) = WebviewWindowBuilder::new(app, "login", WebviewUrl::External(url))
        .title("Soranix - Log in to Spotify")
        .inner_size(500.0, 720.0)
        .center()
        .on_navigation(move |target| {
            let s = target.as_str();
            if s.starts_with(MAIN_ORIGIN) {
                if let Some(main) = app_nav.get_webview_window("main") {
                    let _ = main.navigate(target.clone());
                }
                if let Some(login) = app_nav.get_webview_window("login") {
                    let _ = login.close();
                }
                return false;
            }
            true
        })
        .on_page_load(move |w, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                let host = payload.url().host_str().unwrap_or("");
                if !host.is_empty() {
                    let _ = w.set_title(&format!("Soranix - Log in to Spotify ({host})"));
                }
                let _ = w.eval(
                    "(() => {
                        const t = (document.body && document.body.innerText || '').trim();
                        if (t.length <= 300) {
                            if (/redirect[_ ]uri/i.test(t)) window.__TAURI_INTERNALS__?.invoke('app_cmd', { cmd: 'login-problem:redirect' });
                            else if (/INVALID_CLIENT/i.test(t)) window.__TAURI_INTERNALS__?.invoke('app_cmd', { cmd: 'login-problem:client' });
                        }
                    })();",
                );
                let _ = &app_load;
            }
        })
        .build()
    else {
        return;
    };
    let _ = win.show();
}

pub fn handle_login_problem(app: &AppHandle, kind: &str) {
    if let Some(login) = app.get_webview_window("login") {
        let _ = login.close();
    }
    let _ = app.emit("login-problem", json!(kind));
}

pub fn start_cursor_hover_poller(app: AppHandle, rt: Arc<AppRuntimeState>) {
    // Keep the fast hit test for moving pointers. Position and scale require
    // UI-thread calls, so reuse them briefly for a stationary pointer.
    let mut last_cursor = None;
    let mut last_geometry: Option<(PhysicalPosition<i32>, f64, std::time::Instant)> = None;
    let mut delay = 40;
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(delay));
        if rt.app_quitting.load(Ordering::SeqCst) {
            break;
        }
        let Some(main) = app.get_webview_window("main") else {
            continue;
        };
        if !main.is_visible().unwrap_or(false) {
            delay = 250;
            last_geometry = None;
            continue;
        }
        delay = 40;
        let Ok(cursor) = main.cursor_position() else {
            rt.cursor_poll_works.store(false, Ordering::SeqCst);
            continue;
        };
        if last_cursor != Some(cursor)
            || last_geometry.is_none_or(|(_, _, at)| at.elapsed() >= Duration::from_millis(250))
        {
            let (Ok(pos), Ok(sf)) = (main.outer_position(), main.scale_factor()) else {
                rt.cursor_poll_works.store(false, Ordering::SeqCst);
                continue;
            };
            last_cursor = Some(cursor);
            last_geometry = Some((pos, sf.max(1.0), std::time::Instant::now()));
        }
        let Some((pos, sf, _)) = last_geometry else { continue };
        rt.cursor_poll_works.store(true, Ordering::SeqCst);
        let lx = (cursor.x - pos.x as f64) / sf;
        let ly = (cursor.y - pos.y as f64) / sf;
        let hit = {
            let rects = rt.shape_rects.lock().unwrap();
            if rects.is_empty() {
                continue;
            }
            rects.iter().any(|r| {
                lx >= r.x && lx <= r.x + r.width && ly >= r.y && ly <= r.y + r.height
            })
        };
        let prev = rt.polled_over.swap(hit, Ordering::SeqCst);
        if prev != hit {
            apply_hover(&app, &rt);
        }
    });
}

fn sanitize_hex(val: Option<&str>, fallback: &str) -> String {
    let Some(s) = val else {
        return fallback.to_string();
    };
    let valid = s.len() == 7
        && s.starts_with('#')
        && s[1..].bytes().all(|b| b.is_ascii_hexdigit());
    if valid {
        s.to_string()
    } else {
        fallback.to_string()
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
