use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use base64::Engine;
use serde_json::{json, Value};
use soranix_core::api_server::{ChannelPageAsker, LocalApiManager};
use soranix_core::audio_math::EqSettings;
use soranix_core::config::{
    gpu_state_response, load_tray_config, save_gpu_config, save_tray_config, LanguageManager,
    TrayState,
};
use soranix_core::discord_rpc::DiscordRpcClient;
use soranix_core::downloads::{DownloadManager, DownloadStartRequest};
use soranix_core::http_server::RunningHttpServer;
use soranix_core::lastfm::LastFmClient;
use soranix_core::link_watch::{resolve_short_link, LinkWatcher};
use soranix_core::local_music::{handle_lf_call, LocalMusicManager};
use soranix_core::lyrics::{
    limusic_lyrics as fetch_limusic_lyrics, lrclib_publish as publish_lrclib_lyrics,
    netease_lyrics as fetch_netease_lyrics,
};
use soranix_core::navidrome::NavidromeClient;
use soranix_core::pandora::PandoraClient;
use soranix_core::plex::PlexClient;
use soranix_core::radio::RadioClient;
use soranix_core::skins_presets::{
    presets_add, presets_list, presets_read, presets_remove, skins_add, skins_builtin, skins_list,
    skins_read, skins_remove, startup_sound_clear, startup_sound_get,
    startup_sound_save_from_path,
};
use soranix_core::soundcloud::SoundCloudClient;
use soranix_core::spotify_embed::fetch_spotify_embed;
use soranix_core::storage::AppPaths;
use soranix_core::tunein::TuneInClient;
use soranix_core::updater::UpdaterManager;
use soranix_core::yt_comments::YtCommentsClient;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_shell::ShellExt;

use crate::audio::{push_eq_mix, AudioControlState};
use crate::platform::{apply_downloaded_update, set_autostart, set_spotify_links};
use crate::shortcuts::set_global_keys;
use crate::tray::refresh_tray_menu;
use crate::webviews::{
    apply_audio_out, apply_eq, query_audio_stats, WebviewEvalBroker, WebviewManager,
};
use crate::windowing::{
    close_player, get_displays as compute_displays, handle_login_problem, minimize_player,
    open_spotify_login, set_layer_shape, set_on_top as apply_on_top, set_ui_hover, show_player,
    show_song_popup, update_player_rect, update_taskbar_song, AppRuntimeState, DisplayMetric,
    PlayerRect, ShapeRect,
};

pub struct AppState {
    pub paths: AppPaths,
    pub version: String,
    pub client: reqwest::Client,
    pub runtime: Arc<AppRuntimeState>,
    pub audio: Arc<AudioControlState>,
    pub lang: Arc<LanguageManager>,
    pub local_music: Arc<LocalMusicManager>,
    pub api_asker: Arc<ChannelPageAsker>,
    pub local_api: Arc<LocalApiManager>,
    pub navidrome: Arc<NavidromeClient>,
    pub plex: Arc<PlexClient>,
    pub radio: Arc<RadioClient>,
    pub pandora: Arc<PandoraClient>,
    pub tunein: Arc<TuneInClient>,
    pub soundcloud: Arc<SoundCloudClient>,
    pub downloads: Arc<DownloadManager>,
    pub updater: Arc<UpdaterManager>,
    pub discord: Arc<DiscordRpcClient>,
    pub lastfm: Arc<LastFmClient>,
    pub yt_comments: Arc<YtCommentsClient>,
    pub link_watcher: Arc<LinkWatcher>,
    pub eval_broker: Arc<WebviewEvalBroker>,
    pub webviews: Arc<WebviewManager>,
    pub http_server: std::sync::Mutex<Option<RunningHttpServer>>,
}

fn file_path_to_pathbuf(fp: FilePath) -> Option<PathBuf> {
    fp.into_path().ok()
}

