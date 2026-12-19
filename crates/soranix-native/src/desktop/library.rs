use super::*;
use soranix_core::local_tags::{is_supported_or_known_ext, read_tags};
use std::collections::HashSet;
pub struct Library {
    tabs: gtk::Box,
    pages: gtk::Stack,
    grid: gtk::FlowBox,
    shelves: RefCell<ytm::Shelves>,
    pub table: Table,
    pub status: gtk::Label,
    heading: gtk::Label,
    count: gtk::Label,
    query: gtk::Entry,
    source: gtk::Button,
    left: gtk::Button,
    right: gtk::Button,
    sort: gtk::Button,
    side: gtk::Box,
    playlist_box: gtk::Box,
    playlist_version: Cell<u64>,
    pub all: RefCell<Vec<Track>>,
    pub rows: RefCell<Vec<Track>>,
    serial: Cell<usize>,
    pending_cover: Cell<bool>,
    requested: RefCell<HashSet<usize>>,
    generation: Cell<u64>,
    sortby: Cell<usize>,
    filter: RefCell<String>,
    next: RefCell<Option<String>>,
    history: RefCell<Vec<Vec<Track>>>,
}
fn label() -> gtk::Label {
    let l = gtk::Label::new(None);
    l.set_xalign(0.);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.set_max_width_chars(1);
    l
}
impl Library {
    pub fn new() -> Self {
        Self {
            tabs: gtk::Box::new(gtk::Orientation::Horizontal, 3),
            pages: gtk::Stack::new(),
            grid: gtk::FlowBox::new(),
            shelves: Default::default(),
            table: Table::new(true),
            playlist_box: gtk::Box::new(gtk::Orientation::Vertical, 0),
            playlist_version: Cell::new(0),
            pending_cover: Cell::new(false),
            requested: RefCell::new(HashSet::new()),
            generation: Cell::new(0),
            status: label(),
            heading: label(),
            count: label(),
            query: gtk::Entry::new(),
            source: gtk::Button::new(),
            left: gtk::Button::new(),
            right: gtk::Button::new(),
            sort: gtk::Button::new(),
            side: gtk::Box::new(gtk::Orientation::Vertical, 0),
            all: Default::default(),
            rows: Default::default(),
            serial: Cell::new(0),
            sortby: Cell::new(0),
            filter: RefCell::new(String::new()),
            next: Default::default(),
            history: Default::default(),
        }
    }
    pub(super) fn is_current(&self, id: usize) -> bool {
        self.serial.get() == id
    }
    pub(super) fn request_id(&self) -> usize {
        let id = self.serial.get() + 1;
        self.serial.set(id);
        id
    }
    pub(super) fn show(&self, rows: Vec<Track>, heading: &str) {
        self.tabs.hide();
        self.pages.set_visible_child_name("rows");
        self.next.take();
        self.requested.borrow_mut().clear();
        self.generation.set(self.generation.get() + 1);
        self.heading.set_text(heading);
        self.count.set_text(&format!(
            "{} {}",
            rows.len(),
            if rows.len() == 1 { "item" } else { "items" }
        ));
        self.table.fill(&rows);
        self.rows.replace(rows);
        if self.rows.borrow().is_empty() {
            self.status.set_text("No results")
        } else {
            self.status.set_text("")
        }
    }
    pub(super) fn replace_link_metadata(&self, t: &Track) {
        if !matches!(self.heading.text().as_str(), "Track link" | "Track links") {
            return;
        }
        let mut rows = self.rows.borrow_mut();
        if let Some(i) = rows.iter().position(|row| row.key() == t.key()) {
            rows[i] = t.clone();
            if let Some(iter) = self.table.model.iter_nth_child(None, i as i32) {
                self.table.model.set(
                    &iter,
                    &[
                        (1, &t.title),
                        (2, &t.artist),
                        (3, &t.album),
                        (4, &duration(t.dur)),
                    ],
                );
            }
        }
    }
    pub(super) fn refresh_covers(&self) {
        self.requested.borrow_mut().clear();
        self.generation.set(self.generation.get() + 1);
        self.table.fill(&self.rows.borrow());
    }
    pub(super) fn clear_cache(&self) {
        self.request_id();
        self.history.borrow_mut().clear();
        self.shelves.borrow_mut().clear();
        self.show(vec![], "Library");
    }
    fn selected(&self) -> Vec<Track> {
        let rows = self.rows.borrow();
        self.table
            .selected()
            .into_iter()
            .filter_map(|i| rows.get(i).cloned())
            .collect()
    }
}
fn metadata(path: &Path) -> Option<Track> {
    let ext = path.extension()?.to_str()?;
    if !is_supported_or_known_ext(&format!(".{ext}")) {
        return None;
    }
    let mut t = Track::file(path)?;
    if let Ok(m) = read_tags(path, false) {
        t.title = m.title;
        t.album = m.album;
        t.artist = m.artist;
        t.dur = m.dur;
    }
    Some(t)
}
fn scan(files: Vec<PathBuf>, folders: Vec<PathBuf>) -> Vec<Track> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    let mut add = |p: PathBuf| {
        if p.is_file() && seen.insert(p.clone()) {
            if let Some(t) = metadata(&p) {
                out.push(t)
            }
        }
    };
    for f in files {
        add(f)
    }
    for d in folders {
        for e in walkdir::WalkDir::new(d).into_iter().flatten() {
            if e.file_type().is_file() {
                add(e.into_path())
            }
        }
    }
    out
}
impl App {
    // Fetch one visible thumbnail at a time. Never attach an old result to a new search.
    fn next_thumbnail(self: &Rc<Self>) {
        let l = &self.lib;
        if !self.cfg.borrow().covers || l.pending_cover.get() || !l.table.tree.is_mapped() {
            return;
        }
        let Some((first, last)) = l.table.tree.visible_range() else {
            return;
        };
        let range = first.indices()[0] as usize..=last.indices()[0] as usize;
        let rows = l.rows.borrow();
        let Some(i) = range.into_iter().find(|&i| {
            rows.get(i)
                .is_some_and(|t| matches!(t.service, 1 | YT) && !t.cover.is_empty())
                && l.requested.borrow_mut().insert(i)
        }) else {
            return;
        };
        let track = rows[i].clone();
        let generation = l.generation.get();
        l.pending_cover.set(true);
        let app = self.clone();
        let service = self.services.clone();
        self.services.task(
            async move {
                let bytes = service.cover(&track).await?;
                tokio::task::spawn_blocking(move || {
                    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                        .with_guessed_format()
                        .ok()?;
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(4096);
                    limits.max_image_height = Some(4096);
                    limits.max_alloc = Some(64 * 1024 * 1024);
                    reader.limits(limits);
                    Some(
                        reader
                            .decode()
                            .ok()?
                            .resize_to_fill(22, 22, image::imageops::FilterType::Triangle)
                            .into_rgb8()
                            .into_raw(),
                    )
                })
                .await
                .ok()?
            },
            move |pixels| {
                let l = &app.lib;
                l.pending_cover.set(false);
                if generation == l.generation.get() {
                    if let (Some(data), Some(iter)) =
                        (pixels, l.table.model.iter_nth_child(None, i as i32))
                    {
                        let pic = gtk::gdk_pixbuf::Pixbuf::from_mut_slice(
                            data,
                            gtk::gdk_pixbuf::Colorspace::Rgb,
                            false,
                            8,
                            22,
                            22,
                            66,
                        );
                        l.table.model.set(&iter, &[(5, &pic)]);
                    }
                }
                app.next_thumbnail();
            },
        );
    }
    pub fn library_layout(self: &Rc<Self>, f: &gtk::Fixed) {
        let l = &self.lib;
        let weak = Rc::downgrade(self);
        l.table.tree.connect_draw(move |_, _| {
            if let Some(a) = weak.upgrade() {
                a.next_thumbnail();
            }
            glib::Propagation::Proceed
        });
        let w = self.library_width;
        let x = if w >= 880 { 255 } else { 212 };
        let side = x - 16;
        l.heading.set_widget_name("heading");
        l.status.set_widget_name("status");
        l.status.set_xalign(1.);
        l.side.set_widget_name("sidebar");
        l.source.set_widget_name("service");
        for b in [&l.left, &l.right, &l.sort] {
            classic_button(b);
        }
        l.query
            .set_placeholder_text(Some("Search songs, artists, albums, playlists..."));
        let header = gtk::Box::new(gtk::Orientation::Vertical, 0);
        header.set_widget_name("sidebar");
        put(f, &header, 6, 31, side, 74);
        put(f, &l.source, 10, 34, side - 10, 21);
        let a = self.clone();
        l.source.connect_clicked(move |_| a.services_menu());
        let a = self.clone();
        put(f, &button("UP", move || a.toggle(1)), 13, 64, 46, 21);
        let a = self.clone();
        put(f, &button("⟳", move || a.reload()), side - 36, 61, 36, 28);
        put(f, &l.left, 65, 64, side - 132, 21);
        put(f, &l.right, side - 64, 64, 24, 21);
        put(f, &l.sort, w - 185, 66, 32, 26);
        let a = self.clone();
        l.left.connect_clicked(move |_| {
            if a.svc() == YT {
                a.yt_discover()
            } else if a.svc() == 0 {
                a.files(true)
            } else if [3, 4].contains(&a.svc()) {
                a.open_stream()
            } else {
                a.login()
            }
        });
        let a = self.clone();
        l.right.connect_clicked(move |_| {
            if a.svc() == 0 {
                a.files(false)
            } else {
                a.services_menu()
            }
        });
        let a = self.clone();
        l.sort.connect_clicked(move |_| {
            let i = (a.lib.sortby.get() + 1) % 4;
            a.lib.sortby.set(i);
            a.sort_rows()
        });
        let nav = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        nav.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        nav.add(&l.side);
        put(f, &nav, 6, 110, side, 354);
        let a = self.clone();
        put(
            f,
            &button("◀", move || {
                let last = a.lib.history.borrow_mut().pop();
                if let Some(rows) = last {
                    a.lib.request_id();
                    a.lib.show(rows, "Library")
                } else {
                    a.reload()
                }
            }),
            x,
            31,
            30,
            27,
        );
        put(f, &l.query, x + 36, 31, w - x - 112, 27);
        let a = self.clone();
        l.query.connect_activate(move |_| a.search("all", false));
        let a = self.clone();
        put(
            f,
            &button("Search", move || a.search("all", false)),
            w - 70,
            31,
            61,
            27,
        );
        let a = self.clone();
        put(
            f,
            &button("?", move || a.search_help()),
            w - 220,
            66,
            28,
            27,
        );
        put(f, &l.heading, x, 64, w - x - 230, 18);
        put(f, &l.count, x, 81, w - x - 230, 17);
        let a = self.clone();
        let download = plain_button("↓", move || a.download());
        download.set_widget_name("download");
        download.set_tooltip_text(Some("Download selected tracks"));
        put(f, &download, w - 149, 66, 30, 27);
        let a = self.clone();
        let now = plain_button("Now Playing", move || a.lyrics());
        now.set_widget_name("now");
        put(f, &now, w - 108, 66, 101, 26);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 3);
        l.tabs.set_widget_name("filters");
        content.pack_start(&l.tabs, false, false, 0);
        let sc = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        sc.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        l.grid.set_selection_mode(gtk::SelectionMode::None);
        l.grid.set_min_children_per_line(1);
        l.grid.set_max_children_per_line(8);
        l.grid.set_valign(gtk::Align::Start);
        l.grid.set_widget_name("covers");
        sc.add(&l.grid);
        l.pages.add_named(&l.table.scroll, "rows");
        l.pages.add_named(&sc, "covers");
        content.pack_start(&l.pages, true, true, 0);
        put(f, &content, x, 101, w - x - 6, 334);
        let a = self.clone();
        put(
            f,
            &button("Play", move || a.use_rows(false)),
            x,
            441,
            54,
            23,
        );
        let a = self.clone();
        put(
            f,
            &button("Enqueue", move || a.use_rows(true)),
            x + 60,
            441,
            83,
            23,
        );
        let a = self.clone();
        put(f, &button("More", move || a.more()), x + 150, 441, 60, 23);
        put(f, &l.status, x + 215, 441, w - x - 236, 23);
        let a = self.clone();
        l.table
            .tree
            .connect_row_activated(move |_, _, _| a.use_rows(false));
        let a = self.clone();
        l.table.tree.connect_button_press_event(move |tree, e| {
            if e.button() == 3 {
                let (x, y) = e.position();
                if let Some((Some(path), _, _, _)) = tree.path_at_pos(x as i32, y as i32) {
                    if !tree.selection().path_is_selected(&path) {
                        tree.selection().unselect_all();
                        tree.selection().select_path(&path)
                    }
                }
                a.more();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        for (i, c) in l.table.tree.columns().iter().enumerate().skip(1) {
            let a = self.clone();
            c.set_clickable(true);
            c.connect_clicked(move |_| {
                a.lib.sortby.set(i - 1);
                a.sort_rows()
            });
        }
    }
    fn sort_rows(&self) {
        let i = self.lib.sortby.get();
        self.lib.sort.set_tooltip_text(Some(&format!(
            "Sort: {} ▾",
            ["Title", "Artist", "Album", "Time"][i]
        )));
        let mut rows = self.lib.rows.borrow_mut();
        rows.sort_by_cached_key(|t| match i {
            0 => t.title.to_lowercase(),
            1 => t.artist.to_lowercase(),
            2 => t.album.to_lowercase(),
            _ => format!("{:014}", t.dur),
        });
        self.lib.requested.borrow_mut().clear();
        self.lib.generation.set(self.lib.generation.get() + 1);
        self.lib.table.fill(&rows)
    }
    pub fn svc(&self) -> usize {
        self.p.borrow().service
    }
    fn clear_playlists(&self) {
        let l = &self.lib;
        l.playlist_version.set(l.playlist_version.get() + 1);
        for child in l.playlist_box.children() {
            l.playlist_box.remove(&child);
        }
    }
    fn load_playlists(self: &Rc<Self>) {
        self.clear_playlists();
        let generation = self.lib.playlist_version.get();
        let services = self.services.clone();
        let a = self.clone();
        self.services.task(
            async move { services.dispatch(1, "playlists", vec![]).await },
            move |result| {
                if generation != a.lib.playlist_version.get() || a.svc() != 1 {
                    return;
                }
                let Ok(Value::Array(rows)) = result else {
                    return;
                };
                for row in rows.iter().take(50) {
                    let (Some(id), Some(name)) = (row["id"].as_str(), row["name"].as_str()) else {
                        continue;
                    };
                    let id = id.to_owned();
                    let title = name.to_owned();
                    let app = a.clone();
                    let b = plain_button(name, move || {
                        app.remote("playlist", vec![json!(id)], &title, false)
                    });
                    b.set_margin_start(15);
                    if let Some(label) = b.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                        label.set_xalign(0.);
                        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                        label.set_max_width_chars(1);
                    }
                    let app = a.clone();
                    b.connect_clicked(move |b| app.mark_active(b));
                    a.lib.playlist_box.pack_start(&b, false, false, 0);
                }
                a.lib.playlist_box.show_all();
            },
        );
    }
    fn mark_active(&self, button: &gtk::Button) {
        for w in self
            .lib
            .side
            .children()
            .into_iter()
            .chain(self.lib.playlist_box.children())
        {
            if w.widget_name() == "active" {
                w.set_widget_name("section");
            }
        }
        button.set_widget_name("active");
    }
    pub fn service(self: &Rc<Self>, svc: usize) {
        self.clear_playlists();
        self.p.borrow_mut().service = svc;
        self.sync_now();
        let l = &self.lib;
        l.history.borrow_mut().clear();
        l.next.take();
        l.query.set_text("");
        l.query
            .set_placeholder_text(Some(if matches!(svc, SP | YT) {
                "Search or paste a track link…"
            } else {
                "Search songs, artists, albums, playlists..."
            }));
        l.source.set_label(NAMES[svc]);
        if let Some(lb) = l
            .source
            .child()
            .and_then(|w| w.downcast::<gtk::Label>().ok())
        {
            lb.set_xalign(0.)
        }
        l.left.set_label(match svc {
            YT => "Discover",
            0 => "Folder",
            3 | 4 => "Stream",
            _ => "Connect",
        });
        l.right.set_label(if svc == 0 { "+" } else { "…" });
        l.right
            .set_tooltip_text(Some(if svc == 0 { "Open files" } else { "Services" }));
        l.sort.set_label("↕");
        l.sort
            .set_tooltip_text(Some("Sort by title, artist, album or time"));
        l.sortby.set(0);
        for child in l.side.children() {
            l.side.remove(&child)
        }
        let mut entries = if svc == 0 {
            vec![
                "Across your services",
                "Favorites",
                "Recent",
                "My music",
                "All songs",
                "Albums",
                "Artists",
                "Folders",
                "Shortcuts",
                "+ Add Soranix downloads",
            ]
        } else {
            vec![
                "Home",
                "Favorites",
                "Songs",
                "Albums",
                "Artists",
                "Playlists",
            ]
        };
        if svc == 1 {
            entries = vec![
                "Find music",
                "Search Navidrome",
                "Discover new music",
                "Your library",
                "Starred songs",
                "Starred albums",
                "Starred artists",
                "Playlists",
                "Account",
            ];
        }
        if svc == 2 {
            entries.push("Music libraries")
        }
        if matches!(svc, 3 | 4 | 6) {
            entries.retain(|e| !matches!(*e, "Albums" | "Artists"))
        }
        if svc == 3 {
            entries.retain(|e| *e != "Playlists")
        }
        if svc != 0 && ![3, 4].contains(&svc) {
            entries.push("Sign out")
        }
        if svc == YT {
            entries = vec![
                "Across your services",
                "Favorites",
                "Recent",
                "Find music",
                "Search YouTube Music",
                "Discover new music",
                "Your library",
                "Open track link…",
                "Skins",
                "Settings",
            ];
        } else if svc == SP {
            entries = vec![
                "Find music",
                "Search catalog",
                "Open track link…",
                "Open player",
                "Search in player",
            ];
            if svc == SP {
                entries.extend(["Your library", "Liked Songs"]);
            }
            entries.extend(["Account", "Connect…", "Disconnect", "Skins", "Settings"]);
        } else {
            entries.extend(["Open stream", "Skins", "Settings"]);
        }
        for entry in entries {
            if matches!(
                entry,
                "Across your services"
                    | "My music"
                    | "Shortcuts"
                    | "Find music"
                    | "Your library"
                    | "Account"
            ) {
                let h = gtk::Label::new(Some(entry));
                h.set_xalign(0.);
                h.set_margin_start(6);
                h.set_margin_top(6);
                h.set_widget_name("status");
                l.side.pack_start(&h, false, false, 0);
                continue;
            }
            let a = self.clone();
            let b = plain_button(entry, move || a.browse(entry));
            if matches!(entry, "All songs" | "Home" | "Discover new music") {
                b.set_widget_name("active")
            }
            let a = self.clone();
            b.connect_clicked(move |button| a.mark_active(button));
            b.set_halign(gtk::Align::Fill);
            if let Some(label) = b.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                label.set_xalign(0.);
            }
            l.side.pack_start(&b, false, false, 0);
            if svc == 1 && entry == "Playlists" {
                l.side.pack_start(&l.playlist_box, false, false, 0);
            }
        }
        if svc == 0 && l.all.borrow().is_empty() {
            self.lib.show(vec![], "All songs");
        }
        l.side.show_all();
        self.theme();
        self.reload()
    }
    pub(super) fn browse(self: &Rc<Self>, name: &'static str) {
        match name {
            "Search YouTube Music" | "Search Navidrome" => {
                self.lib.query.grab_focus();
                self.lib.query.select_region(0, -1);
            }
            "Discover new music" if self.svc() == YT => self.yt_discover(),
            "Discover new music" => self.remote("home", vec![], name, false),
            "Starred songs" => self.remote("liked", vec![], name, false),
            "Starred albums" | "Starred artists" => self.remote("starredMore", vec![], name, false),
            "Search catalog" => {
                self.lib.query.grab_focus();
                self.lib.query.select_region(0, -1);
            }
            "Open track link…" => self.prompt_link(),
            "Connect…" => self.connect_catalog(),
            "Disconnect" => {
                self.disconnect_catalog();
                self.reload();
            }
            "Liked Songs" => self.catalog_search(String::new(), true),
            "Open player" | "Search in player" => {
                let spotify = self.svc() == SP;
                let mut url = url::Url::parse(if spotify {
                    "https://open.spotify.com/"
                } else {
                    "https://music.youtube.com/"
                })
                .unwrap();
                if name == "Search in player" {
                    let q = self.lib.query.text();
                    if q.trim().is_empty() {
                        self.status("Type a search first");
                        self.lib.query.grab_focus();
                        return;
                    }
                    url.set_path("/search");
                    if spotify {
                        url.path_segments_mut().unwrap().push(q.trim());
                    } else {
                        url.query_pairs_mut().append_pair("q", q.trim());
                    }
                }
                if !catalog::open(url.as_str()) {
                    self.status("Could not open the external player");
                }
            }
            "Open stream" => self.open_stream(),
            "Settings" => self.settings_menu(),
            "Skins" => self.skins_menu(),
            "+ Add Soranix downloads" => {
                if let Some(dir) = glib::user_special_dir(glib::UserDirectory::Downloads) {
                    self.add_folder(dir)
                }
            }
            "Sign out" => {
                self.stop();
                self.remote("logout", vec![], "Signed out", false)
            }
            "Music libraries" => self.select_remote("sections", vec![]),
            "Playlists" => self.remote("playlists", vec![], name, false),
            "Favorites" | "Recent" if self.svc() == YT => {
                let c = self.cfg.borrow();
                let list = if name == "Favorites" {
                    &c.yt_favorites
                } else {
                    &c.yt_recent
                };
                let rows = list.iter().filter_map(ytm::Bookmark::track).collect();
                drop(c);
                self.lib.show(rows, name)
            }
            "Favorites" if self.svc() != 0 => self.remote("liked", vec![], name, false),
            "Home" => self.reload(),
            "Recent" | "Favorites" => {
                let cfg = self.cfg.borrow();
                let paths = if name == "Recent" {
                    &cfg.recent
                } else {
                    &cfg.favorites
                };
                let all = self.lib.all.borrow();
                self.lib.show(
                    paths
                        .iter()
                        .filter_map(|p| {
                            all.iter()
                                .find(|t| t.uri.to_file_path().ok().as_ref() == Some(p))
                                .cloned()
                        })
                        .collect(),
                    name,
                )
            }
            "Albums" | "Artists" | "Folders" if self.svc() == 0 => {
                let mut seen = HashSet::new();
                let mut rows = vec![];
                for t in self.lib.all.borrow().iter() {
                    let group = group(t, name);
                    if !group.is_empty() && seen.insert(group.clone()) {
                        rows.push(Track {
                            title: group,
                            kind: name.into(),
                            ..Track::empty()
                        })
                    }
                }
                self.lib.show(rows, name);
                self.sort_rows()
            }
            "Albums" => self.search("albums", false),
            "Artists" => self.search("artists", false),
            _ => self.search("all", false),
        }
    }
    pub fn prompt_link(self: &Rc<Self>) {
        if let Some(v) = self.prompt(
            "Open track link",
            &["YouTube Music or Spotify track URL"],
            false,
        ) {
            let Some(t) = catalog::link(v[0].as_str().unwrap_or("")) else {
                self.status("Invalid track link");
                return;
            };
            self.show_link(t);
        }
    }
    pub fn show_link(self: &Rc<Self>, t: Track) {
        if t.service != self.svc() {
            self.service(t.service);
        }
        self.lib.request_id();
        self.lib.show(vec![t], "Track link");
        self.lib.table.select(0);
    }
    pub fn reload(self: &Rc<Self>) {
        self.lib.history.borrow_mut().clear();
        self.lib.next.take();
        if self.svc() == YT {
            self.yt_discover();
            return;
        }
        if self.svc() == SP {
            self.lib.request_id();
            self.lib.show(vec![], NAMES[self.svc()]);
            self.lib
                .count
                .set_text("Playback opens in an external player");
            self.status("Paste a track link or connect for catalog search");
            return;
        }
        if self.svc() != 0 {
            self.remote("home", vec![], "Home", false);
            return;
        }
        let cfg = self.cfg.borrow();
        let paths = cfg.files.clone();
        let folders = cfg.folders.clone();
        drop(cfg);
        let id = self.lib.request_id();
        let a = self.clone();
        self.services.task(
            async move {
                tokio::task::spawn_blocking(move || scan(paths, folders))
                    .await
                    .unwrap_or_default()
            },
            move |tracks| {
                if a.lib.serial.get() != id {
                    return;
                }
                a.lib.all.replace(tracks);
                a.search("all", false);
                if a.lib.all.borrow().is_empty() {
                    a.status("No local music yet. Open a folder or files to start.")
                }
            },
        );
    }
    fn search(self: &Rc<Self>, filter: &str, more: bool) {
        let q = self.lib.query.text().trim().to_owned();
        if let Some(t) = catalog::link(&q) {
            self.show_link(t);
            return;
        }
        if matches!(self.svc(), SP | YT) {
            if q.is_empty() {
                self.reload()
            } else if q.contains("://") || q.starts_with("spotify:") {
                self.status("Expected a YouTube Music or Spotify track link")
            } else {
                if self.svc() == YT {
                    let k = if more {
                        self.lib.filter.borrow().parse().unwrap_or(0)
                    } else {
                        0
                    };
                    self.yt_find(q, k, more)
                } else {
                    self.catalog_search(q, false)
                }
            }
            return;
        }
        if self.svc() == 0 {
            let q = q.to_lowercase();
            let rows = self
                .lib
                .all
                .borrow()
                .iter()
                .filter(|t| {
                    format!("{} {}", t.label(), t.album)
                        .to_lowercase()
                        .contains(&q)
                })
                .cloned()
                .collect();
            self.lib.show(
                rows,
                if q.is_empty() {
                    "All songs"
                } else {
                    "Search results"
                },
            );
            self.sort_rows()
        } else if q.is_empty() {
            self.reload()
        } else {
            if !more {
                self.lib.filter.replace(filter.to_string());
            }
            let next = if more { self.lib.next.take() } else { None };
            let filter = self.lib.filter.borrow().clone();
            self.remote(
                "findPage",
                vec![json!(q), json!(filter), json!(next)],
                "Search",
                more,
            )
        }
    }
    pub fn remote(self: &Rc<Self>, op: &'static str, args: Vec<Value>, name: &str, append: bool) {
        let svc = self.svc();
        let s = self.services.clone();
        let a = self.clone();
        let id = self.lib.request_id();
        let name = name.to_string();
        if !append {
            self.lib.next.take();
            self.lib.show(vec![], &name)
        }
        self.status("Loading…");
        self.services.task(
            async move { s.dispatch(svc, op, args).await },
            move |result| {
                if id != a.lib.serial.get() {
                    return;
                }
                match result {
                    Ok(_)
                        if matches!(
                            op,
                            "setLogin"
                                | "like"
                                | "unlike"
                                | "setSection"
                                | "newPlaylist"
                                | "addToPlaylist"
                        ) =>
                    {
                        a.reload()
                    }
                    Ok(v) => {
                        let mut rows = if append { a.lib.rows.take() } else { vec![] };
                        let data = if op == "starredMore" {
                            &v[if name == "Starred albums" {
                                "albums"
                            } else {
                                "artists"
                            }]
                        } else {
                            &v
                        };
                        rows.extend(services::items(svc, data));

                        if svc == 1 && op == "home" {
                            a.load_playlists();
                        }
                        let count = rows.len();
                        a.lib.show(rows, &name);
                        a.lib.next.replace(v["next"].as_str().map(String::from));
                        if svc == 1 && op != "logout" {
                            a.lib.count.set_text("Navidrome");
                            a.status(&format!("{count} items"));
                        }
                        if op == "logout" {
                            a.clear_playlists();
                            a.status("Signed out")
                        }
                    }
                    Err(e) => {
                        let msg = match e {
                            soranix_core::error::CoreError::Auth(_) => {
                                "Check your login using Connect."
                            }
                            soranix_core::error::CoreError::Validation(ref msg)
                                if op == "setLogin" =>
                            {
                                msg
                            }
                            soranix_core::error::CoreError::Upstream(ref msg)
                                if msg.contains("certificate") =>
                            {
                                "The server certificate was rejected. Check its name and CA."
                            }
                            _ => "Unable to load. Check the server, credentials and network.",
                        };
                        a.status(msg)
                    }
                }
            },
        )
    }
    pub fn use_rows(self: &Rc<Self>, enqueue: bool) {
        let mut rows = self.lib.selected();
        if rows.is_empty() {
            rows = self.lib.rows.borrow().clone()
        }
        let Some(t) = rows.first() else { return };
        if t.kind != "track" {
            self.lib
                .history
                .borrow_mut()
                .push(self.lib.rows.borrow().clone());
            if t.service == YT {
                self.yt_browse(t);
                return;
            }
            if t.service == 0 {
                let tracks = self
                    .lib
                    .all
                    .borrow()
                    .iter()
                    .filter(|x| group(x, &t.kind) == t.title)
                    .cloned()
                    .collect();
                self.lib.show(tracks, &t.title)
            } else {
                let op = match t.kind.as_str() {
                    "album" => "album",
                    "artist" => "artist",
                    _ => "playlist",
                };
                if t.service == 6
                    && t.id.starts_with("new:")
                    && !self.confirm("Create this Pandora station?")
                {
                    return;
                }
                self.remote(op, vec![json!(t.id)], &t.title, false)
            }
            return;
        }
        let searched = self.svc() == YT && self.lib.heading.text().starts_with("Search: ");
        rows.retain(|t| t.kind == "track");
        if enqueue {
            self.p.borrow_mut().queue.append(rows);
            self.refresh_queue();
            self.status("Added to queue")
        } else if rows.len() == 1 {
            let index = self.lib.table.selected().first().copied().unwrap_or(0);
            let all = self.lib.rows.borrow().clone();
            let i = all.iter().take(index).filter(|t| t.kind == "track").count();
            self.replace(
                all.iter().filter(|t| t.kind == "track").cloned().collect(),
                Some(i),
            )
        } else {
            self.replace(rows, None)
        }
        if !enqueue {
            self.search_queue.set(searched)
        }
    }
    fn more(self: &Rc<Self>) {
        let mut items: Actions = vec![];
        if self.lib.next.borrow().is_some() {
            let a = self.clone();
            items.push(("Load more".into(), Box::new(move || a.search("all", true))))
        }
        let a = self.clone();
        items.push(("Play".into(), Box::new(move || a.use_rows(false))));
        let a = self.clone();
        items.push(("Add to queue".into(), Box::new(move || a.use_rows(true))));
        if self.svc() == SP {
            menu(items);
            return;
        }
        for on in [true, false] {
            let a = self.clone();
            items.push((
                (if on {
                    "Add to favorites"
                } else {
                    "Remove from favorites"
                })
                .into(),
                Box::new(move || {
                    let tracks = a.lib.selected();
                    if tracks.is_empty() {
                        return;
                    }
                    if a.svc() == YT {
                        let mut cfg = a.cfg.borrow_mut();
                        for t in &tracks {
                            ytm::Bookmark::update(&mut cfg.yt_favorites, t, on)
                        }
                        drop(cfg);
                        if a.lib.heading.text() == "Favorites" {
                            a.browse("Favorites")
                        }
                        a.status("Local favorites updated");
                    } else if a.svc() == 0 {
                        let mut cfg = a.cfg.borrow_mut();
                        for path in tracks.iter().filter_map(|t| t.uri.to_file_path().ok()) {
                            cfg.favorites.retain(|p| p != &path);
                            if on {
                                cfg.favorites.push(path)
                            }
                        }
                        a.status("Favorites updated")
                    } else {
                        a.remote(
                            if on { "like" } else { "unlike" },
                            vec![json!(tracks.iter().map(|t| &t.id).collect::<Vec<_>>())],
                            "Favorites",
                            false,
                        )
                    }
                }),
            ))
        }
        if matches!(self.svc(), 1 | 2 | 5) {
            let a = self.clone();
            items.push((
                "Create playlist from selection…".into(),
                Box::new(move || {
                    let ids = a.selected_ids();
                    if ids.is_empty() {
                        a.status("Select at least one track");
                        return;
                    }
                    if let Some(input) = a.prompt("New playlist", &["Playlist name"], false) {
                        if input[0].as_str().is_some_and(|s| !s.trim().is_empty()) {
                            a.remote(
                                "newPlaylist",
                                vec![input[0].clone(), json!(ids)],
                                "New playlist",
                                false,
                            )
                        }
                    }
                }),
            ));
            let a = self.clone();
            items.push((
                "Add to playlist…".into(),
                Box::new(move || {
                    let ids = a.selected_ids();
                    if ids.is_empty() {
                        a.status("Select at least one track");
                        return;
                    }
                    a.select_remote("playlists", ids)
                }),
            ));
        }
        if matches!(self.svc(), 1 | 2) {
            let a = self.clone();
            items.push((
                "Download selected tracks…".into(),
                Box::new(move || a.download()),
            ));
        }
        let a = self.clone();
        items.push(("Player menu".into(), Box::new(move || a.menu())));
        menu(items)
    }
    fn selected_ids(&self) -> Vec<String> {
        self.lib
            .selected()
            .into_iter()
            .filter(|t| t.kind == "track")
            .map(|t| t.id)
            .collect()
    }
    fn select_remote(self: &Rc<Self>, op: &'static str, ids: Vec<String>) {
        let s = self.services.clone();
        let a = self.clone();
        let svc = self.svc();
        self.services.task(
            async move { s.dispatch(svc, op, vec![]).await },
            move |res| {
                if a.svc() != svc {
                    return;
                }
                let Ok(Value::Array(rows)) = res else {
                    a.status("Could not load lists");
                    return;
                };
                let mut items: Actions = vec![];
                for row in rows {
                    if op == "playlists" && row["own"].as_bool() == Some(false) {
                        continue;
                    }
                    let Some(id) = row["id"].as_str().map(String::from) else {
                        continue;
                    };
                    let name = row["title"]
                        .as_str()
                        .or_else(|| row["name"].as_str())
                        .unwrap_or(&id)
                        .to_string();
                    let app = a.clone();
                    let ids = ids.clone();
                    items.push((
                        name,
                        Box::new(move || {
                            if app.svc() != svc {
                                return;
                            }
                            if op == "sections" {
                                app.remote("setSection", vec![json!(id)], "Music library", false)
                            } else {
                                app.remote(
                                    "addToPlaylist",
                                    vec![json!(id), json!(ids)],
                                    "Playlist",
                                    false,
                                )
                            }
                        }),
                    ));
                }
                if items.is_empty() {
                    a.status("No editable lists available")
                } else {
                    menu(items)
                }
            },
        );
    }
    fn download(self: &Rc<Self>) {
        if matches!(self.svc(), SP | YT) {
            self.status("Downloads are unavailable for this service");
            return;
        }
        let tracks = self
            .lib
            .selected()
            .into_iter()
            .filter(|t| t.kind == "track")
            .collect::<Vec<_>>();
        if tracks.is_empty() {
            self.status("Select tracks first");
            return;
        }
        let d = gtk::FileChooserDialog::new(
            Some("Download to folder"),
            Some(&self.windows[3]),
            gtk::FileChooserAction::SelectFolder,
        );
        d.add_buttons(&[
            ("Cancel", gtk::ResponseType::Cancel),
            ("Download", gtk::ResponseType::Accept),
        ]);
        let folder = if d.run() == gtk::ResponseType::Accept {
            d.filename()
        } else {
            None
        };
        d.close();
        let Some(folder) = folder else { return };
        let s = self.services.clone();
        let a = self.clone();
        let total = tracks.len();
        self.status("Downloading…");
        self.services.task(
            async move {
                let mut count = 0;
                for t in tracks {
                    if s.download(&t, folder.clone()).await.is_some() {
                        count += 1
                    }
                }
                count
            },
            move |n| {
                a.status(&format!(
                    "Downloaded {n} of {total}. Existing files are skipped."
                ))
            },
        );
    }
    pub fn files(self: &Rc<Self>, folder: bool) {
        let d = gtk::FileChooserDialog::new(
            Some("Open music"),
            Some(&self.windows[3]),
            if folder {
                gtk::FileChooserAction::SelectFolder
            } else {
                gtk::FileChooserAction::Open
            },
        );
        d.set_select_multiple(!folder);
        d.add_buttons(&[
            ("Cancel", gtk::ResponseType::Cancel),
            ("Open", gtk::ResponseType::Accept),
        ]);
        if d.run() == gtk::ResponseType::Accept {
            if folder {
                if let Some(path) = d.filename() {
                    self.add_folder(path)
                }
            } else {
                self.add_files(d.filenames(), true)
            }
        }
        d.close()
    }
    pub fn add_folder(self: &Rc<Self>, path: PathBuf) {
        let mut c = self.cfg.borrow_mut();
        if !c.folders.contains(&path) {
            c.folders.push(path)
        }
        drop(c);
        self.service(0)
    }
    pub fn add_files(self: &Rc<Self>, files: Vec<PathBuf>, play: bool) {
        let files: Vec<_> = files
            .into_iter()
            .filter(|path| {
                path.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| is_supported_or_known_ext(&format!(".{ext}")))
            })
            .collect();
        if files.is_empty() {
            self.status("No supported audio files selected");
            return;
        }
        let mut c = self.cfg.borrow_mut();
        for path in &files {
            if !c.files.contains(path) {
                c.files.push(path.clone())
            }
        }
        drop(c);
        self.service(0);
        if play {
            self.replace(files.iter().filter_map(|f| Track::file(f)).collect(), None)
        }
    }
}
fn group(t: &Track, name: &str) -> String {
    match name {
        "Albums" => t.album.clone(),
        "Artists" => t.artist.clone(),
        _ => t
            .uri
            .to_file_path()
            .ok()
            .and_then(|p| p.parent().map(|d| d.display().to_string()))
            .unwrap_or_default(),
    }
}

