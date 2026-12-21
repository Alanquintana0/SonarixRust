mod artwork;
mod audio;
mod catalog;
mod choose;
mod classic;
mod comments;
mod dock;
mod extras;
mod font;
mod group;
mod integration;
mod library;
mod librespot_player;
mod lyrics;
mod media;
mod now;
mod popup;
mod queue;
mod resize;
mod services;
mod skin;
mod sp_browser;
mod ui;
mod visual;
mod ytm;
use catalog::{SP, YT};
use gstreamer::{self as gst, prelude::*, State};
use gtk::{glib, prelude::*};
use queue::{Queue, Track};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use services::{Services, COLORS, NAMES};
use skin::{skin, SKINS};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use ui::*;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SavedTrack {
    pub service: usize,
    pub id: String,
    pub kind: String,
    pub artist: String,
    pub album: String,
    pub dur: u64,
    pub title: String,
    pub cover: String,
    pub uri: String,
}
impl SavedTrack {
    pub fn from_track(t: &Track) -> Self {
        Self {
            service: t.service,
            id: t.id.clone(),
            kind: t.kind.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            dur: t.dur,
            title: t.title.clone(),
            cover: t.cover.clone(),
            uri: t.uri.to_string(),
        }
    }
    pub fn to_track(&self) -> Option<Track> {
        let uri = url::Url::parse(&self.uri)
            .ok()
            .unwrap_or_else(|| url::Url::parse("about:blank").unwrap());
        Some(Track {
            service: self.service,
            id: self.id.clone(),
            kind: self.kind.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            dur: self.dur,
            title: self.title.clone(),
            cover: self.cover.clone(),
            uri,
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct MixedPlaylist {
    pub name: String,
    pub tracks: Vec<SavedTrack>,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    comments_geometry: Option<(i32, i32, i32, i32)>,
    mini_vis: u8,
    hide_art: bool,
    hide_lyrics: bool,
    lyrics_theme: String,
    covers: bool,
    hide_logo: bool,
    language: usize,
    on_top: bool,
    taskbar: bool,
    notify: bool,
    resume: bool,
    cue: Option<(PathBuf, u64)>,
    discord: bool,
    discord_ids: std::collections::HashMap<usize, String>,
    sink: String,
    startup: Option<PathBuf>,
    radio: bool,
    overlay_lyrics: bool,
    overlay_comments: bool,
    duck: u8,
    #[serde(rename = "close_to_tray")]
    tray: bool,
    hotkeys: bool,
    visual: usize,
    visual_auto: bool,
    allowed: Vec<usize>,
    base_eq: [f64; 11],
    song_eq: std::collections::HashMap<String, [f64; 11]>,
    skin: String,
    volume: f64,
    balance: f32,
    bands: [f64; 10],
    pre: f64,
    enabled: bool,
    auto: bool,
    remaining: bool,
    shuffle: bool,
    repeat: bool,
    service: usize,
    spotify_client_id: String,
    spotify_free: bool,
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
    favorites: Vec<PathBuf>,
    recent: Vec<PathBuf>,
    yt_recent: Vec<ytm::Bookmark>,
    yt_favorites: Vec<ytm::Bookmark>,
    mixed_playlists: Vec<MixedPlaylist>,
    rolled: Vec<usize>,
    sizes: Vec<(i32, i32)>,
    positions: Vec<(i32, i32)>,
    visible: Vec<bool>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            covers: true,
            hide_logo: false,
            language: 0,
            on_top: false,
            taskbar: false,
            notify: false,
            resume: false,
            cue: None,
            discord: false,
            discord_ids: Default::default(),
            sink: String::new(),
            startup: None,
            radio: false,
            comments_geometry: None,
            mini_vis: 0,
            hide_art: false,
            hide_lyrics: false,
            lyrics_theme: "Default".into(),
            overlay_lyrics: false,
            overlay_comments: false,
            duck: 0,
            tray: true,
            hotkeys: false,
            visual: 0,
            visual_auto: false,
            allowed: vec![],
            base_eq: [0.; 11],
            song_eq: Default::default(),
            skin: "Classic".into(),
            volume: 0.7,
            balance: 0.,
            bands: [0.; 10],
            pre: 0.,
            enabled: true,
            auto: false,
            remaining: false,
            shuffle: false,
            repeat: false,
            service: 0,
            spotify_client_id: String::new(),
            spotify_free: true,
            folders: vec![],
            files: vec![],
            favorites: vec![],
            recent: vec![],
            yt_recent: vec![],
            yt_favorites: vec![],
            mixed_playlists: vec![],
            rolled: vec![],
            sizes: vec![],
            positions: vec![],
            visible: vec![],
        }
    }
}
fn root() -> PathBuf {
    #[cfg(windows)]
    if let Some(dir) = std::env::var_os("SORANIX_PORTABLE_DIR").map(PathBuf::from) {
        if dir.is_absolute() {
            return dir.join("Soranix Data");
        }
    }
    glib::user_config_dir().join("soranix-native")
}
fn config() -> PathBuf {
    root().join("settings.json")
}
struct Player {
    mini_vis: u8,
    mono: bool,
    scroll_start: std::time::Instant,
    logo: bool,
    external: Option<media::External>,
    librespot_clock: Option<Arc<std::sync::Mutex<librespot_player::LibrespotClock>>>,
    classic: bool,
    art: skin::Sheets,
    regions: skin::SkinRegion,
    a: audio::Audio,
    queue: Queue,
    vol: f64,
    attenuation: f64,
    balance: f32,
    service: usize,
    remaining: bool,
    shaded: bool,
    eq_visible: bool,
    list_visible: bool,
    enabled: bool,
    auto: bool,
    gains: [f64; 11],
    meter: audio::MiniMeter,
    spectrum: [f32; 36],
    kbps: u32,
    khz: u32,
}
impl Player {
    fn caption(&self) -> String {
        self.queue
            .current()
            .map(Track::label)
            .unwrap_or_else(|| NAMES[self.service].to_uppercase())
    }
    fn apply(&self) {
        let boost = if self.enabled {
            10f64.powf(self.gains[0] / 20.)
        } else {
            1.
        };
        self.a.volume((self.vol * self.attenuation * boost).min(4.));
        if let Some(b) = &self.a.balance {
            b.set_property("panorama", self.balance)
        }
        if let Some(eq) = &self.a.eq {
            for i in 0..10 {
                eq.set_property(
                    &format!("band{i}"),
                    if self.enabled { self.gains[i + 1] } else { 0.0 },
                )
            }
        }
    }
}
struct App {
    group: group::WindowGroup,
    now: now::Now,
    hidden_pos: RefCell<std::collections::HashMap<usize, (i32, i32)>>,
    mini_click: Cell<u32>,
    comments_feed: RefCell<Vec<String>>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    duck_check: Cell<bool>,
    search_queue: Cell<bool>,
    desktop: integration::Desktop,
    mini: RefCell<Option<(Vec<bool>, bool)>>,
    rpc: Arc<soranix_core::discord_rpc::DiscordRpcClient>,
    sharing: Cell<bool>,
    fm: RefCell<Value>,
    fm_now: Cell<bool>,
    fm_sent: Cell<bool>,
    catalog: catalog::Catalog,
    drag: RefCell<Option<dock::Drag>>,
    rolls: RefCell<std::collections::HashMap<usize, (i32, Vec<gtk::Widget>)>>,
    panels: RefCell<std::collections::HashMap<usize, resize::Panel>>,
    library_width: i32,
    playlist_height: i32,
    cover: gtk::DrawingArea,
    song: gtk::Label,
    artist: gtk::Label,
    timing: lyrics::Timing,
    lyrics_text: gtk::Label,
    visual: Cell<usize>,
    fx: RefCell<visual::Visual>,
    p: RefCell<Player>,
    cfg: RefCell<Settings>,
    services: Arc<Services>,
    windows: Vec<gtk::Window>,
    views: Vec<gtk::DrawingArea>,
    css: gtk::CssProvider,
    lib: library::Library,
    playlist: Table,
    next: Table,
    media_serial: Cell<u64>,
    play_id: Cell<u64>,
    play_retry: Cell<u8>,
    progress: RefCell<Option<glib::SourceId>>,
}
impl App {
    fn status(&self, text: &str) {
        self.lib.status.set_text(text);
        self.lib.status.set_tooltip_text(Some(text));
        self.views[0].set_tooltip_text(Some(text))
    }
    fn redraw(&self) {
        for v in &self.views {
            v.queue_draw()
        }
    }
    fn refresh_queue(&self) {
        let p = self.p.borrow();
        self.playlist.fill(&p.queue.tracks);
        self.next.fill_indices(&p.queue.tracks, p.queue.upcoming());
        if let Some(i) = p.queue.index() {
            self.playlist.select(i)
        }
        self.redraw()
    }
    fn toggle(&self, i: usize) {
        let w = &self.windows[i];
        if w.is_visible() {
            w.hide()
        } else {
            w.show();
            w.present()
        }
        let mut p = self.p.borrow_mut();
        p.eq_visible = self.windows[4].is_visible();
        p.list_visible = self.windows[2].is_visible();
        drop(p);
        self.redraw()
    }
    fn replace(self: &Rc<Self>, tracks: Vec<Track>, index: Option<usize>) {
        if tracks.is_empty() {
            return;
        }
        let mut p = self.p.borrow_mut();
        self.search_queue.set(false);
        p.queue.replace(tracks);
        if let Some(i) = index {
            p.queue.select(i)
        }
        drop(p);
        self.play()
    }
    fn advance(self: &Rc<Self>, back: bool, automatic: bool) {
        let more = self.p.borrow_mut().queue.advance(back, automatic);
        if more {
            self.play()
        } else {
            self.stop();
            if automatic && self.search_queue.get() && self.cfg.borrow().radio {
                let Some(t) = self
                    .p
                    .borrow()
                    .queue
                    .current()
                    .cloned()
                    .filter(|t| t.service == YT)
                else {
                    return;
                };
                let generation = self.play_id.get();
                let a = self.clone();
                self.services
                    .task(ytm::related(t.id.clone()), move |result| {
                        if generation != a.play_id.get() || !a.cfg.borrow().radio {
                            return;
                        }
                        let Ok(mut tracks) = result else {
                            a.status("Could not load related songs");
                            return;
                        };
                        let mut p = a.p.borrow_mut();
                        if p.queue.current().map(|v| &v.id) != Some(&t.id)
                            || !p.queue.upcoming().is_empty()
                        {
                            return;
                        }
                        tracks.retain(|v| !p.queue.tracks.iter().any(|w| v.id == w.id));
                        if tracks.is_empty() {
                            return;
                        }
                        let n = p.queue.tracks.len();
                        p.queue.append(tracks);
                        p.queue.select(n);
                        drop(p);
                        a.play()
                    });
            }
        }
    }
    fn stop(&self) {
        self.stop_librespot();
        self.now.stop_video();
        self.fm_now.set(false);
        self.fm_sent.set(false);
        self.play_id.set(self.play_id.get() + 1);
        self.catalog.clear_connect_device();
        let mut p = self.p.borrow_mut();
        p.external = None;
        p.librespot_clock = None;
        let _ = p.a.set(State::Null);
        p.meter = Default::default();
        p.spectrum.fill(0.);
        p.a.wave.lock().unwrap().clear();
        p.scroll_start = std::time::Instant::now();
        p.mono = false;
        p.kbps = 0;
        p.khz = 0;
        drop(p);
        self.discord_update();
        self.update_title();
        if let Some(timer) = self.progress.borrow_mut().take() {
            timer.remove()
        }
        self.redraw()
    }
    fn update_timer(self: &Rc<Self>) {
        if let Some(timer) = self.progress.borrow_mut().take() {
            timer.remove()
        }
        self.discord_update();
        if self.p.borrow().a.state == State::Playing {
            let weak = Rc::downgrade(self);
            self.progress.replace(Some(glib::timeout_add_local(
                Duration::from_millis(250),
                move || {
                    let Some(app) = weak.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    app.update_title();
                    app.fm_update();
                    if app.views[6].is_mapped() || app.cfg.borrow().overlay_lyrics {
                        app.tick_lyrics();
                    }
                    for i in [0, 2] {
                        if app.views[i].is_mapped() {
                            app.views[i].queue_draw()
                        }
                    }
                    glib::ControlFlow::Continue
                },
            )));
        }
        self.redraw()
    }
    fn pause(self: &Rc<Self>) {
        if self.librespot_command("PlayPause", None) {
            return;
        }
        if self.external_command("PlayPause", None) {
            return;
        }
        if self.spotify_web_command("PlayPause", None) {
            return;
        }
        let mut p = self.p.borrow_mut();
        let next = match p.a.state {
            State::Playing => State::Paused,
            State::Paused => State::Playing,
            _ => return,
        };
        if p.a.set(next).is_err() {
            self.status("Cannot change playback state")
        }
        drop(p);
        self.update_timer()
    }
    fn play(self: &Rc<Self>) {
        self.play_retry.set(0);
        if self.cfg.borrow().visual_auto {
            self.cycle_visual(2);
        }
        self.external_command("Pause", None);
        self.stop();
        self.refresh_queue();
        let Some(t) = self.p.borrow().queue.current().cloned() else {
            return;
        };
        self.comments_feed.borrow_mut().clear();
        self.sync_now();
        self.resume_video();
        if self.now.comments.get().is_some_and(|w| w.is_visible()) {
            self.comments(false);
        }
        if matches!(t.service, 5 | YT)
            && self.cfg.borrow().overlay_comments
            && !self.now.comments.get().is_some_and(|w| w.is_visible())
        {
            self.comments(true)
        }
        // Subsonic getSong returns the authoritative tags and cover with the stream.
        if t.service != 1 && (self.windows[6].is_visible() || self.cfg.borrow().overlay_lyrics) {
            self.update_song(&t);
        }
        if t.service == SP {
            self.play_spotify(t);
            return;
        }
        if t.service == 0 {
            self.start(t);
            return;
        }
        self.status("Loading stream…");
        let id = self.play_id.get();
        let app = self.clone();
        let s = self.services.clone();
        self.services.task(
            async move {
                let mut t = t;
                let uri = s.resolve(&mut t).await;
                (t, uri)
            },
            move |(mut t, uri)| {
                if app.play_id.get() != id {
                    return;
                }
                if t.service == 1 {
                    {
                        let mut p = app.p.borrow_mut();
                        if let Some(i) = p.queue.index() {
                            p.queue.tracks[i] = t.clone();
                        }
                    }
                    app.refresh_queue();
                    if app.windows[6].is_visible() || app.cfg.borrow().overlay_lyrics {
                        app.update_song(&t);
                    }
                }
                if let Some(url) = uri {
                    t.uri = url;
                    app.start(t)
                } else {
                    app.status("Stream unavailable. Check your connection or sign in again.")
                }
            },
        )
    }
    fn remember_eq(&self, p: &Player) {
        if !p.auto {
            return;
        }
        if let Some(key) = p.queue.current().and_then(Track::key) {
            self.cfg.borrow_mut().song_eq.insert(key, p.gains);
        }
    }
    fn start(self: &Rc<Self>, t: Track) {
        if self.p.borrow().auto {
            let cfg = self.cfg.borrow();
            let mut p = self.p.borrow_mut();
            p.gains = t
                .key()
                .and_then(|k| cfg.song_eq.get(&k).copied())
                .unwrap_or(cfg.base_eq);
            for v in &mut p.gains {
                *v = v.clamp(-12., 12.)
            }
            p.apply();
        }
        let output = self.cfg.borrow().sink.clone();
        if matches!(
            output.as_str(),
            "" | "autoaudiosink"
                | "alsasink"
                | "pipewiresink"
                | "pulsesink"
                | "wasapi2sink"
                | "wasapisink"
                | "directsoundsink"
                | "osxaudiosink"
        ) {
            let sink = if output.is_empty() {
                None
            } else {
                gst::ElementFactory::make(&output).build().ok()
            };
            self.p.borrow().a.player.set_property("audio-sink", sink);
        }
        if self.p.borrow_mut().a.load(&t).is_err() {
            self.status("Cannot start playback");
            return;
        }
        if t.service == YT {
            let mut c = self.cfg.borrow_mut();
            ytm::Bookmark::update(&mut c.yt_recent, &t, true);
            c.yt_recent.truncate(100);
        }
        let next_yt = {
            let p = self.p.borrow();
            p.queue
                .upcoming()
                .first()
                .and_then(|&i| p.queue.tracks.get(i))
                .filter(|next| next.service == YT && !next.id.is_empty())
                .map(|next| next.id.clone())
        };
        if let Some(next_id) = next_yt {
            self.services.rt.spawn(ytm::prefetch(next_id));
        }
        if let Ok(path) = t.uri.to_file_path() {
            let mut cfg = self.cfg.borrow_mut();
            cfg.recent.retain(|p| p != &path);
            cfg.recent.insert(0, path.clone());
            cfg.recent.truncate(100);
            let id = self.play_id.get();
            let app = self.clone();
            self.services.task(
                async move {
                    tokio::task::spawn_blocking(move || {
                        soranix_core::local_tags::read_tags(&path, false).ok()
                    })
                    .await
                    .ok()
                    .flatten()
                },
                move |tags| {
                    if app.play_id.get() == id {
                        if let Some(tags) = tags {
                            let mut p = app.p.borrow_mut();
                            p.kbps = tags.kbps;
                            p.khz = tags.khz;
                            if let Some(i) = p.queue.index() {
                                let track = &mut p.queue.tracks[i];
                                track.title = tags.title;
                                track.artist = tags.artist;
                                track.album = tags.album;
                                track.dur = tags.dur;
                            }
                            if app.windows[6].is_visible() {
                                if let Some(song) = p.queue.current() {
                                    app.song.set_text(&song.title);
                                    app.artist.set_text(&song.artist);
                                }
                            }
                            drop(p);
                            app.refresh_queue();
                        }
                    }
                },
            );
        }
        self.notify_song(&t);
        self.status(&t.label());
        self.update_timer()
    }
    fn save(&self) {
        let mut cfg = self.cfg.borrow_mut();
        let p = self.p.borrow();
        cfg.mini_vis = p.mini_vis;
        cfg.hide_art = !self.now.media();
        cfg.hide_lyrics = !self.now.lyrics.get();
        cfg.comments_geometry = self.now.geometry.get();
        cfg.visual = self.visual.get();
        cfg.hide_logo = !p.logo;
        if cfg.resume && p.state() != State::Null {
            cfg.cue = p
                .queue
                .current()
                .and_then(|t| Some((t.uri.to_file_path().ok()?, p.time().0)));
        }

        cfg.volume = p.vol;
        cfg.balance = p.balance;
        cfg.repeat = p.queue.repeat;
        cfg.remaining = p.remaining;
        cfg.shuffle = p.queue.shuffle;
        cfg.enabled = p.enabled;
        cfg.auto = p.auto;
        cfg.pre = p.gains[0];
        cfg.bands.copy_from_slice(&p.gains[1..]);
        cfg.service = p.service;
        let rolls = self.rolls.borrow();
        cfg.rolled = rolls.keys().copied().collect();
        cfg.sizes = self
            .views
            .iter()
            .enumerate()
            .map(|(i, v)| {
                (
                    v.width_request(),
                    rolls.get(&i).map_or(v.height_request(), |r| r.0),
                )
            })
            .collect();
        cfg.positions = self
            .windows
            .iter()
            .enumerate()
            .map(|(i, w)| {
                self.hidden_pos
                    .borrow()
                    .get(&i)
                    .copied()
                    .unwrap_or_else(|| w.position())
            })
            .collect();
        cfg.visible = self
            .group
            .visible
            .borrow()
            .clone()
            .unwrap_or_else(|| self.windows.iter().map(|w| w.is_visible()).collect());
        if let Some((visible, rolled)) = self.mini.borrow().as_ref() {
            cfg.visible = visible.clone();
            if !rolled {
                cfg.rolled.retain(|i| *i != 0);
            }
        }
        if let Ok(data) = serde_json::to_vec(&*cfg) {
            if let Err(e) = soranix_core::storage::write_private_file(&config(), &data) {
                eprintln!("Settings: {e}")
            }
        }
    }
    fn exit(&self) {
        self.desktop.api.stop_server();
        self.save();
        self.stop();
        gtk::main_quit()
    }
}
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("GDK_BACKEND").is_none() && std::env::var_os("DISPLAY").is_some() {
        std::env::set_var("GDK_BACKEND", "x11,wayland");
    }
    gtk::init()?;
    gst::init()?;
    let mut cfg: Settings = std::fs::read(config())
        .ok()
        .and_then(|s| serde_json::from_slice(&s).ok())
        .unwrap_or_default();
    cfg.allowed.retain(|i| *i < NAMES.len());
    let art = skin::load(&cfg.skin).or_else(|_| skin(SKINS[0].1))?;
    let regions = skin::load_regions(&cfg.skin);
    let mut queue = Queue::default();
    queue.shuffle = cfg.shuffle;
    queue.repeat = cfg.repeat;
    let mut gains = [0.; 11];
    gains[0] = cfg.pre;
    gains[1..].copy_from_slice(&cfg.bands);
    for v in &mut gains {
        *v = v.clamp(-12., 12.)
    }
    let p = Player {
        mini_vis: cfg.mini_vis % 3,
        mono: false,
        scroll_start: std::time::Instant::now(),
        external: None,
        librespot_clock: None,
        logo: !cfg.hide_logo,
        classic: cfg.skin == "Soranix",
        art,
        regions,
        a: audio::Audio::new(false)?,
        queue,
        attenuation: 1.,
        vol: cfg.volume.clamp(0., 1.),
        balance: cfg.balance.clamp(-1., 1.),
        eq_visible: false,
        list_visible: true,
        service: if cfg.service < NAMES.len() {
            cfg.service
        } else {
            0
        },
        remaining: cfg.remaining,
        shaded: false,
        enabled: cfg.enabled,
        auto: cfg.auto,
        gains,
        meter: Default::default(),
        spectrum: [0.; 36],
        kbps: 0,
        khz: 0,
    };
    p.apply();
    let bus = p.a.player.bus().ok_or("No playback bus")?;
    let css = gtk::CssProvider::new();
    gtk::StyleContext::add_provider_for_screen(
        &gtk::gdk::Screen::default().ok_or("No display")?,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let mut windows = vec![];
    let mut views = vec![];
    let screen = workarea();
    let library_width = (screen.width() - 582).clamp(720, 1030);
    let playlist_height = ((screen.height() - 496).clamp(260, 408) / 2) * 2;
    for (title, w, h) in [
        ("Soranix", 550, 232),
        ("Soranix Up Next", 550, 232),
        ("Soranix Playlist", 550, playlist_height),
        ("Soranix Library", library_width, 470),
        ("Soranix Equalizer", 550, 232),
        ("Soranix Visualizer", 550, 308),
        ("Soranix Now Playing", 480, 500),
    ] {
        let win = gtk::Window::new(gtk::WindowType::Toplevel);
        win.set_title(title);
        if let Some(icon) = skin::decode(include_bytes!("../../assets/icons/icon-64.png"), 128) {
            win.set_icon(Some(&icon));
        }
        win.set_decorated(false);
        win.set_resizable(false);
        win.set_widget_name("native");
        win.set_skip_taskbar_hint(!windows.is_empty());
        let area = gtk::DrawingArea::new();
        area.set_size_request(w, h);
        windows.push(win);
        views.push(area);
    }
    let app = Rc::new(App {
        group: Default::default(),
        now: Default::default(),
        hidden_pos: Default::default(),
        mini_click: Cell::new(0),
        comments_feed: Default::default(),
        duck_check: Cell::new(false),
        search_queue: Cell::new(false),
        desktop: integration::Desktop::new(),
        mini: Default::default(),
        rpc: Arc::new(soranix_core::discord_rpc::DiscordRpcClient::new()),
        sharing: Cell::new(false),
        fm: RefCell::new(Value::Null),
        fm_now: Cell::new(false),
        fm_sent: Cell::new(false),
        catalog: Default::default(),
        drag: Default::default(),
        rolls: Default::default(),
        panels: Default::default(),
        library_width,
        playlist_height,
        visual: Cell::new(cfg.visual % visual::NAMES.len()),
        fx: Default::default(),
        song: gtk::Label::new(Some("Now Playing")),
        artist: gtk::Label::new(None),
        timing: Default::default(),
        lyrics_text: gtk::Label::new(None),
        cover: gtk::DrawingArea::new(),
        services: Services::new(root())?,
        cfg: RefCell::new(cfg),
        p: RefCell::new(p),
        css,
        windows,
        views,
        lib: library::Library::new(),
        playlist: Table::new(false),
        next: Table::new(false),
        media_serial: Cell::new(0),
        play_id: Cell::new(0),
        play_retry: Cell::new(0),
        progress: RefCell::new(None),
    });
    for w in &app.windows {
        w.set_keep_above(app.cfg.borrow().on_top);
    }
    app.setup();
    app.theme();
    app.layout(true);
    app.sync_now();
    app.connect_desktop();
    let a = app.clone();
    let _watch = bus.add_watch_local(move |_, msg| {
        match msg.view() {
            gst::MessageView::Tag(tags) => {
                let list = tags.tags();
                if let Some(rate) = list
                    .get::<gst::tags::Bitrate>()
                    .map(|v| v.get())
                    .or_else(|| list.get::<gst::tags::NominalBitrate>().map(|v| v.get()))
                {
                    a.p.borrow_mut().kbps = rate / 1000;
                }
            }
            gst::MessageView::Eos(_) => a.advance(false, true),
            gst::MessageView::Error(err) => {
                eprintln!("GStreamer playback error: {}", err.error());
                let retry_track = {
                    let p = a.p.borrow();
                    p.queue
                        .current()
                        .filter(|_| a.play_retry.get() < 2)
                        .and_then(|t| {
                            if t.service == YT {
                                Some((t.clone(), t.id.clone()))
                            } else if t.service == SP {
                                a.catalog.ytm_id(&t.id).map(|vid| (t.clone(), vid))
                            } else {
                                None
                            }
                        })
                };
                if let Some((mut track, vid)) = retry_track {
                    let attempt = a.play_retry.get() + 1;
                    a.play_retry.set(attempt);
                    let _ = a.p.borrow_mut().a.set(State::Null);
                    a.status("Retrying stream…");
                    let id = a.play_id.get();
                    let app = a.clone();
                    a.services.task(
                        async move { ytm::stream_fallback(&vid, attempt).await },
                        move |uri| {
                            if app.play_id.get() != id {
                                return;
                            }
                            if let Some(url) = uri {
                                track.uri = url;
                                app.start(track);
                            } else {
                                app.stop();
                                app.status(
                                    "Playback failed. Check your connection and installed codecs.",
                                );
                            }
                        },
                    );
                } else {
                    a.stop();
                    a.status("Playback failed. Check your connection and installed codecs.")
                }
            }
            gst::MessageView::Element(_) => {
                if let Some(s) = msg.structure().filter(|s| s.name() == "spectrum") {
                    if let Ok(m) = s.get::<gst::List>("magnitude") {
                        let mut p = a.p.borrow_mut();
                        let mut db = [-100.; 256];
                        for (v, b) in db.iter_mut().zip(m.iter()) {
                            *v = b.get::<f32>().unwrap_or(-100.)
                        }
                        p.meter.update(&db);
                        for (i, v) in p.spectrum.iter_mut().enumerate() {
                            let max = db[i * 256 / 36..(i + 1) * 256 / 36]
                                .iter()
                                .copied()
                                .fold(-100., f32::max);
                            *v = (max / 60. + 1.).clamp(0., 1.);
                        }
                        if let Some(caps) =
                            p.a.player
                                .property::<Option<gst::Element>>("audio-sink")
                                .and_then(|s| s.static_pad("sink"))
                                .and_then(|pad| pad.current_caps())
                        {
                            if let Some(s) = caps.structure(0) {
                                if let Ok(rate) = s.get::<i32>("rate") {
                                    p.khz = (rate as u32 + 500) / 1000;
                                }
                                p.mono = s.get::<i32>("channels").ok() == Some(1);
                            }
                        }
                        if a.views[0].is_mapped() {
                            a.views[0].queue_draw()
                        }
                        if a.views[5].is_mapped() {
                            a.views[5].queue_draw()
                        }
                    }
                }
            }
            _ => {}
        }
        glib::ControlFlow::Continue
    })?;
    let files: Vec<_> = std::env::args_os()
        .skip(1)
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .filter(|p| p.is_file())
        .collect();
    let svc = app.p.borrow().service;
    let links: Vec<Track> = std::env::args_os()
        .skip(1)
        .filter_map(|s| catalog::link(s.to_str()?))
        .collect();
    if !links.is_empty() {
        app.service(links[0].service);
        app.set_sp_login_visible(false);
        app.lib.request_id();
        app.lib.show(links, "Track links");
    } else if files.is_empty() {
        app.service(svc);
        if app.cfg.borrow().allowed.is_empty() {
            let a = app.clone();
            glib::idle_add_local_once(move || a.choose(true));
        }
    } else {
        app.add_files(files, true)
    }
    let start = app.cfg.borrow().startup.clone();
    if let Some(t) = start.filter(|p| p.is_file()).and_then(|f| Track::file(&f)) {
        let _ = app.p.borrow_mut().a.load(&t);
    }
    gtk::main();
    app.services.clear_session_files();
    Ok(())
}
