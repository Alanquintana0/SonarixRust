use super::*;
use gtk::{FileChooserAction as FileAction, ResponseType as Response};

fn pick(parent: &gtk::Window, title: &str, save: bool) -> Option<PathBuf> {
    let dialog = gtk::FileChooserDialog::new(
        Some(title),
        Some(parent),
        if save {
            FileAction::Save
        } else {
            FileAction::Open
        },
    );
    dialog.set_do_overwrite_confirmation(save);
    dialog.add_buttons(&[
        ("Cancel", Response::Cancel),
        (if save { "Save" } else { "Open" }, Response::Accept),
    ]);
    let result = if dialog.run() == Response::Accept {
        dialog.filename()
    } else {
        None
    };
    dialog.close();
    result
}
impl App {
    pub fn info(&self, title: &str, text: &str) {
        let d = gtk::MessageDialog::new(
            Some(&self.windows[3]),
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Info,
            gtk::ButtonsType::Close,
            text,
        );
        d.set_title(title);
        d.run();
        d.close()
    }
    pub fn confirm(&self, text: &str) -> bool {
        let d = gtk::MessageDialog::new(
            Some(&self.windows[3]),
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Question,
            gtk::ButtonsType::YesNo,
            text,
        );
        let yes = d.run() == Response::Yes;
        d.hide();
        d.close();
        yes
    }
    pub fn prompt(&self, title: &str, fields: &[&str], cert: bool) -> Option<Vec<Value>> {
        self.prompt_with_values(title, fields, cert, &[])
    }
    pub(super) fn prompt_with_values(
        &self,
        title: &str,
        fields: &[&str],
        cert: bool,
        values: &[&str],
    ) -> Option<Vec<Value>> {
        let d = gtk::Dialog::with_buttons(
            Some(title),
            Some(&self.windows[3]),
            gtk::DialogFlags::MODAL,
            &[("Cancel", Response::Cancel), ("Continue", Response::Accept)],
        );
        let body = d.content_area();
        body.set_border_width(14);
        body.set_spacing(7);
        let mut entries = vec![];
        for name in fields {
            let e = gtk::Entry::new();
            e.set_width_chars(46);
            if let Some(text) = values.get(entries.len()) {
                e.set_text(text)
            }
            e.set_placeholder_text(Some(name));
            e.set_visibility(!matches!(
                *name,
                "Password" | "Plex token" | "OAuth token" | "API key" | "API secret"
            ));
            e.set_activates_default(true);
            body.add(&e);
            entries.push(e)
        }
        let file = gtk::FileChooserButton::new("Trusted PEM certificate", FileAction::Open);
        if cert {
            body.add(&gtk::Label::new(Some(
                "Optional trusted certificate for this HTTPS server",
            )));
            body.add(&file)
        }
        d.set_widget_name("native");
        classic_responses(&d);
        d.set_default_response(Response::Accept);
        d.show_all();
        let ok = d.run() == Response::Accept;
        let mut args: Vec<_> = entries.iter().map(|e| json!(e.text().as_str())).collect();
        let path = file.filename();
        d.hide();
        d.close();
        if !ok {
            return None;
        }
        if cert {
            let pem = if let Some(path) = path {
                if !path
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() <= 65536)
                {
                    self.status("Choose one PEM file up to 64 KB");
                    return None;
                }
                match std::fs::read_to_string(path) {
                    Ok(p) => p,
                    Err(_) => {
                        self.status("Cannot read PEM file");
                        return None;
                    }
                }
            } else {
                String::new()
            };
            args.push(json!(pem))
        }
        Some(args)
    }
    pub fn login(self: &Rc<Self>) {
        let svc = self.svc();
        if matches!(svc, YT | SP) {
            self.connect_catalog();
            return;
        }
        let fields: &[&str] = match svc {
            1 => &["Server URL", "Username", "Password"],
            2 => &["Server URL", "Plex token"],
            5 => &["OAuth token"],
            6 => &["Email", "Password"],
            _ => return,
        };
        if let Some(args) = self.prompt(
            &format!("Connect to {} · This session", NAMES[svc]),
            fields,
            svc == 1,
        ) {
            if matches!(svc, 1 | 2)
                && args[0]
                    .as_str()
                    .is_some_and(|s| s.to_lowercase().starts_with("http://"))
                && !self.confirm("This server uses unencrypted HTTP. Continue?")
            {
                return;
            }
            self.remote("setLogin", args, "Connecting…", false)
        }
    }
    pub fn open_stream(self: &Rc<Self>) {
        if let Some(v) = self.prompt("Open stream", &["Direct HTTP or HTTPS audio URL"], false) {
            if let Some(t) = Track::stream(v[0].as_str().unwrap_or("")) {
                self.replace(vec![t], None)
            } else {
                self.status("Invalid stream address")
            }
        }
    }
    pub fn save_list(self: &Rc<Self>) {
        let tracks = self.p.borrow().queue.tracks.clone();
        if tracks.is_empty() {
            self.status("Queue is empty");
            return;
        }
        if tracks.iter().any(|t| t.uri.scheme() != "file") {
            if let Some(input) = self.prompt("Save mixed playlist", &["Playlist name"], false) {
                let name = input[0].as_str().unwrap_or("").trim().to_string();
                if name.is_empty() {
                    return;
                }
                let saved: Vec<SavedTrack> = tracks.iter().map(SavedTrack::from_track).collect();
                {
                    let mut cfg = self.cfg.borrow_mut();
                    cfg.mixed_playlists.retain(|m| m.name != name);
                    cfg.mixed_playlists.push(MixedPlaylist {
                        name: name.clone(),
                        tracks: saved,
                    });
                }
                self.save();
                self.status(&format!("Saved mixed playlist: {name}"));
                let svc = self.svc();
                if svc == SP {
                    self.render_sp_sidebar();
                } else {
                    self.service(svc);
                }
            }
            return;
        }
        let Some(path) = pick(&self.windows[2], "Save local playlist (.m3u8)", true) else {
            return;
        };
        let mut lines = String::from("#EXTM3U\n");
        for t in &tracks {
            lines.push_str(t.uri.as_str());
            lines.push('\n')
        }
        if std::fs::write(path, lines).is_err() {
            self.status("Could not save playlist")
        } else {
            self.status("Playlist saved")
        }
    }
    pub fn open_list(self: &Rc<Self>) {
        let Some(path) = pick(&self.windows[2], "Open local playlist", false) else {
            return;
        };
        let Ok(lines) = std::fs::read_to_string(&path) else {
            self.status("Cannot read playlist");
            return;
        };
        let rows = lines
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
            .filter_map(|s| {
                let f = if s.starts_with("file:") {
                    url::Url::parse(s).ok()?.to_file_path().ok()?
                } else {
                    path.parent()?.join(s)
                };
                if f.is_file() {
                    Track::file(&f)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            self.status("No local tracks found");
            return;
        }
        self.replace(rows, None)
    }
    pub(super) fn change_skin(&self, name: &str) {
        match skin::load(name) {
            Ok(mut art) => {
                if !art.contains_key("eqmain") || !art.contains_key("pledit") {
                    if let Ok(fallback) = skin(SKINS[0].1) {
                        for (key, v) in fallback {
                            if !matches!(key.as_str(), "gen" | "genex") {
                                art.entry(key).or_insert(v);
                            }
                        }
                    }
                }
                let regions = skin::load_regions(name);
                {
                    let mut p = self.p.borrow_mut();
                    p.classic = name == "Soranix";
                    p.art = art;
                    p.regions = regions;
                }
                self.cfg.borrow_mut().skin = name.to_owned();
                self.theme()
            }
            Err(msg) => self.status(&msg),
        }
    }
    pub fn skins_menu(self: &Rc<Self>) {
        popup::show(self.skin_items());
    }
    pub fn pick_skin(self: &Rc<Self>) {
        if let Some(path) = pick(&self.windows[0], "Import Winamp skin", false) {
            self.import_skin(&path);
        }
    }
    pub fn startup_file(&self) {
        if let Some(path) = pick(&self.windows[0], "Startup sound", false) {
            self.cfg.borrow_mut().startup = Some(path);
        }
    }
    pub fn import_skin(&self, path: &Path) {
        let a = self;
        let dir = root().join("skins");
        let result = (|| -> Result<(), String> {
            if !path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 20_000_000)
            {
                return Err("Choose a skin up to 20 MB".into());
            }
            let bytes = std::fs::read(&path).map_err(|_| "Cannot read skin")?;
            skin(&bytes)?;
            let name = format!(
                "{}.wsz",
                path.file_stem().unwrap_or_default().to_string_lossy()
            );
            std::fs::create_dir_all(&dir).map_err(|_| "Cannot create skin folder")?;
            let stem = name.trim_end_matches(".wsz");
            let name = (1..10000)
                .map(|i| {
                    if i == 1 {
                        name.clone()
                    } else {
                        format!("{stem} ({i}).wsz")
                    }
                })
                .find(|n| {
                    dir.join(n)
                        .symlink_metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                })
                .ok_or("Choose a different skin name")?;
            soranix_core::storage::write_private_file(&dir.join(&name), &bytes)
                .map_err(|_| "Unable to save skin")?;
            a.change_skin(&name);
            Ok(())
        })();
        if let Err(msg) = result {
            a.status(&msg)
        }
    }
    pub fn presets(self: &Rc<Self>) {
        let mut items: Actions = vec![];
        for (name, gains) in [
            ("Flat", [0.; 11]),
            ("Bass", [-4., 6., 5., 4., 2., 0., 0., 0., 0., 0., 0.]),
            ("Rock", [-3., 4., 3., 1., -2., -3., 0., 2., 3., 4., 5.]),
            ("Vocal", [-3., -3., -2., 0., 2., 3., 4., 3., 1., 0., -1.]),
        ] {
            let a = self.clone();
            items.push((
                name.into(),
                Box::new(move || {
                    let mut p = a.p.borrow_mut();
                    p.gains = gains;
                    p.enabled = true;
                    p.apply();
                    a.remember_eq(&p);
                    a.redraw()
                }),
            ))
        }
        menu(items)
    }
    pub fn song_layout(self: &Rc<Self>, f: &gtk::Fixed) {
        f.set_widget_name("now-panel");
        self.build_now(f);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        self.lyrics_text.set_line_wrap(true);
        self.lyrics_text
            .set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        self.lyrics_text.set_max_width_chars(1);
        self.lyrics_text.set_selectable(true);
        self.lyrics_text.set_justify(gtk::Justification::Center);
        self.lyrics_text.set_widget_name("lyrics");
        scroll.set_policy(gtk::PolicyType::External, gtk::PolicyType::Automatic);
        self.timing.scroll.replace(Some(scroll.vadjustment()));
        scroll.add(&self.lyrics_text);
        put(f, &scroll, 6, 320, 468, 142);
        self.timing_controls(f);
        for (label, name, y) in [(&self.song, "song", 269), (&self.artist, "artist", 295)] {
            label.set_max_width_chars(1);
            label.set_widget_name(name);
            label.set_xalign(0.);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            put(f, label, 9, y, 457, 24);
        }
    }
    pub fn lyrics(self: &Rc<Self>) {
        self.windows[6].show();
        self.windows[6].present();
        self.sync_now();

        let track = self.p.borrow().queue.current().cloned();
        if let Some(t) = track {
            self.update_song(&t);
        }
    }
    pub fn update_song(self: &Rc<Self>, track: &Track) {
        let mut t = track.clone();
        let original = t.clone();
        self.song.set_text(&t.title);
        self.artist
            .set_text(if t.service == YT && ytm::missing_artist(&t) {
                ""
            } else {
                &t.artist
            });
        self.now.picture.take();
        self.cover.queue_draw();
        self.set_lyrics("Loading…");
        let revision = self.timing.revision.get();
        let weak = Rc::downgrade(self);
        let id = self.play_id.get();
        let s = self.services.clone();
        self.services.task(
            async move {
                if let Ok(file) = t.uri.to_file_path() {
                    return tokio::task::spawn_blocking(move || {
                        let tags = soranix_core::local_tags::read_tags(&file, true).ok();
                        let pic = tags.as_ref().and_then(|m| {
                            m.cover
                                .as_ref()
                                .map(|c| c.data.clone())
                                .or_else(|| std::fs::read(&m.folder_cover).ok())
                        });
                        let metadata = tags.as_ref().map(|m| Track {
                            artist: if m.artist.is_empty() {
                                m.album_artist.clone()
                            } else {
                                m.artist.clone()
                            },
                            album: m.album.clone(),
                            title: m.title.clone(),
                            dur: m.dur,
                            ..Track::empty()
                        });
                        let lyrics = std::fs::read_to_string(file.with_extension("lrc"))
                            .ok()
                            .or_else(|| tags.map(|m| m.lyrics))
                            .unwrap_or_default();
                        (lyrics, pic, metadata)
                    })
                    .await
                    .unwrap_or_default();
                }
                let artwork = if matches!(t.service, 1 | 2 | 5 | 6 | YT | SP) {
                    s.cover(&t).await
                } else {
                    None
                };
                if matches!(t.service, YT | SP | 5) {
                    // Older bookmarks may have a play count instead of the artist.
                    let repaired = if t.service == YT && (ytm::missing_artist(&t) || t.dur == 0) {
                        ytm::enrich(std::slice::from_mut(&mut t)).await;
                        (!ytm::missing_artist(&t)).then(|| t.clone())
                    } else {
                        None
                    };
                    let text = lyrics::public_lyrics(&s.client, &t).await;
                    return (text, artwork, repaired);
                }
                if matches!(t.service, 1 | 2) {
                    if let Ok(v) = s.dispatch(t.service, "lyrics", vec![json!(t.id)]).await {
                        return (
                            ["syncedLyrics", "plainLyrics"]
                                .iter()
                                .filter_map(|k| v[*k].as_str())
                                .find(|s| !s.is_empty())
                                .unwrap_or_default()
                                .to_owned(),
                            artwork,
                            None,
                        );
                    }
                }
                (String::new(), artwork, None)
            },
            move |(lyrics, pic, repaired)| {
                if weak.upgrade().is_none_or(|a| a.play_id.get() != id) {
                    return;
                }
                if let Some(a) = weak.upgrade() {
                    let metadata = repaired.as_ref().unwrap_or(&original).clone();
                    if let Some(track) = repaired.filter(|track| track.service == YT) {
                        a.song.set_text(&track.title);
                        a.artist.set_text(&track.artist);
                        {
                            let mut cfg = a.cfg.borrow_mut();
                            ytm::Bookmark::repair(&mut cfg.yt_recent, &track);
                            ytm::Bookmark::repair(&mut cfg.yt_favorites, &track);
                        }
                        let mut p = a.p.borrow_mut();
                        if let Some(i) = p.queue.index() {
                            let current = &mut p.queue.tracks[i];
                            if current.service == YT && current.id == track.id {
                                current.title = track.title;
                                current.artist = track.artist;
                                current.dur = track.dur;
                                current.album = track.album;
                            }
                        }
                    }
                    a.now
                        .picture
                        .replace(pic.and_then(|b| skin::decode(&b, 4096)));
                    a.cover.queue_draw();
                    if a.now.picture.borrow().is_none() {
                        a.missing_cover(metadata);
                    }
                    if a.timing.revision.get() == revision {
                        a.set_lyrics(&lyrics);
                    }
                }
            },
        )
    }
}
