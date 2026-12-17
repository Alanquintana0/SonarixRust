use std::sync::Arc;

use soranix_core::config::LanguageManager;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

use crate::windowing::{hide_to_tray, show_player, AppRuntimeState};

pub fn build_tray_menu(app: &AppHandle, lang: &LanguageManager) -> tauri::Result<Menu<tauri::Wry>> {
    let show = MenuItemBuilder::with_id("tray_show", lang.tr("Show Soranix")).build(app)?;
    let toggle = MenuItemBuilder::with_id("tray_toggle", lang.tr("Play / Pause")).build(app)?;
    let next = MenuItemBuilder::with_id("tray_next", lang.tr("Next")).build(app)?;
    let prev = MenuItemBuilder::with_id("tray_prev", lang.tr("Previous")).build(app)?;
    let restart =
        MenuItemBuilder::with_id("tray_restart", lang.tr("Restart Soranix")).build(app)?;
    let quit = MenuItemBuilder::with_id(
        "tray_quit",
        lang.tr("Quit Soranix (close completely)"),
    )
    .build(app)?;

    MenuBuilder::new(app)
        .item(&show)
        .separator()
        .item(&toggle)
        .item(&next)
        .item(&prev)
        .separator()
        .item(&restart)
        .item(&quit)
        .build()
}

pub fn create_tray(
    app: &AppHandle,
    lang: Arc<LanguageManager>,
    rt: Arc<AppRuntimeState>,
) -> tauri::Result<TrayIcon<tauri::Wry>> {
    let menu = build_tray_menu(app, &lang)?;
    let mut builder = TrayIconBuilder::with_id("soranix-tray")
        .menu(&menu)
        .tooltip("Soranix")
        .show_menu_on_left_click(cfg!(target_os = "macos"));

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    let rt_click = Arc::clone(&rt);
    builder
        .on_menu_event(move |app, ev| match ev.id().as_ref() {
            "tray_show" => show_player(app),
            "tray_toggle" => {
                let _ = app.emit("thumb-cmd", "toggle");
            }
            "tray_next" => {
                let _ = app.emit("thumb-cmd", "next");
            }
            "tray_prev" => {
                let _ = app.emit("thumb-cmd", "prev");
            }
            "tray_restart" => app.restart(),
            "tray_quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(move |tray, ev| {
            if !cfg!(target_os = "macos") {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = ev
                {
                    let app = tray.app_handle();
                    let visible = app
                        .get_webview_window("main")
                        .and_then(|w| w.is_visible().ok())
                        .unwrap_or(false);
                    if visible {
                        hide_to_tray(app);
                    } else {
                        show_player(app);
                    }
                }
            }
            let _ = &rt_click;
        })
        .build(app)
}

pub fn refresh_tray_menu(app: &AppHandle, lang: &LanguageManager) {
    if let Some(tray) = app.tray_by_id("soranix-tray") {
        if let Ok(menu) = build_tray_menu(app, lang) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}