impl App {
    fn yt_tabs(self: &Rc<Self>, labels: Vec<String>, active: usize, discover: bool) {
        let l = &self.lib;
        for child in l.tabs.children() {
            l.tabs.remove(&child);
        }
        for (i, name) in labels.iter().enumerate() {
            let a = self.clone();
            let b = button(name, move || {
                if discover {
                    a.show_shelf(i)
                } else {
                    let q = a.lib.query.text().to_string();
                    a.yt_find(q, i, false)
                }
            });
            if i == active {
                b.set_widget_name("active");
            }
            l.tabs.pack_start(&b, false, false, 0);
        }
        l.tabs.show_all();
    }
    fn yt_discover(self: &Rc<Self>) {
        let id = self.lib.request_id();
        self.lib.show(vec![], "Discover new music");
        self.status("Loading YouTube Music…");
        self.lib.shelves.borrow_mut().clear();
        let a = self.clone();
        self.services.task(ytm::discover(), move |result| {
            if !a.lib.is_current(id) {
                return;
            }
            match result {
                Ok(list) => {
                    a.lib.shelves.replace(list);
                    a.show_shelf(0);
                }
                Err(e) => a.status(e),
            }
        });
    }
    fn show_shelf(self: &Rc<Self>, index: usize) {
        let l = &self.lib;
        let shelves = l.shelves.borrow();
        let Some((_, rows)) = shelves.get(index) else {
            return;
        };
        let id = l.request_id();
        l.show(rows.clone(), "Discover new music");
        l.count.set_text("YouTube Music");
        self.status(&format!("{} items", rows.len()));
        self.yt_tabs(shelves.iter().map(|s| s.0.clone()).collect(), index, true);
        for child in l.grid.children() {
            l.grid.remove(&child);
        }
        let mut covers = vec![];
        for (i, t) in rows.iter().enumerate() {
            let a = self.clone();
            let b = gtk::Button::new();
            b.connect_clicked(move |_| {
                a.lib.table.select(i);
                a.use_rows(false)
            });
            b.set_widget_name("card");
            b.set_tooltip_text(Some(&t.label()));
            let box_ = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let art = gtk::Image::new();
            art.set_size_request(142, 142);
            box_.add(&art);
            for (value, name) in [(&t.title, "card-title"), (&t.artist, "card-sub")] {
                let lb = label();
                lb.set_widget_name(name);
                lb.set_size_request(142, 16);
                lb.set_text(value);
                box_.add(&lb);
            }
            b.add(&box_);
            l.grid.insert(&b, -1);
            if !t.cover.is_empty() {
                covers.push((art.downgrade(), t.clone()));
            }
        }
        l.grid.show_all();
        l.pages.set_visible_child_name("covers");
        covers.reverse();
        self.load_cards(id, covers);
    }
    fn load_cards(self: &Rc<Self>, id: usize, mut todo: Vec<(glib::WeakRef<gtk::Image>, Track)>) {
        if !self.lib.is_current(id) {
            return;
        }
        let Some((image, t)) = todo.pop() else { return };
        let a = self.clone();
        let service = self.services.clone();
        self.services.task(
            async move {
                let bytes = service.cover(&t).await?;
                tokio::task::spawn_blocking(move || {
                    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                        .with_guessed_format()
                        .ok()?;
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(4096);
                    limits.max_image_height = Some(4096);
                    limits.max_alloc = Some(64 * 1024 * 1024);
                    reader.limits(limits);
                    Some(
                        reader
                            .decode()
                            .ok()?
                            .resize_to_fill(142, 142, image::imageops::FilterType::Triangle)
                            .into_rgb8()
                            .into_raw(),
                    )
                })
                .await
                .ok()?
            },
            move |data| {
                if !a.lib.is_current(id) {
                    return;
                }
                if let (Some(pic), Some(data)) = (image.upgrade(), data) {
                    let pix = gtk::gdk_pixbuf::Pixbuf::from_mut_slice(
                        data,
                        gtk::gdk_pixbuf::Colorspace::Rgb,
                        false,
                        8,
                        142,
                        142,
                        426,
                    );
                    pic.set_from_pixbuf(Some(&pix));
                }
                a.load_cards(id, todo);
            },
        );
    }
    fn yt_find(self: &Rc<Self>, q: String, filter: usize, append: bool) {
        let l = &self.lib;
        let id = l.request_id();
        let heading = format!("Search: {q}");
        let next = if append {
            l.next.take()
        } else {
            l.show(vec![], &heading);
            None
        };
        l.filter.replace(filter.to_string());
        self.yt_tabs(
            ytm::FILTERS.iter().map(|(s, _)| s.to_string()).collect(),
            filter,
            false,
        );
        self.status("Searching YouTube Music…");
        for child in l.side.children() {
            if let Ok(b) = child.downcast::<gtk::Button>() {
                if b.label().as_deref() == Some("Search YouTube Music") {
                    self.mark_active(&b);
                }
            }
        }
        let a = self.clone();
        self.services
            .task(ytm::search(q, filter, next), move |result| {
                if !a.lib.is_current(id) {
                    return;
                }
                match result {
                    Ok((mut rows, next)) => {
                        if append {
                            let mut old = a.lib.rows.take();
                            old.append(&mut rows);
                            rows = old;
                        }
                        let count = rows.len();
                        a.lib.show(rows, &heading);
                        a.lib.next.replace(next);
                        a.lib.count.set_text("YouTube Music");
                        a.yt_tabs(
                            ytm::FILTERS.iter().map(|(s, _)| s.to_string()).collect(),
                            filter,
                            false,
                        );
                        a.status(&format!("{count} items"));
                    }
                    Err(e) => a.status(e),
                }
            });
    }
    fn yt_browse(self: &Rc<Self>, track: &Track) {
        let id = self.lib.request_id();
        let title = track.title.clone();
        self.lib.show(vec![], &title);
        self.status("Loading…");
        let a = self.clone();
        self.services.task(ytm::browse(track.id.clone()), move |r| {
            if !a.lib.is_current(id) {
                return;
            }
            match r {
                Ok(rows) => a.lib.show(rows, &title),
                Err(e) => a.status(e),
            }
        });
    }
    fn search_help(self: &Rc<Self>) {
        let mut entries: Actions = vec![];
        for (label, term) in [
            ("Only this artist", "artist:\"Nas\""),
            ("Only this album", "album:\"Illmatic\""),
            ("Only this song title", "track:\"One Love\""),
            ("A year", "year:1994"),
            ("Some years", "year:1990-1999"),
        ] {
            let a = self.clone();
            entries.push((
                format!("{label}: {term}"),
                Box::new(move || {
                    a.lib.query.set_text(term);
                    a.lib.query.grab_focus();
                    a.lib.query.select_region(0, -1);
                }),
            ));
        }
        menu(entries)
    }
}