#[tauri::command]
pub fn app_cmd(app: AppHandle, state: State<'_, AppState>, cmd: String) {
    if let Some(kind) = cmd.strip_prefix("login-problem:") {
        handle_login_problem(&app, kind);
        return;
    }
    match cmd.as_str() {
        "minimize" => minimize_player(&app),
        "close" => close_player(&app, &state.runtime),
        "quit" => {
            state.runtime.app_quitting.store(true, Ordering::SeqCst);
            state.downloads.shutdown_all();
            state.local_music.stop_watchers();
            state.local_api.stop_server();
            if let Some(mut srv) = state.http_server.lock().unwrap().take() {
                srv.shutdown();
            }
            app.exit(0);
        }
        _ => {}
    }
}

#[tauri::command]
pub fn get_displays(app: AppHandle) -> Vec<DisplayMetric> {
    compute_displays(&app)
}

#[tauri::command]
pub fn set_language(
    app: AppHandle,
    state: State<'_, AppState>,
    language: String,
) -> Result<String, String> {
    let resolved = state
        .lang
        .set_language(&language)
        .map_err(|e| e.to_string())?;
    refresh_tray_menu(&app, &state.lang);
    Ok(resolved)
}

#[tauri::command]
pub fn player_rect(app: AppHandle, rect: Option<PlayerRect>) {
    update_player_rect(&app, rect);
}

#[tauri::command]
pub fn layer_shape(
    app: AppHandle,
    state: State<'_, AppState>,
    rects: Vec<ShapeRect>,
    fullscreen: bool,
) {
    set_layer_shape(&app, &state.runtime, rects, fullscreen);
}

#[tauri::command]
pub fn ui_hover(app: AppHandle, state: State<'_, AppState>, over: bool) {
    set_ui_hover(&app, &state.runtime, over);
}

#[tauri::command]
pub fn open_login(app: AppHandle, url: String) {
    open_spotify_login(&app, &url);
}

#[tauri::command]
pub fn set_balance(app: AppHandle, state: State<'_, AppState>, value: f64) {
    state.audio.set_balance(value);
    let (l, r) = state.audio.current_mix();
    push_eq_mix(&app, l, r, 0.02);
}

#[tauri::command]
pub fn set_duck(state: State<'_, AppState>, value: f64) {
    state.audio.set_duck(value);
}

#[tauri::command]
pub fn set_on_top(app: AppHandle, state: State<'_, AppState>, on: bool) {
    apply_on_top(&app, &state.runtime, on);
}

#[tauri::command]
pub fn taskbar_song(app: AppHandle, song: Option<Value>) {
    update_taskbar_song(&app, song);
}

#[tauri::command]
pub fn song_popup(app: AppHandle, state: State<'_, AppState>, song: Option<Value>) {
    show_song_popup(&app, &state.runtime, song);
}

#[tauri::command]
pub fn audio_out(app: AppHandle, state: State<'_, AppState>, name: String) -> bool {
    let clean: String = name.chars().take(300).collect();
    *state.runtime.audio_out.lock().unwrap() = clean.clone();
    apply_audio_out(&app, &clean);
    true
}

#[tauri::command]
pub async fn startup_sound(
    app: AppHandle,
    state: State<'_, AppState>,
    r#fn: String,
) -> Result<Value, String> {
    match r#fn.as_str() {
        "pick" => {
            let paths = state.paths.clone();
            let picked = app
                .dialog()
                .file()
                .add_filter(
                    "Audio",
                    &["mp3", "wav", "ogg", "oga", "opus", "m4a", "aac", "flac"],
                )
                .blocking_pick_file();
            let Some(fp) = picked.and_then(file_path_to_pathbuf) else {
                return Ok(Value::Null);
            };
            let meta = startup_sound_save_from_path(&paths, &fp).map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(meta).unwrap_or(Value::Null))
        }
        "clear" => Ok(json!(startup_sound_clear(&state.paths))),
        "get" => {
            let Some(d) = startup_sound_get(&state.paths) else {
                return Ok(Value::Null);
            };
            Ok(json!({
                "name": d.name,
                "mime": d.mime,
                "dataBase64": base64::engine::general_purpose::STANDARD.encode(d.data),
            }))
        }
        _ => Err("unknown startup-sound call".to_string()),
    }
}

