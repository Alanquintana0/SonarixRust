use super::*;
use gtk::{Menu, MenuItem};

pub fn popup() -> Menu {
    let m = Menu::new();
    m.set_widget_name("classic-popup");
    m
}
pub fn add(m: &Menu, label: &str, f: impl Fn() + 'static) {
    let b = MenuItem::with_label(label);
    b.connect_activate(move |_| f());
    m.append(&b);
}
fn check(m: &Menu, label: &str, on: bool, f: impl Fn() + 'static) {
    let b = gtk::CheckMenuItem::with_label(label);
    b.set_active(on);
    b.connect_activate(move |_| f());
    m.append(&b);
}
fn sep(m: &Menu) {
    m.append(&gtk::SeparatorMenuItem::new());
}
fn sub(m: &Menu, label: &str, other: Menu) {
    let b = MenuItem::with_label(label);
    b.set_submenu(Some(&other));
    m.append(&b);
}
fn unavailable(m: &Menu, label: &str) {
    let b = MenuItem::with_label(label);
    b.set_sensitive(false);
    m.append(&b);
}
pub fn show(m: Menu) {
    m.show_all();
    m.popup_easy(0, gtk::current_event_time());
}
const LANG: [(&str, &str); 5] = [
    ("English", "{}"),
    (
        "Bahasa Melayu",
        include_str!("../../assets/locales/ms.json"),
    ),
    (
        "Português (Brasil)",
        include_str!("../../assets/locales/pt-br.json"),
    ),
    ("Русский", include_str!("../../assets/locales/ru.json")),
    ("Svenska", include_str!("../../assets/locales/sv.json")),
];
fn translate(m: &Menu, dict: &Value) {
    for item in m.children() {
        if let Ok(b) = item.downcast::<MenuItem>() {
            if let Some(label) = b.label() {
                if let Some(text) = dict[label.as_str()].as_str() {
                    b.set_label(text);
                }
            }
            if let Some(child) = b.submenu().and_then(|s| s.downcast::<Menu>().ok()) {
                translate(&child, dict);
            }
        }
    }
}
impl App {
    fn translate_menu(&self, m: &Menu) {
        if let Some((_, s)) = LANG.get(self.cfg.borrow().language) {
            if let Ok(dict) = serde_json::from_str(s) {
                translate(m, &dict);
            }
        }
    }
    fn item(self: &Rc<Self>, m: &Menu, label: &str, f: impl Fn(&Rc<App>) + 'static) {
        let a = self.clone();
        add(m, label, move || f(&a));
    }
    fn tick(self: &Rc<Self>, m: &Menu, label: &str, active: bool, f: impl Fn(&Rc<App>) + 'static) {
        let a = self.clone();
        check(m, label, active, move || f(&a));
    }
    pub fn menu(self: &Rc<Self>) {
        let m = popup();
        for (i, name) in [
            (3, "Library window   (L)"),
            (2, "Playlist window"),
            (1, "Up Next window"),
            (5, "Visualizer window"),
            (4, "Equalizer window   (Alt+G)"),
            (6, "Now Playing window"),
        ] {
            if i == 5 {
                self.item(&m, "Queue window", |a| a.queue_dialog());
            }
            self.item(&m, name, move |a| {
                if i == 3 {
                    a.windows[3].present()
                } else if i == 6 && !a.windows[6].is_visible() {
                    a.lyrics()
                } else {
                    a.toggle(i)
                }
            });
        }
        if self.svc() == YT {
            self.item(&m, "Song comments", |a| a.comments(false));
        }
        sep(&m);
        self.item(&m, "Open file(s)...", |a| a.files(false));
        self.item(&m, "Open playlist...", |a| a.open_list());
        self.item(&m, "Save playlist...", |a| a.save_list());
        self.item(&m, "Add folder...", |a| a.files(true));
        self.tick(
            &m,
            "Discord: show what I am listening to",
            self.cfg.borrow().discord,
            |a| a.toggle_discord(),
        );
        sep(&m);
        let sizes = popup();
        let width = self.views[0].width_request();
        for (label, w) in [("Normal", 275), ("Medium", 550), ("Large", 825)] {
            self.tick(&sizes, label, width == w, move |a| a.size(w));
        }
        self.item(
            &sizes,
            &format!("Custom ({}%)…", width * 100 / 275),
            |a| {
                if let Some(n) = a
                    .prompt("Player size", &["Percentage (100–500)"], false)
                    .and_then(|v| v[0].as_str()?.parse::<i32>().ok())
                {
                    a.size(n.clamp(100, 500) * 275 / 100);
                }
            },
        );
        sub(&m, "Size", sizes);
        self.tick(
            &m,
            "Mini mode   (Ctrl+M)",
            self.mini.borrow().is_some(),
            |a| a.mini_mode(),
        );
        sub(&m, "Skins (classic Winamp skins)", self.skin_items());
        sub(&m, "Settings   (Ctrl+P)", self.settings_items());
        sep(&m);
        self.item(&m, "Time: elapsed / remaining", |a| {
            let mut p = a.p.borrow_mut();
            p.remaining = !p.remaining;
            a.redraw()
        });
        self.item(&m, "About Soranix", |a| {
            a.info(
                "About Soranix",
                concat!(
                    "Soranix ",
                    env!("CARGO_PKG_VERSION"),
                    "\nNative Linux preview · Rust, GTK and GStreamer\nMIT license"
                ),
            )
        });
        sep(&m);
        self.item(&m, "Exit", |a| a.exit());
        self.translate_menu(&m);
        show(m);
    }
    fn size(&self, w: i32) {
        if self.rolls.borrow().contains_key(&0) {
            self.shade(0);
        }
        self.resize_panel(0, w, 232);
    }
    pub fn mini_mode(&self) {
        let saved = self.mini.take();
        if let Some((visible, rolled)) = saved {
            if !rolled && self.p.borrow().shaded {
                self.shade(0);
            }
            for (w, v) in self.windows.iter().zip(visible) {
                w.set_visible(v);
            }
        } else {
            let rolled = self.p.borrow().shaded;
            self.mini.replace(Some((
                self.windows.iter().map(|w| w.is_visible()).collect(),
                rolled,
            )));
            for w in &self.windows[1..] {
                w.hide();
            }
            if !rolled {
                self.shade(0);
            }
        }
    }
    pub fn skin_items(self: &Rc<Self>) -> Menu {
        let m = popup();
        let name = self.cfg.borrow().skin.clone();
        self.tick(&m, "Soranix (no skin)", name == "Soranix", |a| {
            a.change_skin("Soranix")
        });
        for &(skin, _) in SKINS {
            self.tick(&m, skin, name == skin, move |a| a.change_skin(skin));
        }
        let dir = root().join("skins");
        let mut extra = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let file = path.file_name()?.to_str()?;
                (file.to_lowercase().ends_with(".wsz") && path.is_file()).then(|| file.to_owned())
            })
            .collect::<Vec<_>>();
        extra.sort();
        if !extra.is_empty() {
            sep(&m);
        }
        for file in extra {
            let label = file[..file.len() - 4].to_owned();
            self.tick(&m, &label, name == file, move |a| a.change_skin(&file));
        }
        sep(&m);
        add(&m, "Get skins (Winamp Skin Museum)...", || {
            catalog::open("https://skins.webamp.org/");
        });
        self.item(&m, "Load a skin file (.wsz)...", |a| a.pick_skin());
        self.item(&m, "Open skins folder", move |a| {
            if std::fs::create_dir_all(&dir).is_err()
                || !url::Url::from_directory_path(&dir).is_ok_and(|u| catalog::open(u.as_str()))
            {
                a.status("Cannot open the skins folder")
            }
        });
        m
    }
    pub fn settings_menu(self: &Rc<Self>) {
        let m = self.settings_items();
        self.translate_menu(&m);
        show(m);
    }
    fn settings_items(self: &Rc<Self>) -> Menu {
        let m = popup();
        let cfg = self.cfg.borrow();
        let languages = popup();
        for (i, (name, _)) in LANG.iter().enumerate() {
            self.tick(&languages, name, cfg.language == i, move |a| {
                a.cfg.borrow_mut().language = i
            });
        }
        sub(
            &m,
            &format!("Language: {}", LANG[cfg.language.min(4)].0),
            languages,
        );
        let svc = popup();
        for i in [SP, YT, 5, 1, 2, 3, 6, 4, 0] {
            if cfg.allowed.is_empty() || cfg.allowed.contains(&i) {
                self.tick(&svc, NAMES[i], self.svc() == i, move |a| a.service(i));
            }
        }
        sep(&svc);
        self.item(&svc, "Music services...", |a| a.choose(true));
        sub(&m, &format!("Music service: {}", NAMES[self.svc()]), svc);
        let fav = popup();
        self.item(&fav, "Favorites", |a| a.favorites());
        self.item(&fav, "Recent", |a| a.recent());
        sub(&m, "Favorites", fav);
        self.item(&m, "Discord activity...", |a| a.discord_settings());
        sub(&m, "Last.fm", self.lastfm_menu());
        if self.svc() == SP {
            self.item(&m, "Spotify mode: Premium (Client ID)", |a| {
                a.connect_catalog()
            });
        } else {
            unavailable(&m, "Spotify mode: Premium (Client ID)");
        }
        unavailable(&m, "Spotify web session");
        unavailable(&m, "Hardware acceleration: off (native Cairo)");
        sep(&m);
        self.tick(
            &m,
            "Close to tray (X keeps Soranix playing; right-click its icon to quit)",
            cfg.tray,
            |a| {
                let enable = !a.cfg.borrow().tray;
                a.set_tray(enable)
            },
        );
        self.tick(
            &m,
            "Open Soranix when your computer starts",
            autostart().exists(),
            |a| a.set_autostart(),
        );
        let links = popup();
        self.item(&links, "Open a Spotify or YouTube Music link…", |a| {
            a.prompt_link()
        });
        self.item(&links, "Open stream…", |a| a.open_stream());
        sub(
            &m,
            "Links (play Spotify, YouTube Music and SoundCloud links)",
            links,
        );
        self.tick(&m, "Always on top", cfg.on_top, |a| {
            let mut c = a.cfg.borrow_mut();
            c.on_top = !c.on_top;
            for w in &a.windows {
                w.set_keep_above(c.on_top);
            }
        });
        self.tick(
            &m,
            "Song on the taskbar button (its name, and how far it has played)",
            cfg.taskbar,
            |a| {
                let mut c = a.cfg.borrow_mut();
                c.taskbar = !c.taskbar;
                drop(c);
                a.update_title();
            },
        );
        self.tick(
            &m,
            "Song popup (cover and name in the screen corner when the song changes)",
            cfg.notify,
            |a| {
                let mut c = a.cfg.borrow_mut();
                c.notify = !c.notify;
            },
        );
        self.tick(
            &m,
            "Resume where you left off (Play picks up the last song at the same second)",
            cfg.resume,
            |a| {
                let mut c = a.cfg.borrow_mut();
                c.resume = !c.resume;
                if !c.resume {
                    c.cue = None;
                }
            },
        );
        let outputs = popup();
        for (id, label) in [
            ("", "System default"),
            ("pulsesink", "PulseAudio"),
            ("pipewiresink", "PipeWire"),
            ("alsasink", "ALSA"),
        ] {
            if id.is_empty() || gst::ElementFactory::find(id).is_some() {
                self.tick(&outputs, label, cfg.sink == id, move |a| {
                    a.cfg.borrow_mut().sink = id.into();
                    a.status("Sound output changes with the next song");
                });
            }
        }
        sub(
            &m,
            &format!(
                "Sound output: {}",
                if cfg.sink.is_empty() {
                    "system default"
                } else {
                    &cfg.sink
                }
            ),
            outputs,
        );
        let startup = popup();
        self.item(&startup, "Choose audio file...", |a| a.startup_file());
        self.tick(&startup, "Off", cfg.startup.is_none(), |a| {
            a.cfg.borrow_mut().startup = None
        });
        sub(
            &m,
            if cfg.startup.is_some() {
                "Startup sound: on"
            } else {
                "Startup sound: off"
            },
            startup,
        );
        self.tick(
            &m,
            "Global hotkeys (Ctrl+Alt+Space, Ctrl+Alt+arrows), in games",
            cfg.hotkeys,
            |a| {
                let enable = !a.cfg.borrow().hotkeys;
                a.set_keys(enable)
            },
        );
        let api = popup();
        let state = self.desktop.api.state();
        self.tick(&api, "Enable local API", state.on, move |a| {
            a.api_op(if state.on { "off" } else { "on" })
        });
        for (label, op) in [
            ("Copy token", "copy-token"),
            ("Generate new token", "new-token"),
        ] {
            self.item(&api, label, move |a| a.api_op(op));
        }
        sub(&m, "Local API (for scripts and home automation)", api);
        sep(&m);
        self.tick(&m, "Song covers in the library lists", cfg.covers, |a| {
            let mut c = a.cfg.borrow_mut();
            c.covers = !c.covers;
            drop(c);
            a.lib.refresh_covers();
        });
        self.tick(
            &m,
            "Soranix's logo on skins (off: the skin's own logo)",
            self.p.borrow().logo,
            |a| {
                let mut p = a.p.borrow_mut();
                p.logo = !p.logo;
                a.redraw();
            },
        );
        self.tick(&m, "Lyrics on the visualizer", cfg.overlay_lyrics, |a| {
            let on = !a.cfg.borrow().overlay_lyrics;
            a.cfg.borrow_mut().overlay_lyrics = on;
            if on {
                let track = a.p.borrow().queue.current().cloned();
                if let Some(t) = track {
                    a.update_song(&t)
                }
            }
        });
        self.tick(
            &m,
            "Comments on the visualizer",
            cfg.overlay_comments,
            |a| {
                let on = !a.cfg.borrow().overlay_comments;
                a.cfg.borrow_mut().overlay_comments = on;
                if on {
                    a.comments(true)
                } else {
                    a.comments_feed.borrow_mut().clear()
                }
            },
        );
        let duck = popup();
        for level in [0, 25, 50, 75, 100] {
            self.tick(
                &duck,
                &if level == 0 {
                    "Off".to_string()
                } else {
                    format!("Reduce by {level}%")
                },
                cfg.duck == level,
                move |a| {
                    a.cfg.borrow_mut().duck = level;
                    if level == 0 {
                        let mut p = a.p.borrow_mut();
                        p.attenuation = 1.;
                        p.apply()
                    }
                },
            );
        }
        sub(&m, "Lower music during voice calls", duck);
        self.tick(
            &m,
            "After a searched song, play similar music",
            cfg.radio,
            |a| {
                let mut c = a.cfg.borrow_mut();
                c.radio = !c.radio;
            },
        );
        sep(&m);
        self.item(&m, "Reset windows to default (positions and sizes)", |a| {
            a.layout(false)
        });
        self.item(&m, "Reset table column widths", |a| a.reset_columns());
        self.item(&m, "Reset library sidebar width", |a| a.reset_sidebar());
        sep(&m);
        self.item(&m, "Reset everything above", |a| {
            a.layout(false);
            a.reset_columns();
            a.reset_sidebar();
        });
        sep(&m);
        self.item(&m, "Clear saved playlists and songs (cache)", |a| {
            a.clear_library_cache()
        });
        sep(&m);
        self.item(&m,"What's new in this version",|a|a.info("Native preview","YouTube Music Discover and search, classic menus, custom skins and 17 visualizers."));
        self.item(&m, "Check for updates...", |a| a.updates());
        m
    }
    fn queue_dialog(self: &Rc<Self>) {
        let d = gtk::Dialog::with_buttons(
            Some("SORANIX QUEUE"),
            Some(&self.windows[0]),
            gtk::DialogFlags::empty(),
            &[("Close", gtk::ResponseType::Close)],
        );
        d.set_widget_name("native");
        d.set_default_size(540, 340);
        let t = Table::new(false);
        let p = self.p.borrow();
        let indices = p.queue.upcoming().to_vec();
        t.fill_indices(&p.queue.tracks, &indices);
        drop(p);
        let a = self.clone();
        let snapshot = self.p.borrow().queue.tracks.clone();
        t.tree.connect_row_activated(move |_, path, _| {
            if let Some(&i) = indices.get(path.indices()[0] as usize) {
                a.replace(snapshot.clone(), Some(i));
            }
        });
        d.content_area().pack_start(&t.scroll, true, true, 0);
        d.connect_response(|w, _| w.close());
        d.show_all();
    }
    pub(super) fn comments(self: &Rc<Self>, overlay: bool) {
        let Some(t) = self
            .p
            .borrow()
            .queue
            .current()
            .filter(|t| t.service == YT)
            .cloned()
        else {
            self.status("Play a YouTube Music track first");
            return;
        };
        let a = self.clone();
        let generation = self.play_id.get();
        let client = self.services.client.clone();
        self.services.task(
            async move {
                soranix_core::yt_comments::YtCommentsClient::new(client)
                    .yt_comments(&t.id, None)
                    .await
            },
            move |v| {
                if overlay {
                    if generation == a.play_id.get() {
                        a.comments_feed.replace(
                            v["items"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|r| r["text"].as_str())
                                .take(50)
                                .map(|s| s.chars().take(100).collect())
                                .collect(),
                        );
                    }
                    return;
                }
                let text = v["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        format!(
                            "{}\n{}",
                            r["user"].as_str().unwrap_or(""),
                            r["text"].as_str().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let d = gtk::Dialog::with_buttons(
                    Some("Song comments"),
                    Some(&a.windows[0]),
                    gtk::DialogFlags::empty(),
                    &[("Close", gtk::ResponseType::Close)],
                );
                d.set_widget_name("native");
                d.set_default_size(510, 420);
                let sc = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
                let label = gtk::Label::new(Some(if text.is_empty() {
                    "No public comments available"
                } else {
                    &text
                }));
                label.set_line_wrap(true);
                label.set_max_width_chars(60);
                label.set_selectable(true);
                sc.add(&label);
                d.content_area().pack_start(&sc, true, true, 0);
                d.connect_response(|w, _| w.close());
                d.show_all();
            },
        );
    }
    fn set_autostart(&self) {
        let path = autostart();
        let result = if path.exists() {
            std::fs::remove_file(path)
        } else {
            let Ok(exe) = std::env::var_os("APPIMAGE")
                .map(PathBuf::from)
                .map(Ok)
                .unwrap_or_else(std::env::current_exe)
            else {
                return;
            };
            let exe = exe.to_string_lossy();
            if exe.contains(['\n', '\r', '"', '`', '$', '\\', '%']) {
                self.status("Unsupported application path");
                return;
            }
            soranix_core::storage::write_private_file(
                &path,
                format!("[Desktop Entry]\nName=Soranix Native\nType=Application\nExec=\"{exe}\"\n")
                    .as_bytes(),
            )
            .map_err(std::io::Error::other)
        };
        if result.is_err() {
            self.status("Could not change startup settings");
        }
    }
}
fn autostart() -> PathBuf {
    glib::user_config_dir().join("autostart/soranix-native.desktop")
}

