mod audio;
mod commands;
mod platform;
mod shortcuts;
mod tray;
mod webviews;
mod windowing;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use commands::{
    api_answer, app_cmd, app_version, audio_out, audio_stats, capture_target, discord_rpc,
    dl_call, get_displays, global_keys, gpu_call, lastfm_call, layer_shape, lf_call,
    limusic_lyrics, link_notify, link_watch, local_api, lrclib_publish, ndapi_call,
    netease_lyrics, open_login, pdapi_call, player_rect, presets_call, pxapi_call, rbapi_call,
    resolve_link, sc_call, scapi_call, set_balance, set_duck, set_eq, set_language,
    set_on_top, skins_call, song_popup, spotify_embed, spotify_links, spw_call, start_link,
    startup_sound, taskbar_song, tiapi_call, tray_config, ui_hover, update_check, update_install,
    update_managed, update_progress, webview_eval_result, yt_comments, yt_comments_more,
    yt_like_comment, yt_post_comment, yt_subscribe, ytm_call, AppState,
};
use serde_json::json;
use soranix_core::api_server::{ChannelPageAsker, LocalApiManager, API_PORT};
use soranix_core::config::{gpu_off_now, load_gpu_config, load_tray_config, LanguageManager};
use soranix_core::discord_rpc::DiscordRpcClient;
use soranix_core::downloads::DownloadManager;
use soranix_core::http_server::{
    is_our_server, start_http_server, HttpServerState, StreamProxyRegistry, MAIN_PORT,
};
use soranix_core::lastfm::LastFmClient;
use soranix_core::link_watch::{extract_link_arg, LinkWatcher};
use soranix_core::local_music::LocalMusicManager;
use soranix_core::navidrome::NavidromeClient;
use soranix_core::pandora::PandoraClient;
use soranix_core::plex::PlexClient;
use soranix_core::radio::RadioClient;
use soranix_core::soundcloud::SoundCloudClient;
use soranix_core::storage::{AppPaths, SecretLocker};
use soranix_core::tunein::TuneInClient;
use soranix_core::updater::UpdaterManager;
use soranix_core::yt_comments::YtCommentsClient;
use tauri::{Emitter, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_shell::ShellExt;

use crate::audio::{start_audio_workers, AudioControlState};
use crate::platform::OsSecretLocker;
use crate::tray::create_tray;
use crate::webviews::{TauriScWriteDelegate, WebviewEvalBroker, WebviewManager};
use crate::windowing::{
    create_main_window, ensure_host_window, fit_main_window, show_player,
    start_cursor_hover_poller, AppRuntimeState,
};

fn discover_root_dir() -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cfg!(debug_assertions) && cwd.join("frontend").join("index.html").is_file() {
        return cwd;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("frontend").join("index.html").is_file() {
                return dir.to_path_buf();
            }
            if dir.join("_up_/frontend/index.html").is_file() {
                return dir.join("_up_");
            }
        }
    }
    cwd
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WSL_DISTRO_NAME").is_some()
            || std::env::var_os("WSL2_GUI_APPS_ENABLED").is_some()
        {
            if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
                std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
            }
            if std::env::var_os("PULSE_LATENCY_MSEC").is_none() {
                std::env::set_var("PULSE_LATENCY_MSEC", "150");
            }
        }
        if std::env::var_os("GDK_BACKEND").is_none()
            && std::env::var("DISPLAY").is_ok_and(|d| !d.is_empty())
        {
            std::env::set_var("GDK_BACKEND", "x11");
        }
    }

    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();

    let args: Vec<String> = std::env::args().collect();
    let from_login = args.iter().any(|a| a == "--tray");
    let start_link_val = extract_link_arg(&args).unwrap_or_default();

    let root_dir = discover_root_dir();
    let exe_path = std::env::current_exe().ok();
    let env_portable = std::env::var("SORANIX_PORTABLE").is_ok_and(|v| v == "1");
    let paths = AppPaths::discover(root_dir, exe_path.as_deref(), env_portable);
    let _ = paths.ensure_user_dirs();

    let gpu_cfg = load_gpu_config(&paths.user_data);
    let cli_disable_gpu = args.iter().any(|a| a == "--disable-gpu");
    let gpu_off = gpu_off_now(&gpu_cfg, cli_disable_gpu);
    // Without a render node, sharing GPU buffers adds overhead to the
    // software-rendered transparent window. Respect explicit renderer choices.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
        && (gpu_off || (gpu_cfg.mode == "auto" && !std::path::Path::new("/dev/dri").exists()))
    {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    let tray_cfg = load_tray_config(&paths.user_data);

    let version = env!("CARGO_PKG_VERSION").to_string();
    let client = reqwest::Client::builder()
        .build()
        .expect("reqwest client");
    let locker: Arc<dyn SecretLocker> = Arc::new(OsSecretLocker);
    let proxy_registry = StreamProxyRegistry::new();
    let local_music = LocalMusicManager::new(paths.clone());
    let lang = Arc::new(LanguageManager::new(&paths.frontend_dir, &paths.user_data));

    let runtime = AppRuntimeState::new(start_link_val, tray_cfg.clone(), gpu_cfg, gpu_off);
    let audio = AudioControlState::new();
    let api_asker = ChannelPageAsker::new(Duration::from_secs(5));
    let navidrome = NavidromeClient::new(
        paths.user_data.clone(),
        Arc::clone(&locker),
        client.clone(),
        Arc::clone(&proxy_registry),
    );
    let soundcloud = SoundCloudClient::new(paths.user_data.clone(), client.clone());
    let eval_broker = WebviewEvalBroker::new();
    let webviews = WebviewManager::new(paths.clone(), Arc::clone(&eval_broker));
    let link_watcher = Arc::new(LinkWatcher::new());
    let discord = Arc::new(DiscordRpcClient::new());
    let yt_comments_client = Arc::new(YtCommentsClient::new(client.clone()));
    let updater = UpdaterManager::new(paths.clone(), client.clone(), version.clone());

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--tray"]),
        ))
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            commands::handle_single_instance_args(app, &argv);
        }))
        .setup(move |app| {
            let app_h = app.handle().clone();

            let open_ext_plex: Arc<dyn Fn(&str) + Send + Sync> = {
                let ah = app_h.clone();
                Arc::new(move |u: &str| {
                    #[allow(deprecated)]
                    let _ = ah.shell().open(u.to_string(), None);
                })
            };
            let plex = PlexClient::new(
                paths.user_data.clone(),
                Arc::clone(&locker),
                client.clone(),
                version.clone(),
                Arc::clone(&open_ext_plex),
            );
            let on_stream_noop: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
            let radio = RadioClient::new(
                paths.user_data.clone(),
                client.clone(),
                &version,
                Arc::clone(&on_stream_noop),
                Some((Arc::clone(&proxy_registry), MAIN_PORT)),
            );
            let pandora = PandoraClient::new(
                paths.user_data.clone(),
                Arc::clone(&locker),
                client.clone(),
                Arc::clone(&on_stream_noop),
                Some((Arc::clone(&proxy_registry), MAIN_PORT)),
            );
            let tunein = TuneInClient::new(
                paths.user_data.clone(),
                client.clone(),
                &version,
                on_stream_noop,
                Some((Arc::clone(&proxy_registry), MAIN_PORT)),
            );
            let lastfm = Arc::new(LastFmClient::new(
                client.clone(),
                version.clone(),
                open_ext_plex,
            ));

            let clipboard_copy: Arc<dyn Fn(&str) + Send + Sync> = {
                let ah = app_h.clone();
                Arc::new(move |txt: &str| {
                    let _ = ah.clipboard().write_text(txt.to_string());
                })
            };
            let asker_dyn: Arc<dyn soranix_core::mcp::McpAsker> = api_asker.clone();
            let local_api = LocalApiManager::new(
                paths.user_data.clone(),
                version.clone(),
                API_PORT,
                asker_dyn,
                clipboard_copy,
            );

            {
                let ah = app_h.clone();
                api_asker.set_sender(Arc::new(move |id, command, value| {
                    let _ = ah.emit(
                        "api-ask",
                        json!({ "id": id, "command": command, "value": value }),
                    );
                }));
            }

            {
                let ah = app_h.clone();
                local_music.set_event_callback(Arc::new(move |ev| {
                    let _ = ah.emit("lf-event", ev);
                }));
            }

            let downloads = DownloadManager::new(
                paths.clone(),
                client.clone(),
                Arc::clone(&navidrome),
                Arc::clone(&plex),
            );
            {
                let ah = app_h.clone();
                downloads.set_event_callback(Arc::new(move |ev| {
                    let _ = ah.emit("dl-event", ev);
                }));
            }
            {
                let sc_ref = Arc::clone(&soundcloud);
                downloads.set_sc_oauth_lookup(Arc::new(move || {
                    let sc = Arc::clone(&sc_ref);
                    Box::pin(async move { sc.get_cookies().oauth_token })
                }));
            }

            {
                let ah = app_h.clone();
                updater.set_event_callback(Arc::new(move |ev| {
                    let _ = ah.emit("update", ev);
                }));
            }

            soundcloud.set_write_delegate(Arc::new(TauriScWriteDelegate {
                app: app_h.clone(),
                webviews: Arc::clone(&webviews),
            }));

            let http_state = HttpServerState {
                frontend_dir: paths.frontend_dir.clone(),
                local_music: Arc::clone(&local_music),
                proxy_registry: Arc::clone(&proxy_registry),
                client: client.clone(),
            };
            let http_server_guard = tauri::async_runtime::block_on(async {
                if is_our_server(&client, MAIN_PORT).await {
                    tracing::info!("Reusing existing Soranix HTTP server on 127.0.0.1:{MAIN_PORT}");
                    None
                } else {
                    match start_http_server(MAIN_PORT, http_state).await {
                        Ok(srv) => {
                            tracing::info!("Soranix HTTP server listening on http://{}", srv.addr);
                            Some(srv)
                        }
                        Err(e) => {
                            tracing::error!("Failed to start HTTP server on 127.0.0.1:{MAIN_PORT}: {e}");
                            None
                        }
                    }
                }
            });
            let api_boot = Arc::clone(&local_api);
            tauri::async_runtime::spawn(async move {
                api_boot.start_if_enabled().await;
            });

            // Clipboard link watcher loop
            {
                let ah = app_h.clone();
                let lw = Arc::clone(&link_watcher);
                let rt_w = Arc::clone(&runtime);
                tauri::async_runtime::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        if rt_w.app_quitting.load(std::sync::atomic::Ordering::SeqCst) {
                            break;
                        }
                        if !lw.is_enabled() {
                            continue;
                        }
                        let txt = ah.clipboard().read_text().ok();
                        if let Some(link) = lw.step(txt.as_deref()) {
                            let _ = ah.emit("link-event", json!({ "type": "copied", "text": link }));
                        }
                    }
                });
            }

            create_main_window(&app_h)?;
            ensure_host_window(&app_h);
            fit_main_window(&app_h);
            start_cursor_hover_poller(app_h.clone(), Arc::clone(&runtime));
            start_audio_workers(app_h.clone(), Arc::clone(&audio));

            if let Ok(tray) = create_tray(&app_h, Arc::clone(&lang), Arc::clone(&runtime)) {
                app.manage(tray);
            }

            if !(from_login && tray_cfg.close_tray) {
                show_player(&app_h);
            }

            // Periodic update check (12h) and startup check (8s) when not managed
            if !paths.managed && !cfg!(debug_assertions) {
                let upd = Arc::clone(&updater);
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(8)).await;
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
                    let is_ai = std::env::var_os("APPIMAGE").is_some();
                    let _ = upd.check(false, true, plat, arch, is_ai).await;
                    loop {
                        tokio::time::sleep(Duration::from_secs(12 * 3600)).await;
                        let _ = upd.check(false, false, plat, arch, is_ai).await;
                    }
                });
            }

            app.manage(AppState {
                paths,
                version,
                client,
                runtime,
                audio,
                lang,
                local_music,
                api_asker,
                local_api,
                navidrome,
                plex,
                radio,
                pandora,
                tunein,
                soundcloud,
                downloads,
                updater,
                discord,
                lastfm,
                yt_comments: yt_comments_client,
                link_watcher,
                eval_broker,
                webviews,
                http_server: std::sync::Mutex::new(http_server_guard),
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_cmd,
            get_displays,
            set_language,
            player_rect,
            layer_shape,
            ui_hover,
            open_login,
            set_balance,
            set_duck,
            set_on_top,
            taskbar_song,
            song_popup,
            audio_out,
            startup_sound,
            set_eq,
            audio_stats,
            capture_target,
            ytm_call,
            sc_call,
            scapi_call,
            ndapi_call,
            pxapi_call,
            rbapi_call,
            pdapi_call,
            tiapi_call,
            spw_call,
            spotify_embed,
            discord_rpc,
            lastfm_call,
            gpu_call,
            limusic_lyrics,
            yt_comments,
            yt_comments_more,
            yt_like_comment,
            yt_post_comment,
            yt_subscribe,
            netease_lyrics,
            lrclib_publish,
            global_keys,
            local_api,
            api_answer,
            tray_config,
            skins_call,
            presets_call,
            resolve_link,
            dl_call,
            start_link,
            link_watch,
            link_notify,
            spotify_links,
            lf_call,
            app_version,
            update_check,
            update_install,
            update_managed,
            update_progress,
            webview_eval_result,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Soranix");
}