#[tauri::command]
pub fn set_eq(app: AppHandle, state: State<'_, AppState>, settings: Option<EqSettings>) -> bool {
    let eq = settings.unwrap_or_default().clamped();
    *state.runtime.eq_settings.lock().unwrap() = eq.clone();
    apply_eq(&app, &eq);
    true
}

#[tauri::command]
pub async fn audio_stats(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
    Ok(query_audio_stats(&app, &state.eval_broker).await)
}

#[tauri::command]
pub fn capture_target(state: State<'_, AppState>, which: String) -> bool {
    *state.runtime.capture_target.lock().unwrap() = if which == "ytm" {
        "ytm".to_string()
    } else {
        "page".to_string()
    };
    true
}

#[tauri::command]
pub async fn ytm_call(
    app: AppHandle,
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    state
        .webviews
        .ytm_call(&app, &r#fn, args.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn sc_call(
    app: AppHandle,
    state: State<'_, AppState>,
    r#fn: String,
    _args: Option<Vec<Value>>,
) -> Result<Value, String> {
    match r#fn.as_str() {
        "stop" => {
            if let Some(w) = app.get_webview_window("scw") {
                let _ = w.destroy();
            }
            state.webviews.sc_signing_in.store(false, Ordering::SeqCst);
            Ok(json!(true))
        }
        "logout" => {
            if let Some(w) = app.get_webview_window("scw") {
                let _ = w.clear_all_browsing_data();
            }
            state.soundcloud.clear_session();
            Ok(json!(true))
        }
        "signin" => {
            let w = state
                .webviews
                .ensure_scw(&app)
                .map_err(|e| e.to_string())?;
            state.webviews.sc_signing_in.store(true, Ordering::SeqCst);
            let _ = w.navigate(tauri::Url::parse("https://soundcloud.com/signin").unwrap());
            let _ = w.show();
            let _ = w.set_focus();
            let app_poll = app.clone();
            let sc_poll = Arc::clone(&state.soundcloud);
            let wm_poll = Arc::clone(&state.webviews);
            tauri::async_runtime::spawn(async move {
                for _ in 0..180 {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    if !wm_poll.sc_signing_in.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Some(cookies) = wm_poll.sync_sc_cookies_from_webview(&app_poll) {
                        if cookies.oauth_token.is_some() {
                            wm_poll.sc_signing_in.store(false, Ordering::SeqCst);
                            sc_poll.set_cookies(cookies);
                            if let Some(win) = app_poll.get_webview_window("scw") {
                                let _ = win.hide();
                            }
                            match sc_poll.account().await {
                                Ok(Some(acct)) => {
                                    let _ = app_poll.emit(
                                        "ytm-event",
                                        json!({ "type": "sc-login", "account": acct }),
                                    );
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    let _ = app_poll.emit(
                                        "ytm-event",
                                        json!({ "type": "sc-login", "error": e.to_string() }),
                                    );
                                }
                            }
                            break;
                        }
                    }
                }
            });
            Ok(json!(true))
        }
        "warm" => {
            if state.soundcloud.signed_in() {
                let _ = state.webviews.ensure_scw(&app);
            }
            Ok(json!(true))
        }
        "show" => {
            let w = state
                .webviews
                .ensure_scw(&app)
                .map_err(|e| e.to_string())?;
            let _ = w.show();
            let _ = w.set_focus();
            Ok(json!(true))
        }
        "hide" => {
            if let Some(w) = app.get_webview_window("scw") {
                if let Some(c) = state.webviews.sync_sc_cookies_from_webview(&app) {
                    state.soundcloud.set_cookies(c);
                }
                let _ = w.hide();
            }
            Ok(json!(true))
        }
        "verify" => {
            let w = state
                .webviews
                .ensure_scw(&app)
                .map_err(|e| e.to_string())?;
            let _ = w.navigate(tauri::Url::parse("https://soundcloud.com/").unwrap());
            let _ = w.show();
            let _ = w.set_focus();
            Ok(json!(true))
        }
        _ => Err("unknown SoundCloud call".to_string()),
    }
}