impl App {
    pub fn update_title(&self) {
        let p = self.p.borrow();
        if self.cfg.borrow().taskbar && p.state() != State::Null {
            let s = p.time().0 / 1_000_000_000;
            self.windows[0].set_title(&format!(
                "{} · {}:{:02} · Soranix",
                p.caption(),
                s / 60,
                s % 60
            ));
        } else {
            self.windows[0].set_title("Soranix");
        }
    }
    pub fn notify_song(&self, t: &Track) {
        if !self.cfg.borrow().notify {
            return;
        }
        let (artist, title) = (t.artist.clone(), t.title.clone());
        glib::MainContext::default().spawn_local(async move {
            if let Ok(c) = gtk::gio::bus_get_future(gtk::gio::BusType::Session).await {
                let args = (
                    "Soranix",
                    0u32,
                    "audio-x-generic",
                    title,
                    glib::markup_escape_text(&artist).to_string(),
                    Vec::<String>::new(),
                    std::collections::HashMap::<String, glib::Variant>::new(),
                    3500i32,
                )
                    .to_variant();
                let _ = c
                    .call_future(
                        Some("org.freedesktop.Notifications"),
                        "/org/freedesktop/Notifications",
                        "org.freedesktop.Notifications",
                        "Notify",
                        Some(&args),
                        None,
                        gtk::gio::DBusCallFlags::NO_AUTO_START,
                        1500,
                    )
                    .await;
            }
        });
    }
    pub fn favorites(self: &Rc<Self>) {
        self.service(0);
        self.lib.request_id();
        self.browse("Favorites");
    }
    pub fn recent(self: &Rc<Self>) {
        self.service(0);
        self.lib.request_id();
        self.browse("Recent");
    }
    fn reset_columns(&self) {
        for (c, width) in self
            .lib
            .table
            .tree
            .columns()
            .iter()
            .zip([72, 110, 112, 110, 65])
        {
            c.set_fixed_width(width);
        }
    }
    fn reset_sidebar(&self) {
        self.resize_panel(3, self.library_width, self.views[3].height_request());
    }
    fn clear_library_cache(&self) {
        if self.confirm(
            "Clear cached results and recent songs? Your files and favorites will be kept.",
        ) {
            self.lib.clear_cache();
            self.cfg.borrow_mut().recent.clear();
            self.cfg.borrow_mut().yt_recent.clear();
            self.status("Cache cleared");
        }
    }
    fn updates(&self) {
        catalog::open("https://github.com/Alanquintana0/SonarixRust/releases");
    }
    fn discord_settings(self: &Rc<Self>) {
        if let Some(args) = self.prompt(
            "Discord activity for this service",
            &["Discord application ID"],
            false,
        ) {
            let id = args[0].as_str().unwrap_or("").trim();
            if !(15..=22).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_digit()) {
                self.status("Check the application ID");
                return;
            }
            self.cfg
                .borrow_mut()
                .discord_ids
                .insert(self.svc(), id.into());
            self.status("Discord ID saved. Enable sharing from the player menu.");
        }
    }
    fn toggle_discord(self: &Rc<Self>) {
        if !self.cfg.borrow().discord && !self.cfg.borrow().discord_ids.contains_key(&self.svc()) {
            self.discord_settings();
            return;
        }
        let mut cfg = self.cfg.borrow_mut();
        cfg.discord = !cfg.discord;
        drop(cfg);
        self.discord_update();
    }
    pub fn discord_update(&self) {
        let p = self.p.borrow();
        let cfg = self.cfg.borrow();
        let id = cfg.discord_ids.get(&p.service).cloned().unwrap_or_default();
        let activity = if cfg.discord && !id.is_empty() && p.state() == State::Playing {
            p.queue
                .current()
                .map(|t| json!({"type":2,"details":t.title,"state":t.artist}))
        } else {
            None
        };
        if !self.sharing.replace(activity.is_some()) && activity.is_none() {
            return;
        }
        let rpc = self.rpc.clone();
        self.services.rt.spawn(async move {
            rpc.set_activity(&id, activity).await;
        });
    }
    fn lastfm_menu(self: &Rc<Self>) -> Menu {
        let m = popup();
        let session = self.fm.borrow();
        if session.get("sk").is_some() {
            self.item(&m, "Disconnect", |a| {
                a.fm.replace(Value::Null);
            });
        } else if session.get("token").is_some() {
            self.item(&m, "Finish authorization", |a| a.authorize_fm(true));
            self.item(&m, "Cancel", |a| {
                a.fm.replace(Value::Null);
            });
        } else {
            self.item(&m, "Connect for scrobbling…", |a| a.authorize_fm(false));
        }
        m
    }
    fn fm_client(&self) -> soranix_core::lastfm::LastFmClient {
        soranix_core::lastfm::LastFmClient::new(
            self.services.client.clone(),
            env!("CARGO_PKG_VERSION"),
            Arc::new(|url| {
                let url = url.to_owned();
                glib::idle_add_once(move || {
                    catalog::open(&url);
                });
            }),
        )
    }
    fn authorize_fm(self: &Rc<Self>, finish: bool) {
        let mut data = if finish {
            self.fm.borrow().clone()
        } else {
            let Some(args) = self.prompt(
                "Last.fm · Connect and share played songs",
                &["API key", "API secret"],
                false,
            ) else {
                return;
            };
            json!({"key":args[0],"secret":args[1]})
        };
        let client = self.fm_client();
        let a = self.clone();
        let args = data.clone();
        self.services.task(
            async move {
                client
                    .handle(if finish { "finish" } else { "start" }, &args)
                    .await
            },
            move |v| {
                let field = if finish { "sk" } else { "token" };
                if let Some(s) = v[field].as_str() {
                    data[field] = json!(s);
                    a.fm.replace(data);
                    a.status(if finish {
                        "Last.fm connected for this session"
                    } else {
                        "Approve on Last.fm, then choose Finish authorization"
                    });
                } else {
                    a.status("Could not connect to Last.fm");
                }
            },
        );
    }
    pub fn fm_update(&self) {
        let mut data = self.fm.borrow().clone();
        if data.get("sk").is_none() {
            return;
        }
        let p = self.p.borrow();
        if p.state() != State::Playing {
            return;
        }
        let Some(t) = p.queue.current() else {
            return;
        };
        if t.artist.is_empty() {
            return;
        }
        let (pos, len) = p.time();
        let (pos, dur) = (pos / 1_000_000, len / 1_000_000);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .saturating_sub(pos / 1000);
        let song =
            json!({"track":t.title,"artist":t.artist,"album":t.album,"dur":dur,"timestamp":stamp});
        let op = if !self.fm_now.replace(true) {
            data["song"] = song;
            "nowplaying"
        } else if dur > 30000 && pos >= (dur / 2).min(240000) && !self.fm_sent.replace(true) {
            data["items"] = json!([song]);
            "scrobble"
        } else {
            return;
        };
        let client = self.fm_client();
        self.services.rt.spawn(async move {
            client.handle(op, &data).await;
        });
    }
}