#[tauri::command]
pub async fn scapi_call(
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    state
        .soundcloud
        .dispatch(&r#fn, args.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ndapi_call(
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    state
        .navidrome
        .dispatch(&r#fn, args.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pxapi_call(
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    state
        .plex
        .dispatch(&r#fn, args.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn rbapi_call(
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    state
        .radio
        .dispatch(&r#fn, args.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pdapi_call(
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    state
        .pandora
        .dispatch(&r#fn, args.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn tiapi_call(
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    state
        .tunein
        .dispatch(&r#fn, args.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn spw_call(
    app: AppHandle,
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    state
        .webviews
        .spw_call(&app, &r#fn, args.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn spotify_embed(state: State<'_, AppState>, id: String) -> Result<Value, String> {
    Ok(fetch_spotify_embed(&state.client, "https://open.spotify.com", &id).await)
}

#[tauri::command]
pub async fn discord_rpc(
    state: State<'_, AppState>,
    app_id: String,
    activity: Option<Value>,
) -> Result<String, String> {
    Ok(state.discord.set_activity(&app_id, activity).await)
}

#[tauri::command]
pub async fn lastfm_call(
    state: State<'_, AppState>,
    r#fn: String,
    args: Option<Value>,
) -> Result<Value, String> {
    Ok(state
        .lastfm
        .handle(&r#fn, &args.unwrap_or_else(|| json!({})))
        .await)
}

#[tauri::command]
pub fn gpu_call(app: AppHandle, state: State<'_, AppState>, r#fn: String, arg: Option<Value>) -> Value {
    let mut cfg = state.runtime.gpu_cfg.lock().unwrap();
    match r#fn.as_str() {
        "set" => {
            let mode = arg.as_ref().and_then(Value::as_str).unwrap_or("auto");
            if matches!(mode, "auto" | "on" | "off") {
                cfg.mode = mode.to_string();
                let _ = save_gpu_config(&state.paths.user_data, &cfg);
            }
            serde_json::to_value(gpu_state_response(&cfg, !state.runtime.gpu_off_now))
                .unwrap_or(Value::Null)
        }
        "crash" => {
            let reason = arg
                .as_ref()
                .and_then(|v| v.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("GPU crash");
            let code = arg
                .as_ref()
                .and_then(|v| v.get("code"))
                .and_then(Value::as_i64)
                .unwrap_or(1) as i32;
            if let Some(auto_reason) = soranix_core::config::record_gpu_crash(
                &state.paths.user_data,
                &mut cfg,
                state.runtime.gpu_off_now,
                reason,
                code,
            ) {
                let _ = app.emit("gpu-event", json!({ "type": "auto-off", "reason": auto_reason }));
            }
            serde_json::to_value(gpu_state_response(&cfg, !state.runtime.gpu_off_now))
                .unwrap_or(Value::Null)
        }
        "restart" => {
            app.restart();
        }
        _ => serde_json::to_value(gpu_state_response(&cfg, !state.runtime.gpu_off_now))
            .unwrap_or(Value::Null),
    }
}

#[tauri::command]
pub async fn limusic_lyrics(state: State<'_, AppState>, id: String) -> Result<Value, String> {
    Ok(fetch_limusic_lyrics(&state.client, "https://lyrics.limusic.app", &id).await)
}

#[tauri::command]
pub async fn yt_comments(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Value, String> {
    let cookies = state.webviews.ytm_cookie_header(&app);
    Ok(state
        .yt_comments
        .yt_comments(&id, cookies.as_deref())
        .await)
}

#[tauri::command]
pub async fn yt_comments_more(
    app: AppHandle,
    state: State<'_, AppState>,
    ctx: Value,
    token: String,
) -> Result<Value, String> {
    let cookies = state.webviews.ytm_cookie_header(&app);
    Ok(state
        .yt_comments
        .yt_comments_more(&ctx, &token, cookies.as_deref())
        .await)
}

#[tauri::command]
pub async fn yt_like_comment(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
    ctx: Value,
) -> Result<Value, String> {
    let cookies = state.webviews.ytm_cookie_header(&app);
    state
        .yt_comments
        .yt_like_comment(&action, &ctx, cookies.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn yt_post_comment(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    body: String,
    _ts: Option<f64>,
    ctx: Value,
) -> Result<Value, String> {
    let cookies = state.webviews.ytm_cookie_header(&app);
    state
        .yt_comments
        .yt_post_comment(&id, &body, &ctx, cookies.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn yt_subscribe(
    app: AppHandle,
    state: State<'_, AppState>,
    channel_id: String,
    on: bool,
    ctx: Value,
) -> Result<Value, String> {
    let cookies = state.webviews.ytm_cookie_header(&app);
    state
        .yt_comments
        .yt_subscribe(&channel_id, on, &ctx, cookies.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn netease_lyrics(
    state: State<'_, AppState>,
    r#fn: String,
    arg: String,
) -> Result<Value, String> {
    Ok(fetch_netease_lyrics(&state.client, "https://music.163.com", &r#fn, &arg).await)
}

#[tauri::command]
pub async fn lrclib_publish(
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Value, String> {
    publish_lrclib_lyrics(&state.client, "https://lrclib.net", &payload)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn global_keys(app: AppHandle, on: bool) -> Value {
    set_global_keys(&app, on)
}

#[tauri::command]
pub async fn local_api(state: State<'_, AppState>, r#fn: String) -> Result<Value, String> {
    let st = state
        .local_api
        .handle(&r#fn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(st).unwrap_or(Value::Null))
}

#[tauri::command]
pub fn api_answer(state: State<'_, AppState>, id: u64, answer: Value) {
    state.api_asker.answer(id, answer);
}

#[tauri::command]
pub fn tray_config(
    app: AppHandle,
    state: State<'_, AppState>,
    change: Option<Value>,
) -> Value {
    let mut cfg = state.runtime.tray_cfg.lock().unwrap();
    if let Some(ch) = change {
        if let Some(t) = ch.get("tray").and_then(Value::as_bool) {
            cfg.close_tray = t;
        }
        if let Some(s) = ch.get("startup").and_then(Value::as_bool) {
            cfg.startup = s;
            set_autostart(&app, &state.paths, s);
        }
        let _ = save_tray_config(&state.paths.user_data, &cfg);
    } else {
        *cfg = load_tray_config(&state.paths.user_data);
    }
    serde_json::to_value(TrayState {
        tray: cfg.close_tray,
        startup: cfg.startup,
        dev: cfg!(debug_assertions),
    })
    .unwrap_or(Value::Null)
}

#[tauri::command]
pub fn skins_call(
    app: AppHandle,
    state: State<'_, AppState>,
    r#fn: String,
    name: Option<String>,
    bytes_base64: Option<String>,
) -> Result<Value, String> {
    match r#fn.as_str() {
        "list" => Ok(json!(skins_list(&state.paths).map_err(|e| e.to_string())?)),
        "builtin" => Ok(json!(skins_builtin(&state.paths))),
        "read" => {
            let n = name.unwrap_or_default();
            let data = skins_read(&state.paths, &n).map_err(|e| e.to_string())?;
            Ok(json!(base64::engine::general_purpose::STANDARD.encode(data)))
        }
        "add" => {
            let n = name.unwrap_or_default();
            let b64 = bytes_base64.unwrap_or_default();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| e.to_string())?;
            let saved = skins_add(&state.paths, &n, &bytes).map_err(|e| e.to_string())?;
            Ok(json!(saved))
        }
        "remove" => {
            let n = name.unwrap_or_default();
            Ok(json!(skins_remove(&state.paths, &n).map_err(|e| e.to_string())?))
        }
        "folder" => {
            let _ = std::fs::create_dir_all(&state.paths.skins_dir);
            #[allow(deprecated)]
            let _ = app
                .shell()
                .open(state.paths.skins_dir.to_string_lossy().to_string(), None);
            Ok(json!(true))
        }
        _ => Err("unknown skins call".to_string()),
    }
}

#[tauri::command]
pub fn presets_call(
    app: AppHandle,
    state: State<'_, AppState>,
    r#fn: String,
    name: Option<String>,
    text: Option<String>,
) -> Result<Value, String> {
    match r#fn.as_str() {
        "list" => Ok(json!(presets_list(&state.paths).map_err(|e| e.to_string())?)),
        "read" => Ok(json!(
            presets_read(&state.paths, &name.unwrap_or_default()).map_err(|e| e.to_string())?
        )),
        "add" => Ok(json!(
            presets_add(
                &state.paths,
                &name.unwrap_or_default(),
                &text.unwrap_or_default()
            )
            .map_err(|e| e.to_string())?
        )),
        "remove" => Ok(json!(
            presets_remove(&state.paths, &name.unwrap_or_default()).map_err(|e| e.to_string())?
        )),
        "folder" => {
            let _ = std::fs::create_dir_all(&state.paths.presets_dir);
            #[allow(deprecated)]
            let _ = app
                .shell()
                .open(state.paths.presets_dir.to_string_lossy().to_string(), None);
            Ok(json!(true))
        }
        _ => Err("unknown presets call".to_string()),
    }
}

#[tauri::command]
pub async fn resolve_link(state: State<'_, AppState>, url: String) -> Result<String, String> {
    resolve_short_link(&state.client, &url)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn dl_call(
    app: AppHandle,
    state: State<'_, AppState>,
    r#fn: String,
    arg: Option<Value>,
) -> Result<Value, String> {
    match r#fn.as_str() {
        "status" => Ok(state.downloads.status()),
        "install" => {
            let force = arg.as_ref().and_then(Value::as_str).unwrap_or("");
            state
                .downloads
                .install(force)
                .await
                .map_err(|e| e.to_string())
        }
        "set" => {
            let patch = arg.unwrap_or_else(|| json!({}));
            let s = state
                .downloads
                .set_settings(&patch)
                .map_err(|e| e.to_string())?;
            Ok(serde_json::to_value(s).unwrap_or(Value::Null))
        }
        "pick-folder" => {
            let cur = state.downloads.settings().folder;
            let picked = app
                .dialog()
                .file()
                .set_directory(cur)
                .blocking_pick_folder();
            if let Some(p) = picked.and_then(file_path_to_pathbuf) {
                let s = state
                    .downloads
                    .set_folder(p.to_string_lossy().to_string())
                    .map_err(|e| e.to_string())?;
                return Ok(serde_json::to_value(s).unwrap_or(Value::Null));
            }
            Ok(serde_json::to_value(state.downloads.settings()).unwrap_or(Value::Null))
        }
        "open" => {
            let target = arg
                .as_ref()
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(state.downloads.settings().folder));
            if !state.downloads.is_under_folder(&target) {
                return Err("folder outside downloads directory".to_string());
            }
            let _ = std::fs::create_dir_all(&target);
            #[allow(deprecated)]
            let _ = app
                .shell()
                .open(target.to_string_lossy().to_string(), None);
            Ok(json!(true))
        }
        "start" => {
            let req: DownloadStartRequest = serde_json::from_value(arg.unwrap_or(Value::Null))
                .map_err(|e| e.to_string())?;
            state.downloads.start_job(req).map_err(|e| e.to_string())
        }
        "cancel" => {
            let id = arg.as_ref().and_then(Value::as_u64).unwrap_or(0);
            Ok(json!(state.downloads.cancel_job(id)))
        }
        _ => Err("unknown download call".to_string()),
    }
}

#[tauri::command]
pub fn start_link(state: State<'_, AppState>) -> String {
    std::mem::take(&mut *state.runtime.start_link.lock().unwrap())
}

#[tauri::command]
pub fn link_watch(state: State<'_, AppState>, on: bool) -> bool {
    state.link_watcher.set_enabled(on)
}

#[tauri::command]
pub fn link_notify(app: AppHandle, title: String, body: String, _text: String) -> bool {
    let _ = app.notification().builder().title(title).body(body).show();
    true
}

#[tauri::command]
pub fn spotify_links(state: State<'_, AppState>, on: bool) -> Value {
    set_spotify_links(&state.paths, on)
}

#[tauri::command]
pub fn lf_call(
    app: AppHandle,
    state: State<'_, AppState>,
    r#fn: String,
    arg: Option<Value>,
) -> Result<Value, String> {
    match r#fn.as_str() {
        "pick-files" => {
            let picked = app
                .dialog()
                .file()
                .add_filter(
                    "Audio",
                    &[
                        "mp3", "m4a", "aac", "flac", "ogg", "opus", "wav", "webm", "wma", "ape",
                        "aiff",
                    ],
                )
                .blocking_pick_files();
            let Some(list) = picked else {
                return Ok(Value::Null);
            };
            let paths: Vec<PathBuf> = list.into_iter().filter_map(file_path_to_pathbuf).collect();
            Ok(serde_json::to_value(state.local_music.add_files(&paths)).unwrap_or(Value::Null))
        }
        "pick-folder" => {
            let picked = app.dialog().file().blocking_pick_folders();
            let Some(list) = picked else {
                return Ok(Value::Null);
            };
            let dirs: Vec<PathBuf> = list.into_iter().filter_map(file_path_to_pathbuf).collect();
            Ok(serde_json::to_value(state.local_music.add_folders(&dirs)).unwrap_or(Value::Null))
        }
        "show-in-folder" => {
            let id = arg
                .as_ref()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            if let Some(fp) = state.local_music.path_for_id(&id) {
                let p = PathBuf::from(&fp);
                let target = p.parent().unwrap_or(&p).to_string_lossy().to_string();
                #[allow(deprecated)]
                let _ = app.shell().open(target, None);
                return Ok(json!(true));
            }
            Ok(json!(false))
        }
        _ => handle_lf_call(&state.local_music, &r#fn, arg).map_err(|e| e.to_string()),
    }
}

#[tauri::command]
pub fn app_version(state: State<'_, AppState>) -> String {
    state.version.clone()
}

#[tauri::command]
pub fn update_check(app: AppHandle, state: State<'_, AppState>) {
    let updater = Arc::clone(&state.updater);
    let _ = app;
    tauri::async_runtime::spawn(async move {
        let plat = if cfg!(windows) {
            "win32"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux"
        };
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        let is_appimage = std::env::var_os("APPIMAGE").is_some();
        let _ = updater.check(true, false, plat, arch, is_appimage).await;
    });
}

#[tauri::command]
pub fn update_install(app: AppHandle, state: State<'_, AppState>) {
    if state.paths.portable {
        #[allow(deprecated)]
        let _ = app
            .shell()
            .open("https://github.com/mixooo/Soranix/releases/latest", None);
        let _ = app.emit(
            "update",
            json!({
                "state": "error",
                "message": "Portable mode does not run the installer automatically. Opened Releases page."
            }),
        );
        return;
    }
    let updater = Arc::clone(&state.updater);
    let app_h = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Ok(Some((cand, pkg_path))) = updater.download_verified_update().await {
            if let Err(e) = apply_downloaded_update(&app_h, &cand, &pkg_path) {
                let _ = app_h.emit(
                    "update",
                    json!({ "state": "error", "message": e.to_string() }),
                );
            }
        }
    });
}

#[tauri::command]
pub fn update_managed(state: State<'_, AppState>) -> bool {
    state.paths.managed
}

#[tauri::command]
pub fn update_progress(state: State<'_, AppState>) -> Value {
    serde_json::to_value(state.updater.progress()).unwrap_or(Value::Null)
}

#[tauri::command]
pub fn webview_eval_result(
    state: State<'_, AppState>,
    id: u64,
    ok: bool,
    value: Value,
    error: Option<String>,
) {
    state.eval_broker.resolve(id, ok, value, error);
}

pub fn handle_single_instance_args(app: &AppHandle, argv: &[String]) {
    for arg in argv {
        if let Some(cmd) = arg.strip_prefix("--cmd=") {
            if matches!(cmd, "toggle" | "next" | "prev") {
                let _ = app.emit("thumb-cmd", cmd);
                return;
            }
        }
    }
    show_player(app);
    if let Some(link) = soranix_core::link_watch::extract_link_arg(argv) {
        let _ = app.emit("link-event", json!({ "type": "open", "text": link }));
    }
}
