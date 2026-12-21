use super::*;
use soranix_core::local_tags::{is_supported_or_known_ext, read_tags};
use std::collections::HashSet;
pub struct SpotifyLogin {
    pub(super) scroll: gtk::ScrolledWindow,
    tab_free: gtk::Button,
    tab_prem: gtk::Button,
    pane_free: gtk::Box,
    pane_prem: gtk::Box,
    free_btn: gtk::Button,
    free_cancel: gtk::Button,
    dc_toggle: gtk::Button,
    dc_box: gtk::Box,
    dc_entry: gtk::Entry,
    dc_connect: gtk::Button,
    prem_direct_btn: gtk::Button,
    cid_toggle: gtk::Button,
    cid_box: gtk::Box,
    cid_entry: gtk::Entry,
    prem_btn: gtk::Button,
    err: gtk::Label,
    pub(super) visible: Cell<bool>,
    free_tab: Cell<bool>,
    dc_shown: Cell<bool>,
    cid_shown: Cell<bool>,
}
impl SpotifyLogin {
    fn new() -> Self {
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_widget_name("sp-login-scroll");
        scroll.set_no_show_all(true);

        let tab_free = gtk::Button::with_label("Spotify Free (YouTube audio)");
        let tab_prem = gtk::Button::with_label("Spotify Premium (Direct)");
        let pane_free = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let pane_prem = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let free_btn = gtk::Button::with_label("Sign in with Spotify Free");
        free_btn.set_widget_name("sp-free-btn");
        free_btn.set_halign(gtk::Align::Start);

        let free_cancel = gtk::Button::with_label("Cancel");
        free_cancel.set_widget_name("sp-copy-btn");
        free_cancel.set_halign(gtk::Align::Start);
        free_cancel.set_no_show_all(true);

        let dc_toggle = gtk::Button::with_label("Or paste sp_dc cookie manually");
        dc_toggle.set_widget_name("sp-login-link");
        dc_toggle.set_relief(gtk::ReliefStyle::None);
        dc_toggle.set_halign(gtk::Align::Start);

        let dc_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        dc_box.set_no_show_all(true);
        let dc_entry = gtk::Entry::new();
        dc_entry.set_widget_name("sp-dc-entry");
        dc_entry.set_placeholder_text(Some("Paste sp_dc cookie value"));
        dc_entry.set_visibility(false);
        dc_entry.set_hexpand(true);
        let dc_connect = gtk::Button::with_label("Connect");
        dc_connect.set_widget_name("sp-dc-connect");

        let prem_direct_btn =
            gtk::Button::with_label("Sign in with Spotify Premium (Direct Streaming)");
        prem_direct_btn.set_widget_name("sp-free-btn");
        prem_direct_btn.set_halign(gtk::Align::Start);

        let cid_toggle = gtk::Button::with_label("Or use your own Developer Client ID");
        cid_toggle.set_widget_name("sp-login-link");
        cid_toggle.set_relief(gtk::ReliefStyle::None);
        cid_toggle.set_halign(gtk::Align::Start);

        let cid_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        cid_box.set_no_show_all(true);

        let cid_entry = gtk::Entry::new();
        cid_entry.set_widget_name("sp-cid-entry");
        cid_entry.set_placeholder_text(Some("Client ID"));
        cid_entry.set_hexpand(true);
        let prem_btn = gtk::Button::with_label("Connect");
        prem_btn.set_widget_name("sp-prem-btn");

        let err = gtk::Label::new(None);
        err.set_widget_name("sp-login-err");
        err.set_xalign(0.);
        err.set_line_wrap(true);
        err.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
        err.set_max_width_chars(1);
        err.set_selectable(true);

        Self {
            scroll,
            tab_free,
            tab_prem,
            pane_free,
            pane_prem,
            free_btn,
            free_cancel,
            dc_toggle,
            dc_box,
            dc_entry,
            dc_connect,
            prem_direct_btn,
            cid_toggle,
            cid_box,
            cid_entry,
            prem_btn,
            err,
            visible: Cell::new(false),
            free_tab: Cell::new(true),
            dc_shown: Cell::new(false),
            cid_shown: Cell::new(false),
        }
    }
}

pub struct Library {
    tabs: gtk::Box,
    pages: gtk::Stack,
    grid: gtk::FlowBox,
    shelves: RefCell<ytm::Shelves>,
    nd_shelves: RefCell<Vec<(String, Vec<Track>, Option<String>)>>,
    nd_shelf_idx: Cell<usize>,
    nd_account: RefCell<Option<String>>,
    playlist_heading: RefCell<Option<gtk::Label>>,
    pub(super) sp_login: SpotifyLogin,
    lib_widgets: RefCell<Vec<gtk::Widget>>,
    pub(super) sp_chips: gtk::Grid,
    pub(super) sp_filter: RefCell<Option<&'static str>>,
    pub(super) sp_account: RefCell<Option<String>>,
    pub(super) sp_playlists: RefCell<Vec<Track>>,
    pub(super) sp_albums: RefCell<Option<Vec<Track>>>,
    pub(super) sp_artists: RefCell<Option<Vec<Track>>>,
    pub(super) sp_shows: RefCell<Option<Vec<Track>>>,
    cards_mode: Cell<bool>,
    sort_desc: Cell<bool>,
    pub table: Table,
    pub status: gtk::Label,
    pub(super) heading: gtk::Label,
    pub(super) count: gtk::Label,
    query: gtk::Entry,
    source: gtk::Button,
    left: gtk::Button,
    right: gtk::Button,
    sort: gtk::Button,
    pub(super) side: gtk::Box,
    pub(super) playlist_box: gtk::Box,
    playlist_version: Cell<u64>,
    pub all: RefCell<Vec<Track>>,
    pub rows: RefCell<Vec<Track>>,
    serial: Cell<usize>,
    pending_cover: Cell<bool>,
    requested: RefCell<HashSet<usize>>,
    generation: Cell<u64>,
    sortby: Cell<usize>,
    pub(super) filter: RefCell<String>,
    pub(super) next: RefCell<Option<String>>,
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
        let sp_chips = gtk::Grid::new();
        sp_chips.set_column_homogeneous(true);
        sp_chips.set_row_homogeneous(true);
        sp_chips.set_column_spacing(3);
        sp_chips.set_row_spacing(3);
        sp_chips.set_widget_name("sp-chips");
        sp_chips.set_no_show_all(true);
        Self {
            tabs: gtk::Box::new(gtk::Orientation::Horizontal, 3),
            pages: gtk::Stack::new(),
            grid: gtk::FlowBox::new(),
            shelves: Default::default(),
            nd_shelves: Default::default(),
            nd_shelf_idx: Cell::new(0),
            nd_account: Default::default(),
            playlist_heading: Default::default(),
            sp_login: SpotifyLogin::new(),
            lib_widgets: Default::default(),
            sp_chips,
            sp_filter: Default::default(),
            sp_account: Default::default(),
            sp_playlists: Default::default(),
            sp_albums: Default::default(),
            sp_artists: Default::default(),
            sp_shows: Default::default(),
            cards_mode: Cell::new(false),
            sort_desc: Cell::new(false),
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
        self.cards_mode.set(false);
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
                .is_some_and(|t| t.service != 0 && !t.cover.is_empty())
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
                let raw_copy = bytes.clone();
                let rgb = tokio::task::spawn_blocking(move || {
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
                .ok()
                .flatten();
                Some((rgb, raw_copy))
            },
            move |decoded| {
                let l = &app.lib;
                l.pending_cover.set(false);
                if generation == l.generation.get() {
                    if let (Some((rgb, raw)), Some(iter)) =
                        (decoded, l.table.model.iter_nth_child(None, i as i32))
                    {
                        let pic = if let Some(data) = rgb {
                            Some(gtk::gdk_pixbuf::Pixbuf::from_mut_slice(
                                data,
                                gtk::gdk_pixbuf::Colorspace::Rgb,
                                false,
                                8,
                                22,
                                22,
                                66,
                            ))
                        } else {
                            skin::decode_square_fallback(&raw, 22)
                        };
                        if let Some(pic) = pic {
                            l.table.model.set(&iter, &[(5, &pic)]);
                        }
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
            let mut items: Actions = vec![];
            for (idx, desc, label) in [
                (0, false, "Title (A–Z)"),
                (0, true, "Title (Z–A)"),
                (1, false, "Artist (A–Z)"),
                (1, true, "Artist (Z–A)"),
                (2, false, "Album (A–Z)"),
                (2, true, "Album (Z–A)"),
                (3, false, "Time (Shortest)"),
                (3, true, "Time (Longest)"),
            ] {
                let app = a.clone();
                items.push((
                    label.into(),
                    Box::new(move || {
                        app.lib.sortby.set(idx);
                        app.lib.sort_desc.set(desc);
                        app.sort_rows();
                    }),
                ));
            }
            menu(items);
        });
        for (col, row, chip_label, chip_key) in [
            (0, 0, "Playlists", "playlists"),
            (1, 0, "Podcasts", "podcasts"),
            (0, 1, "Albums", "albums"),
            (1, 1, "Artists", "artists"),
        ] {
            let a = self.clone();
            let b = button(chip_label, move || a.toggle_sp_chip(chip_key));
            l.sp_chips.attach(&b, col, row, 1, 1);
        }
        let sidebar_wrap = gtk::Box::new(gtk::Orientation::Vertical, 2);
        sidebar_wrap.pack_start(&l.sp_chips, false, false, 0);
        let nav = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        nav.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        nav.add(&l.side);
        sidebar_wrap.pack_start(&nav, true, true, 0);
        put(f, &sidebar_wrap, 6, 110, side, 354);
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
                let col = i - 1;
                if a.lib.sortby.get() == col {
                    a.lib.sort_desc.set(!a.lib.sort_desc.get());
                } else {
                    a.lib.sortby.set(col);
                    a.lib.sort_desc.set(false);
                }
                a.sort_rows()
            });
        }
        l.lib_widgets.replace(
            f.children()
                .into_iter()
                .filter(|w| w != &self.views[3])
                .collect(),
        );
        self.build_sp_login(f, w);
    }
    fn build_sp_login(self: &Rc<Self>, f: &gtk::Fixed, w: i32) {
        let sl = &self.lib.sp_login;
        let inner = gtk::Box::new(gtk::Orientation::Vertical, 10);
        inner.set_widget_name("sp-login");
        inner.set_margin_top(16);
        inner.set_margin_bottom(16);
        inner.set_margin_start(22);
        inner.set_margin_end(22);

        let title = gtk::Label::new(Some("Connect your Spotify account"));
        title.set_widget_name("sp-login-title");
        title.set_xalign(0.);
        inner.pack_start(&title, false, false, 0);

        let modes = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        modes.set_widget_name("sp-login-modes");
        modes.set_homogeneous(true);
        let a = self.clone();
        sl.tab_free.connect_clicked(move |_| a.set_sp_login_tab(true));
        let a = self.clone();
        sl.tab_prem
            .connect_clicked(move |_| a.set_sp_login_tab(false));
        modes.pack_start(&sl.tab_free, true, true, 0);
        modes.pack_start(&sl.tab_prem, true, true, 0);
        inner.pack_start(&modes, false, false, 2);

        let note = |markup: &str| {
            let lb = gtk::Label::new(None);
            lb.set_markup(markup);
            lb.set_widget_name("sp-login-note");
            lb.set_xalign(0.);
            lb.set_line_wrap(true);
            lb.set_line_wrap_mode(gtk::pango::WrapMode::WordChar);
            lb.set_max_width_chars(1);
            lb
        };

        // Free pane (sp_dc web session + YouTube Music audio)
        sl.pane_free.pack_start(
            &note("Use your Spotify library, playlists, Liked Songs and search with <b>no Premium</b> and <b>no Client ID</b>. Sound plays through YouTube Music."),
            false,
            false,
            0,
        );
        sl.pane_free.pack_start(
            &note("Signs in on Spotify's own web page ( <span background=\"#000000\" foreground=\"#00e000\" font_family=\"monospace\"> open.spotify.com </span> ); Soranix never sees your password. Works for both free and Premium accounts."),
            false,
            false,
            0,
        );
        let free_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let a = self.clone();
        sl.free_btn.connect_clicked(move |_| {
            a.connect_spotify_free_window();
        });
        let a = self.clone();
        sl.free_cancel.connect_clicked(move |_| {
            a.cancel_spotify_login();
        });
        free_row.pack_start(&sl.free_btn, false, false, 0);
        free_row.pack_start(&sl.free_cancel, false, false, 0);
        sl.pane_free.pack_start(&free_row, false, false, 2);

        let a = self.clone();
        sl.dc_toggle.connect_clicked(move |_| {
            let show = !a.lib.sp_login.dc_shown.get();
            a.lib.sp_login.dc_shown.set(show);
            if show {
                a.lib.sp_login.dc_box.set_no_show_all(false);
                a.lib.sp_login.dc_box.show_all();
                a.lib.sp_login.dc_box.set_no_show_all(true);
                a.lib.sp_login.dc_entry.grab_focus();
            } else {
                a.lib.sp_login.dc_box.hide();
            }
        });
        sl.pane_free.pack_start(&sl.dc_toggle, false, false, 0);

        sl.dc_box.pack_start(
            &note("Sign in on <b>open.spotify.com</b> in your browser, then copy the <b>sp_dc</b> cookie (F12 → Application / Storage → Cookies → open.spotify.com) and paste it below:"),
            false,
            false,
            0,
        );
        let dc_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let a = self.clone();
        sl.dc_entry.connect_activate(move |e| {
            a.connect_spotify_free(e.text().to_string());
        });
        let a = self.clone();
        sl.dc_connect.connect_clicked(move |_| {
            let txt = a.lib.sp_login.dc_entry.text().to_string();
            a.connect_spotify_free(txt);
        });
        dc_row.pack_start(&sl.dc_entry, true, true, 0);
        dc_row.pack_start(&sl.dc_connect, false, false, 0);
        sl.dc_box.pack_start(&dc_row, false, false, 0);
        sl.pane_free.pack_start(&sl.dc_box, false, false, 4);
        inner.pack_start(&sl.pane_free, false, false, 2);

        // Premium pane (librespot direct streaming + optional custom Developer Client ID)
        sl.pane_prem.pack_start(
            &note("Streams Spotify Premium audio directly in Soranix (320 kbps) with EQ & visualizer via <b>librespot</b>. No Developer Client ID required."),
            false,
            false,
            0,
        );
        let a = self.clone();
        sl.prem_direct_btn.connect_clicked(move |_| {
            a.connect_spotify_premium_direct();
        });
        sl.pane_prem.pack_start(&sl.prem_direct_btn, false, false, 2);

        let a = self.clone();
        sl.cid_toggle.connect_clicked(move |_| {
            let show = !a.lib.sp_login.cid_shown.get();
            a.lib.sp_login.cid_shown.set(show);
            if show {
                a.lib.sp_login.cid_box.set_no_show_all(false);
                a.lib.sp_login.cid_box.show_all();
                a.lib.sp_login.cid_box.set_no_show_all(true);
                a.lib.sp_login.cid_entry.grab_focus();
            } else {
                a.lib.sp_login.cid_box.hide();
            }
        });
        sl.pane_prem.pack_start(&sl.cid_toggle, false, false, 0);

        let step1 = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let s1a = gtk::Label::new(Some("1. Open "));
        s1a.set_widget_name("sp-login-note");
        let dash = gtk::Button::with_label("developer.spotify.com/dashboard");
        dash.set_widget_name("sp-login-link");
        dash.set_relief(gtk::ReliefStyle::None);
        let a = self.clone();
        dash.connect_clicked(move |_| {
            if !catalog::open("https://developer.spotify.com/dashboard") {
                a.status("Could not open browser");
            }
        });
        let s1b = gtk::Label::new(None);
        s1b.set_markup(" and click <b>Create app.</b>");
        s1b.set_widget_name("sp-login-note");
        step1.pack_start(&s1a, false, false, 0);
        step1.pack_start(&dash, false, false, 0);
        step1.pack_start(&s1b, false, false, 0);
        sl.cid_box.pack_start(&step1, false, false, 0);

        sl.cid_box.pack_start(
            &note("2. Add this <b>Redirect URI</b> exactly:"),
            false,
            false,
            0,
        );
        let code_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let code = gtk::Label::new(Some("http://127.0.0.1:8888/"));
        code.set_widget_name("sp-login-code");
        code.set_selectable(true);
        code.set_xalign(0.);
        let copy = gtk::Button::with_label("Copy");
        copy.set_widget_name("sp-copy-btn");
        copy.connect_clicked(|b| {
            let cb = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
            cb.set_text("http://127.0.0.1:8888/");
            b.set_label("Copied!");
            let weak = b.downgrade();
            glib::timeout_add_local_once(Duration::from_millis(1400), move || {
                if let Some(btn) = weak.upgrade() {
                    btn.set_label("Copy");
                }
            });
        });
        code_row.pack_start(&code, false, false, 0);
        code_row.pack_start(&copy, false, false, 0);
        sl.cid_box.pack_start(&code_row, false, false, 0);

        sl.cid_box.pack_start(
            &note("3. In the app, open <b>User Management</b> and add the email of each Spotify account you'll sign in with (yours too)."),
            false,
            false,
            0,
        );
        sl.cid_box.pack_start(
            &note("4. Copy the app's <b>Client ID</b> and paste it here:"),
            false,
            false,
            0,
        );
        let cid_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let saved_cid = self.cfg.borrow().spotify_client_id.clone();
        if !saved_cid.is_empty() {
            sl.cid_entry.set_text(&saved_cid);
            sl.cid_shown.set(true);
        }
        let a = self.clone();
        sl.cid_entry.connect_activate(move |e| {
            a.connect_spotify_premium(e.text().to_string());
        });
        let a = self.clone();
        sl.prem_btn.connect_clicked(move |_| {
            let cid = a.lib.sp_login.cid_entry.text().to_string();
            a.connect_spotify_premium(cid);
        });
        cid_row.pack_start(&sl.cid_entry, true, true, 0);
        cid_row.pack_start(&sl.prem_btn, false, false, 0);
        sl.cid_box.pack_start(&cid_row, false, false, 2);

        sl.cid_box.pack_start(
            &note("Needs Spotify Premium. Your login happens on Spotify's own page; this app never sees your password."),
            false,
            false,
            0,
        );
        sl.pane_prem.pack_start(&sl.cid_box, false, false, 2);
        inner.pack_start(&sl.pane_prem, false, false, 2);

        inner.pack_start(&sl.err, false, false, 4);

        let a = self.clone();
        sl.scroll.add_events(gtk::gdk::EventMask::BUTTON_PRESS_MASK);
        sl.scroll.connect_button_press_event(move |_, e| {
            if e.button() == 3 {
                a.menu();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        sl.scroll.add(&inner);
        put(f, &sl.scroll, 6, 26, w - 12, 430);
        sl.pane_prem.hide();
        sl.dc_box.hide();
        if !sl.cid_shown.get() {
            sl.cid_box.hide();
        }
        sl.free_cancel.hide();
        sl.tab_free.style_context().add_class("sp-tab-on");
    }
    pub(super) fn reveal_sp_dc_box(&self) {
        let sl = &self.lib.sp_login;
        sl.dc_shown.set(true);
        sl.dc_box.set_no_show_all(false);
        sl.dc_box.show_all();
        sl.dc_box.set_no_show_all(true);
        sl.dc_entry.grab_focus();
    }
    pub(super) fn set_sp_login_tab(&self, free: bool) {
        let sl = &self.lib.sp_login;
        sl.free_tab.set(free);
        let ctx_f = sl.tab_free.style_context();
        let ctx_p = sl.tab_prem.style_context();
        if free {
            ctx_f.add_class("sp-tab-on");
            ctx_p.remove_class("sp-tab-on");
            sl.pane_prem.hide();
            sl.pane_free.show();
            if sl.dc_shown.get() {
                sl.dc_box.set_no_show_all(false);
                sl.dc_box.show_all();
                sl.dc_box.set_no_show_all(true);
            } else {
                sl.dc_box.hide();
            }
        } else {
            ctx_p.add_class("sp-tab-on");
            ctx_f.remove_class("sp-tab-on");
            sl.pane_free.hide();
            sl.pane_prem.show_all();
            if sl.cid_shown.get() {
                sl.cid_box.set_no_show_all(false);
                sl.cid_box.show_all();
                sl.cid_box.set_no_show_all(true);
            } else {
                sl.cid_box.hide();
            }
        }
        sl.err.set_text("");
        self.cfg.borrow_mut().spotify_free = free;
    }
    pub(super) fn set_sp_login_visible(&self, visible: bool) {
        let sl = &self.lib.sp_login;
        sl.visible.set(visible);
        let sp_svc = self.svc() == SP;
        for w in self.lib.lib_widgets.borrow().iter() {
            if visible {
                w.hide();
            } else if w == self.lib.sp_chips.upcast_ref::<gtk::Widget>() {
                if sp_svc {
                    w.set_no_show_all(false);
                    w.show_all();
                    w.set_no_show_all(true);
                } else {
                    w.hide();
                }
            } else {
                w.show();
            }
        }
        if visible {
            sl.scroll.set_no_show_all(false);
            sl.scroll.show_all();
            sl.scroll.set_no_show_all(true);
            let free = sl.free_tab.get();
            if free {
                sl.pane_prem.hide();
                sl.pane_free.show();
                if sl.dc_shown.get() {
                    sl.dc_box.set_no_show_all(false);
                    sl.dc_box.show_all();
                    sl.dc_box.set_no_show_all(true);
                } else {
                    sl.dc_box.hide();
                }
            } else {
                sl.pane_free.hide();
                sl.pane_prem.show_all();
                if sl.cid_shown.get() {
                    sl.cid_box.set_no_show_all(false);
                    sl.cid_box.show_all();
                    sl.cid_box.set_no_show_all(true);
                } else {
                    sl.cid_box.hide();
                }
            }
        } else {
            sl.scroll.hide();
        }
    }
    pub(super) fn show_sp_login(&self, reason: Option<&str>) {
        let (free_cfg, saved_cid) = {
            let cfg = self.cfg.borrow();
            (cfg.spotify_free, cfg.spotify_client_id.clone())
        };
        if self.lib.sp_login.cid_entry.text().is_empty() && !saved_cid.is_empty() {
            self.lib.sp_login.cid_entry.set_text(&saved_cid);
            self.lib.sp_login.cid_shown.set(true);
        }
        self.set_sp_login_tab(free_cfg);
        self.set_sp_login_visible(true);
        self.set_sp_login_error(reason.unwrap_or(""));
    }
    pub(super) fn set_sp_login_error(&self, msg: &str) {
        self.lib.sp_login.err.set_text(msg);
    }
    pub(super) fn set_sp_login_busy(&self, busy: bool) {
        let sl = &self.lib.sp_login;
        sl.free_btn.set_sensitive(!busy);
        sl.dc_connect.set_sensitive(!busy);
        sl.prem_direct_btn.set_sensitive(!busy);
        sl.prem_btn.set_sensitive(!busy);
        sl.tab_free.set_sensitive(!busy);
        sl.tab_prem.set_sensitive(!busy);
        sl.dc_connect
            .set_label(if busy { "Checking…" } else { "Connect" });
        sl.prem_btn
            .set_label(if busy { "Connecting…" } else { "Connect" });
        if busy {
            sl.free_cancel.set_no_show_all(false);
            sl.free_cancel.show();
            sl.free_cancel.set_no_show_all(true);
        } else {
            sl.free_cancel.hide();
        }
    }
    fn sort_rows(self: &Rc<Self>) {
        let i = self.lib.sortby.get();
        let desc = self.lib.sort_desc.get();
        self.lib.sort.set_tooltip_text(Some(&format!(
            "Sort: {} {}",
            ["Title", "Artist", "Album", "Time"][i],
            if desc { "▼" } else { "▲" }
        )));
        let rows = {
            let mut rows = self.lib.rows.borrow_mut();
            rows.sort_by(|a, b| {
                let ord = match i {
                    0 => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    1 => a.artist.to_lowercase().cmp(&b.artist.to_lowercase()),
                    2 => a.album.to_lowercase().cmp(&b.album.to_lowercase()),
                    _ => a.dur.cmp(&b.dur),
                };
                if desc {
                    ord.reverse()
                } else {
                    ord
                }
            });
            rows.clone()
        };
        self.lib.requested.borrow_mut().clear();
        self.lib.generation.set(self.lib.generation.get() + 1);
        if self.lib.cards_mode.get() {
            let tabs_vis = self.lib.tabs.is_visible();
            let heading = self.lib.heading.text().to_string();
            let sub = self.lib.count.text().to_string();
            let id = self.lib.request_id();
            self.render_cards_grid(id, &rows);
            self.lib.heading.set_text(&heading);
            self.lib.count.set_text(&sub);
            if tabs_vis {
                self.lib.tabs.show_all();
            }
        } else {
            self.lib.table.fill(&rows)
        }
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
        let svc = self.svc();
        if !matches!(svc, 1 | 2 | 5 | 6) {
            return;
        }
        self.clear_playlists();
        let generation = self.lib.playlist_version.get();
        let services = self.services.clone();
        let a = self.clone();
        let heading = if svc == 6 { "Stations" } else { "Playlists" };
        self.services.task(
            async move { services.dispatch(svc, "playlists", vec![]).await },
            move |result| {
                if generation != a.lib.playlist_version.get() || a.svc() != svc {
                    return;
                }
                let Ok(Value::Array(rows)) = result else {
                    if let Some(h) = a.lib.playlist_heading.borrow().as_ref() {
                        h.set_text(heading);
                    }
                    return;
                };
                let rows: Vec<Value> = rows
                    .into_iter()
                    .filter(|r| {
                        !(svc == 6 && r["quickMix"].as_bool().unwrap_or(false))
                    })
                    .collect();
                if let Some(h) = a.lib.playlist_heading.borrow().as_ref() {
                    if rows.is_empty() {
                        h.set_text(heading);
                    } else {
                        h.set_text(&format!("{heading} ({})", rows.len()));
                    }
                }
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
    fn load_nd_account(self: &Rc<Self>) {
        let services = self.services.clone();
        let a = self.clone();
        self.services.task(
            async move { services.dispatch(1, "account", vec![]).await },
            move |result| {
                if a.svc() != 1 {
                    return;
                }
                let handle = result
                    .ok()
                    .and_then(|v| v["handle"].as_str().map(String::from))
                    .filter(|s| !s.is_empty());
                let changed = *a.lib.nd_account.borrow() != handle;
                a.lib.nd_account.replace(handle.clone());
                if changed {
                    for w in a.lib.side.children() {
                        if let Ok(b) = w.downcast::<gtk::Button>() {
                            let label = b.label().unwrap_or_default();
                            if label.starts_with("Log out") || label == "Connect to your server" {
                                if let Some(h) = &handle {
                                    b.set_label(&format!("Log out {h}"));
                                } else {
                                    b.set_label("Connect to your server");
                                }
                            }
                        }
                    }
                }
            },
        );
    }
    pub(super) fn render_sp_sidebar(self: &Rc<Self>) {
        let l = &self.lib;
        for child in l.side.children() {
            l.side.remove(&child);
        }
        for child in l.playlist_box.children() {
            l.playlist_box.remove(&child);
        }
        l.playlist_heading.take();
        let active_chip = *l.sp_filter.borrow();
        for w in l.sp_chips.children() {
            if let Ok(b) = w.downcast::<gtk::Button>() {
                let lbl = b.label().unwrap_or_default();
                let is_on = matches!(
                    (active_chip, lbl.as_str()),
                    (Some("playlists"), "Playlists")
                        | (Some("podcasts"), "Podcasts")
                        | (Some("albums"), "Albums")
                        | (Some("artists"), "Artists")
                );
                b.set_widget_name(if is_on { "active" } else { "chip" });
            }
        }
        let add_header = |text: &str| -> gtk::Label {
            let h = gtk::Label::new(Some(text));
            h.set_xalign(0.);
            h.set_margin_start(6);
            h.set_margin_top(6);
            h.set_widget_name("status");
            l.side.pack_start(&h, false, false, 0);
            h
        };
        let add_item = |label_text: String, cb: Box<dyn Fn()>| -> gtk::Button {
            let b = plain_button(&label_text, cb);
            let app = self.clone();
            b.connect_clicked(move |btn| app.mark_active(btn));
            b.set_halign(gtk::Align::Fill);
            if let Some(lb) = b.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                lb.set_xalign(0.);
                lb.set_ellipsize(gtk::pango::EllipsizeMode::End);
                lb.set_max_width_chars(1);
            }
            l.side.pack_start(&b, false, false, 0);
            b
        };
        if let Some(chip) = active_chip {
            match chip {
                "playlists" => {
                    let pls = l.sp_playlists.borrow().clone();
                    let head = if pls.is_empty() {
                        "Playlists".into()
                    } else {
                        format!("Playlists ({})", pls.len())
                    };
                    add_header(&head);
                    if pls.is_empty() {
                        add_header("No playlists yet");
                    } else {
                        for p in pls {
                            let app = self.clone();
                            add_item(p.title.clone(), Box::new(move || app.spotify_browse(&p)));
                        }
                    }
                }
                "albums" => match l.sp_albums.borrow().clone() {
                    None => {
                        add_header("Saved albums");
                        add_header("Loading…");
                    }
                    Some(items) => {
                        add_header(&format!("Saved albums ({})", items.len()));
                        for al in items {
                            let app = self.clone();
                            add_item(al.title.clone(), Box::new(move || app.spotify_browse(&al)));
                        }
                    }
                },
                "artists" => match l.sp_artists.borrow().clone() {
                    None => {
                        add_header("Artists you follow");
                        add_header("Loading…");
                    }
                    Some(items) => {
                        add_header(&format!("Artists you follow ({})", items.len()));
                        for ar in items {
                            let app = self.clone();
                            add_item(ar.title.clone(), Box::new(move || app.spotify_browse(&ar)));
                        }
                    }
                },
                "podcasts" => match l.sp_shows.borrow().clone() {
                    None => {
                        add_header("Your podcasts");
                        add_header("Loading…");
                    }
                    Some(items) => {
                        add_header(&format!("Your podcasts ({})", items.len()));
                        for sh in items {
                            let app = self.clone();
                            add_item(sh.title.clone(), Box::new(move || app.spotify_browse(&sh)));
                        }
                    }
                },
                _ => {}
            }
            l.side.show_all();
            return;
        }
        add_header("Find music");
        for entry in ["Search Spotify", "Discover new music", "Discover podcasts"] {
            let app = self.clone();
            add_item(entry.into(), Box::new(move || app.browse(entry)));
        }
        add_header("Your library");
        for entry in [
            "Liked Songs",
            "Recently Played",
            "Your Top Songs",
            "Your Top Artists",
            "Saved Albums",
        ] {
            let app = self.clone();
            let b = add_item(entry.into(), Box::new(move || app.browse(entry)));
            if entry == "Liked Songs" {
                b.set_widget_name("active");
            }
        }
        let pls = l.sp_playlists.borrow().clone();
        let pl_title = if pls.is_empty() {
            "Playlists".into()
        } else {
            format!("Playlists ({})", pls.len())
        };
        let h = add_header(&pl_title);
        l.playlist_heading.replace(Some(h));
        for p in pls.iter().take(50) {
            let item = p.clone();
            let app = self.clone();
            let b = plain_button(&p.title, move || app.spotify_browse(&item));
            b.set_margin_start(15);
            if let Some(lb) = b.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                lb.set_xalign(0.);
                lb.set_ellipsize(gtk::pango::EllipsizeMode::End);
                lb.set_max_width_chars(1);
            }
            let app = self.clone();
            b.connect_clicked(move |btn| app.mark_active(btn));
            l.playlist_box.pack_start(&b, false, false, 0);
        }
        l.side.pack_start(&l.playlist_box, false, false, 0);
        add_header("Account");
        if let Some(name) = l.sp_account.borrow().clone() {
            let app = self.clone();
            let b = add_item(
                format!("Log out ({name})"),
                Box::new(move || app.browse("Disconnect")),
            );
            b.set_tooltip_text(Some(self.spotify_auth_label()));
        } else {
            let app = self.clone();
            add_item("Connect…".into(), Box::new(move || app.browse("Connect…")));
        }
        for entry in ["Open track link…", "Open player", "Skins", "Settings"] {
            let app = self.clone();
            add_item(entry.into(), Box::new(move || app.browse(entry)));
        }
        self.pack_mixed_playlists();
        l.side.show_all();
    }
    fn toggle_sp_chip(self: &Rc<Self>, chip: &'static str) {
        let next = if *self.lib.sp_filter.borrow() == Some(chip) {
            None
        } else {
            Some(chip)
        };
        self.lib.sp_filter.replace(next);
        if let Some(c) = next {
            self.spotify_load_chip(c);
        }
        self.render_sp_sidebar();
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
        l.playlist_heading.take();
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
        l.sort_desc.set(false);
        if svc == SP {
            l.sp_chips.set_no_show_all(false);
            l.sp_chips.show_all();
            l.sp_chips.set_no_show_all(true);
            self.render_sp_sidebar();
            self.theme();
            self.reload();
            return;
        } else {
            self.set_sp_login_visible(false);
            l.sp_chips.hide();
        }
        for child in l.side.children() {
            l.side.remove(&child)
        }
        let entries: Vec<&'static str> = match svc {
            0 => vec![
                "Across your services",
                "Favorites",
                "Recent",
                "My music",
                "All songs",
                "Albums",
                "Artists",
                "Folders",
                "Shortcuts",
                "Skins",
                "Settings",
            ],
            1 => vec![
                "Find music",
                "Search Navidrome",
                "Discover new music",
                "Your library",
                "All songs",
                "Starred songs",
                "Starred albums",
                "Starred artists",
                "Playlists",
                "Account",
                "Log out",
                "Skins",
                "Settings",
            ],
            2 => vec![
                "Find music",
                "Search Plex",
                "Discover new music",
                "Your library",
                "Top rated songs",
                "Top rated albums",
                "Top rated artists",
                "Libraries",
                "Playlists",
                "Account",
                "Connect with Server URL & Token",
                "Log out",
                "Skins",
                "Settings",
            ],
            3 => vec![
                "Find music",
                "Search Radio",
                "Discover new music",
                "Your library",
                "Favorite stations",
                "Open stream",
                "Skins",
                "Settings",
            ],
            4 => vec![
                "Find music",
                "Search TuneIn",
                "Discover new music",
                "Your library",
                "Favorite stations",
                "Browse TuneIn",
                "Trending",
                "Local radio",
                "Music",
                "News & talk",
                "Sports",
                "By location",
                "By language",
                "Podcasts",
                "Open stream",
                "Skins",
                "Settings",
            ],
            5 => vec![
                "Find music",
                "Search SoundCloud",
                "Discover new music",
                "Your library",
                "Likes",
                "Playlists",
                "Account",
                "Sign in with authorized token",
                "Log out",
                "Skins",
                "Settings",
            ],
            6 => vec![
                "Find music",
                "Search Pandora",
                "Discover new music",
                "Your library",
                "Shuffle (all stations)",
                "Stations",
                "Account",
                "Sign in to Pandora",
                "Log out",
                "Skins",
                "Settings",
            ],
            YT => vec![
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
            ],
            _ => vec!["Skins", "Settings"],
        };
        let dl_dir = glib::user_special_dir(glib::UserDirectory::Downloads);
        let folders = self.cfg.borrow().folders.clone();
        let dl_added = dl_dir
            .as_ref()
            .is_some_and(|d| folders.iter().any(|f| f == d));
        let pack_heading = |text: &str| {
            let h = gtk::Label::new(Some(text));
            h.set_xalign(0.);
            h.set_margin_start(6);
            h.set_margin_top(6);
            h.set_widget_name("status");
            l.side.pack_start(&h, false, false, 0);
            h
        };
        let style_side_btn = |b: &gtk::Button| {
            let a = self.clone();
            b.connect_clicked(move |button| a.mark_active(button));
            b.set_halign(gtk::Align::Fill);
            if let Some(label) = b.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                label.set_xalign(0.);
                label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                label.set_max_width_chars(1);
            }
            l.side.pack_start(b, false, false, 0);
        };
        for entry in entries {
            if svc == 0 && entry == "Folders" {
                let title = if folders.is_empty() {
                    "Folders".into()
                } else {
                    format!("Folders ({})", folders.len())
                };
                pack_heading(&title);
                if folders.is_empty() {
                    let a = self.clone();
                    let b = plain_button("No folders yet — click Open folder", move || {
                        a.files(true)
                    });
                    style_side_btn(&b);
                } else {
                    for folder in &folders {
                        let name = folder
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(str::to_owned)
                            .unwrap_or_else(|| folder.to_string_lossy().into_owned());
                        let dir = folder.clone();
                        let heading = name.clone();
                        let a = self.clone();
                        let b = plain_button(&name, move || {
                            let rows: Vec<Track> = a
                                .lib
                                .all
                                .borrow()
                                .iter()
                                .filter(|t| {
                                    t.uri
                                        .to_file_path()
                                        .is_ok_and(|p| p.starts_with(&dir))
                                })
                                .cloned()
                                .collect();
                            a.lib.show(rows, &heading);
                            a.sort_rows();
                        });
                        style_side_btn(&b);
                    }
                }
                continue;
            }
            if svc == 0 && entry == "Shortcuts" {
                if !dl_added {
                    pack_heading("Shortcuts");
                    let a = self.clone();
                    let b = plain_button("+ Add Soranix downloads", move || {
                        a.browse("+ Add Soranix downloads")
                    });
                    style_side_btn(&b);
                }
                continue;
            }
            if matches!(
                entry,
                "Across your services"
                    | "My music"
                    | "Find music"
                    | "Your library"
                    | "Browse TuneIn"
                    | "Account"
            ) || (matches!(svc, 1 | 2 | 5) && entry == "Playlists")
                || (svc == 6 && entry == "Stations")
            {
                let h = pack_heading(entry);
                if (matches!(svc, 1 | 2 | 5) && entry == "Playlists")
                    || (svc == 6 && entry == "Stations")
                {
                    l.playlist_heading.replace(Some(h));
                    l.side.pack_start(&l.playlist_box, false, false, 0);
                }
                continue;
            }
            let a = self.clone();
            let b = if svc == 1 && entry == "Log out" {
                let handle = l.nd_account.borrow().clone();
                let label = if let Some(h) = &handle {
                    format!("Log out {h}")
                } else {
                    "Connect to your server".into()
                };
                plain_button(&label, move || {
                    if a.lib.nd_account.borrow().is_some() {
                        a.browse("Sign out");
                    } else {
                        a.login();
                    }
                })
            } else {
                plain_button(entry, move || a.browse(entry))
            };
            if matches!(entry, "All songs" | "Home" | "Discover new music") {
                b.set_widget_name("active")
            }
            style_side_btn(&b);
        }
        if svc == 0 && l.all.borrow().is_empty() {
            self.lib.show(vec![], "All songs");
        }
        self.pack_mixed_playlists();
        l.side.show_all();
        self.theme();
        self.reload()
    }
    fn pack_mixed_playlists(self: &Rc<Self>) {
        let l = &self.lib;
        let mixes = self.cfg.borrow().mixed_playlists.clone();
        let h = gtk::Label::new(Some(&if mixes.is_empty() {
            "Mixed playlists".into()
        } else {
            format!("Mixed playlists ({})", mixes.len())
        }));
        h.set_xalign(0.);
        h.set_margin_start(6);
        h.set_margin_top(6);
        h.set_widget_name("status");
        l.side.pack_start(&h, false, false, 0);
        for mix in mixes {
            let name = mix.name.clone();
            let app = self.clone();
            let b = plain_button(&mix.name, move || app.open_mixed_playlist(&name));
            b.set_margin_start(10);
            b.set_halign(gtk::Align::Fill);
            if let Some(lb) = b.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
                lb.set_xalign(0.);
                lb.set_ellipsize(gtk::pango::EllipsizeMode::End);
                lb.set_max_width_chars(1);
            }
            let app = self.clone();
            b.connect_clicked(move |btn| app.mark_active(btn));
            l.side.pack_start(&b, false, false, 0);
        }
        let app = self.clone();
        let save_btn = plain_button("+ Save queue as mix", move || app.save_list());
        save_btn.set_halign(gtk::Align::Fill);
        if let Some(lb) = save_btn.child().and_then(|w| w.downcast::<gtk::Label>().ok()) {
            lb.set_xalign(0.);
        }
        l.side.pack_start(&save_btn, false, false, 0);
    }
    fn open_mixed_playlist(self: &Rc<Self>, name: &str) {
        let rows: Vec<Track> = self
            .cfg
            .borrow()
            .mixed_playlists
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.tracks.iter().filter_map(SavedTrack::to_track).collect())
            .unwrap_or_default();
        self.lib.request_id();
        let count = rows.len();
        self.lib.show(rows, name);
        self.lib.count.set_text("Mixed playlist");
        self.status(&format!(
            "{count} {}",
            if count == 1 { "item" } else { "items" }
        ));
    }
    fn new_mixed_playlist(self: &Rc<Self>, tracks: Vec<Track>) {
        let Some(input) = self.prompt("New mixed playlist", &["Playlist name"], false) else {
            return;
        };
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
        self.status(&format!("Created mixed playlist: {name}"));
        let svc = self.svc();
        if svc == SP {
            self.render_sp_sidebar();
        } else {
            self.service(svc);
        }
    }
    fn add_to_mixed_playlist(self: &Rc<Self>, tracks: Vec<Track>) {
        let names: Vec<String> = self
            .cfg
            .borrow()
            .mixed_playlists
            .iter()
            .map(|m| m.name.clone())
            .collect();
        let mut items: Actions = vec![];
        for name in names {
            let a = self.clone();
            let tr = tracks.clone();
            let n = name.clone();
            items.push((
                name,
                Box::new(move || {
                    {
                        let mut cfg = a.cfg.borrow_mut();
                        if let Some(m) = cfg.mixed_playlists.iter_mut().find(|m| m.name == n) {
                            for t in &tr {
                                m.tracks.push(SavedTrack::from_track(t));
                            }
                        }
                    }
                    a.save();
                    a.status(&format!("Added {} track(s) to {n}", tr.len()));
                }),
            ));
        }
        let a = self.clone();
        items.push((
            "+ New mixed playlist…".into(),
            Box::new(move || a.new_mixed_playlist(tracks.clone())),
        ));
        menu(items);
    }
    pub(super) fn browse(self: &Rc<Self>, name: &'static str) {
        match name {
            "Search YouTube Music"
            | "Search Navidrome"
            | "Search Spotify"
            | "Search Plex"
            | "Search Radio"
            | "Search TuneIn"
            | "Search SoundCloud"
            | "Search Pandora"
            | "Search catalog" => {
                self.lib.query.grab_focus();
                self.lib.query.select_region(0, -1);
            }
            "Discover new music" if self.svc() == YT => self.yt_discover(),
            "Discover new music" if self.svc() == SP => self.spotify_discover(),
            "Discover new music" if matches!(self.svc(), 1..=6) => self.svc_discover(),
            "Discover new music" => self.remote("home", vec![], name, false),
            "Discover podcasts" if self.svc() == SP => self.spotify_discover_podcasts("podcast"),
            "All songs" if self.svc() == 1 => {
                self.remote("allSongs", vec![Value::Null], "All songs", false)
            }
            "Starred songs"
            | "Top rated songs"
            | "Favorite stations"
            | "Likes"
            | "Shuffle (all stations)" => self.remote("liked", vec![], name, false),
            "Starred albums" | "Starred artists" | "Top rated albums" | "Top rated artists" => {
                self.remote("starredMore", vec![], name, false)
            }
            "Trending" if self.svc() == 4 => {
                self.remote("browse", vec![json!("c=trending")], name, false)
            }
            "Local radio" if self.svc() == 4 => {
                self.remote("browse", vec![json!("c=local")], name, false)
            }
            "Music" if self.svc() == 4 => {
                self.remote("browse", vec![json!("c=music")], name, false)
            }
            "News & talk" if self.svc() == 4 => {
                self.remote("browse", vec![json!("c=talk")], name, false)
            }
            "Sports" if self.svc() == 4 => {
                self.remote("browse", vec![json!("c=sports")], name, false)
            }
            "By location" if self.svc() == 4 => {
                self.remote("browse", vec![json!("id=r0")], name, false)
            }
            "By language" if self.svc() == 4 => {
                self.remote("browse", vec![json!("c=lang")], name, false)
            }
            "Podcasts" if self.svc() == 4 => {
                self.remote("browse", vec![json!("c=podcast")], name, false)
            }
            "Connect with Server URL & Token"
            | "Sign in with authorized token"
            | "Sign in to Pandora" => self.login(),
            "Open track link…" => self.prompt_link(),
            "Connect…" => self.connect_catalog(),
            "Disconnect" => {
                self.disconnect_catalog();
                self.render_sp_sidebar();
                self.show_sp_login(Some("Logged out."));
            }
            "Liked Songs" => self.spotify_liked(None),
            "Recently Played" => self.spotify_recent(),
            "Your Top Songs" => self.spotify_top(false, "medium_term"),
            "Your Top Artists" => self.spotify_top(true, "medium_term"),
            "Saved Albums" => self.spotify_saved_albums(None),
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
            "Sign out" | "Log out" => {
                self.stop();
                self.remote("logout", vec![], "Signed out", false)
            }
            "Music libraries" | "Libraries" => self.select_remote("sections", vec![]),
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
        self.set_sp_login_visible(false);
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
        if matches!(self.svc(), 1..=6) {
            self.svc_discover();
            return;
        }
        if self.svc() == SP {
            if self.spotify_connected() {
                self.set_sp_login_visible(false);
                self.spotify_bootstrap();
                self.spotify_liked(None);
            } else {
                self.lib.request_id();
                if !self.try_restore_spotify_session() {
                    self.show_sp_login(None);
                }
            }
            return;
        }
        if self.svc() != 0 {
            self.remote("home", vec![], "Discover new music", false);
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
            if more && self.svc() == SP {
                let heading = self.lib.heading.text().to_string();
                let next = self.lib.next.take();
                if heading == "Liked Songs" {
                    self.spotify_liked(next);
                    return;
                } else if heading == "Saved Albums" {
                    self.spotify_saved_albums(next);
                    return;
                }
            }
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
                    let saved_filter = self.lib.filter.borrow().clone();
                    let tab = match if more {
                        saved_filter.as_str()
                    } else {
                        filter
                    } {
                        "album" | "albums" => "album",
                        "artist" | "artists" => "artist",
                        "playlist" | "playlists" => "playlist",
                        "show" | "podcasts" => "show",
                        _ => "track",
                    };
                    let next = if more { self.lib.next.take() } else { None };
                    self.spotify_search(q, tab, next)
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
        } else if more
            && self.svc() == 1
            && self.lib.heading.text() == "All songs"
        {
            let next = self.lib.next.take();
            self.remote("allSongs", vec![json!(next)], "All songs", true);
        } else if more
            && self.svc() == 1
            && self
                .lib
                .next
                .borrow()
                .as_deref()
                .is_some_and(|s| s.starts_with("shelf:"))
        {
            if let Some(shelf_id) = self
                .lib
                .next
                .take()
                .and_then(|s| s.strip_prefix("shelf:").map(String::from))
            {
                self.nd_load_more_shelf(shelf_id);
            }
        } else if q.is_empty() {
            self.reload()
        } else if self.svc() == 1 {
            if !more {
                self.lib.filter.replace(filter.to_string());
            }
            let next = if more { self.lib.next.take() } else { None };
            let filter = self.lib.filter.borrow().clone();
            let heading = format!("Search: {q}");
            if let Some(shelf_id) = next.as_deref().and_then(|s| s.strip_prefix("shelf:")) {
                self.nd_load_more_shelf(shelf_id.to_owned());
                return;
            }
            self.remote(
                "findPage",
                vec![json!(q), json!(filter), json!(next)],
                &heading,
                more,
            )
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
        self.remote_with_fallback(op, args, name, append, None, None)
    }
    fn remote_with_fallback(
        self: &Rc<Self>,
        op: &'static str,
        args: Vec<Value>,
        name: &str,
        append: bool,
        fallback_cover: Option<String>,
        fallback_album: Option<String>,
    ) {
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
                            &v[if name.ends_with("albums") {
                                "albums"
                            } else {
                                "artists"
                            }]
                        } else {
                            &v
                        };
                        rows.extend(services::items(svc, data));
                        if fallback_cover.is_some() || fallback_album.is_some() {
                            for r in &mut rows {
                                if r.cover.is_empty() {
                                    if let Some(c) = &fallback_cover {
                                        r.cover = c.clone();
                                    }
                                }
                                if r.album.is_empty() {
                                    if let Some(al) = &fallback_album {
                                        r.album = al.clone();
                                    }
                                }
                            }
                        }

                        if matches!(svc, 1 | 2 | 5 | 6) && op == "home" {
                            a.load_playlists();
                        }
                        let count = rows.len();
                        let show_as_cards = (matches!(svc, 1 | 2)
                            && (op == "starredMore"
                                || (op == "findPage"
                                    && matches!(
                                        a.lib.filter.borrow().as_str(),
                                        "albums" | "artists"
                                    ))))
                            || (svc == 4
                                && op == "browse"
                                && rows.iter().any(|r| r.kind != "track"));
                        if show_as_cards {
                            a.show_cards(rows, &name, NAMES[svc]);
                        } else {
                            a.lib.show(rows, &name);
                        }
                        a.lib.next.replace(v["next"].as_str().map(String::from));
                        if svc == 1 && op == "findPage" {
                            let active = a.lib.filter.borrow().clone();
                            let active_idx = match active.as_str() {
                                "albums" => 1,
                                "artists" => 2,
                                _ => 0,
                            };
                            a.nd_search_tabs(active_idx);
                        }
                        if svc == 1 && op != "logout" {
                            a.lib.count.set_text("Navidrome");
                            if count == 0 && name.starts_with("Starred ") {
                                a.status(&format!(
                                    "No {} yet. Right-click an item → Star on Navidrome.",
                                    name.to_lowercase()
                                ));
                            } else {
                                a.status(&format!("{count} items"));
                            }
                        }
                        if op == "logout" {
                            a.lib.nd_account.take();
                            a.clear_playlists();
                            if let Some(h) = a.lib.playlist_heading.borrow().as_ref() {
                                h.set_text(if svc == 6 { "Stations" } else { "Playlists" });
                            }
                            if svc == 1 {
                                a.service(1);
                            }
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
            if t.service == SP {
                self.spotify_browse(t);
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
                let fallback_cover = (!t.cover.is_empty()).then(|| t.cover.clone());
                let fallback_album = (t.kind == "album").then(|| t.title.clone());
                self.remote_with_fallback(
                    op,
                    vec![json!(t.id)],
                    &t.title,
                    false,
                    fallback_cover,
                    fallback_album,
                )
            }
            return;
        }
        let searched = self.svc() == YT && self.lib.heading.text().starts_with("Search: ");
        rows.retain(|t| t.kind == "track");
        if enqueue {
            self.p.borrow_mut().queue.append(rows);
            self.refresh_queue();
            self.status("Added to queue")
        } else if rows.len() == 1 && !searched {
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
        {
            let sel_tracks: Vec<Track> = self
                .lib
                .selected()
                .into_iter()
                .filter(|t| t.kind == "track")
                .collect();
            if !sel_tracks.is_empty() {
                let a = self.clone();
                let tr = sel_tracks.clone();
                items.push((
                    "Add to mixed playlist…".into(),
                    Box::new(move || a.add_to_mixed_playlist(tr.clone())),
                ));
                let a = self.clone();
                items.push((
                    "New mixed playlist from selection…".into(),
                    Box::new(move || a.new_mixed_playlist(sel_tracks.clone())),
                ));
            }
        }
        if self.svc() == SP {
            menu(items);
            return;
        }
        let nd_item_non_track = self.svc() == 1
            && self
                .lib
                .selected()
                .first()
                .is_some_and(|t| matches!(t.kind.as_str(), "album" | "artist"));
        if !nd_item_non_track {
            for on in [true, false] {
                let a = self.clone();
                let label = if self.svc() == 1 {
                    if on {
                        "Star on Navidrome"
                    } else {
                        "Unstar on Navidrome"
                    }
                } else if on {
                    "Add to favorites"
                } else {
                    "Remove from favorites"
                };
                items.push((
                    label.into(),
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
                        } else if a.svc() == 1 {
                            let ids: Vec<String> = tracks
                                .iter()
                                .filter(|t| t.kind == "track")
                                .map(|t| t.id.clone())
                                .collect();
                            if ids.is_empty() {
                                return;
                            }
                            let services = a.services.clone();
                            let app = a.clone();
                            let op = if on { "like" } else { "unlike" };
                            a.services.task(
                                async move { services.dispatch(1, op, vec![json!(ids)]).await },
                                move |res| match res {
                                    Ok(_) => {
                                        app.status(if on {
                                            "Starred on Navidrome"
                                        } else {
                                            "Unstarred on Navidrome"
                                        });
                                        if app.lib.heading.text() == "Starred songs" {
                                            app.browse("Starred songs");
                                        }
                                    }
                                    Err(_) => app.status("Could not update Navidrome star state"),
                                },
                            );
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
        }
        if self.svc() == 1 {
            let sel = self.lib.selected();
            if let Some(item) = sel
                .first()
                .filter(|t| matches!(t.kind.as_str(), "album" | "artist"))
                .cloned()
            {
                for on in [true, false] {
                    let a = self.clone();
                    let kind = item.kind.clone();
                    let id = item.id.clone();
                    let title = item.title.clone();
                    items.push((
                        if on {
                            "Star on Navidrome"
                        } else {
                            "Unstar on Navidrome"
                        }
                        .into(),
                        Box::new(move || {
                            let services = a.services.clone();
                            let app = a.clone();
                            let k = kind.clone();
                            let i = id.clone();
                            let t = title.clone();
                            a.services.task(
                                async move {
                                    services
                                        .dispatch(1, "starItem", vec![json!(k), json!(i), json!(on)])
                                        .await
                                },
                                move |res| match res {
                                    Ok(_) => {
                                        app.status(&format!(
                                            "{}: {t}",
                                            if on { "Starred" } else { "Unstarred" }
                                        ));
                                        let h = app.lib.heading.text().to_string();
                                        if h == "Starred albums" {
                                            app.browse("Starred albums");
                                        } else if h == "Starred artists" {
                                            app.browse("Starred artists");
                                        }
                                    }
                                    Err(_) => app.status("Could not update Navidrome star state"),
                                },
                            );
                        }),
                    ));
                }
            }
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
    pub(super) fn show_tabs(
        self: &Rc<Self>,
        labels: Vec<String>,
        active: usize,
        on_click: impl Fn(usize) + 'static,
    ) {
        let l = &self.lib;
        for child in l.tabs.children() {
            l.tabs.remove(&child);
        }
        let cb = Rc::new(on_click);
        for (i, name) in labels.iter().enumerate() {
            let cb = cb.clone();
            let b = button(name, move || cb(i));
            if i == active {
                b.set_widget_name("active");
            }
            l.tabs.pack_start(&b, false, false, 0);
        }
        l.tabs.show_all();
    }
    fn nd_search_tabs(self: &Rc<Self>, active: usize) {
        let a = self.clone();
        self.show_tabs(
            vec!["Songs".into(), "Albums".into(), "Artists".into()],
            active,
            move |i| {
                let filter = ["all", "albums", "artists"][i];
                a.search(filter, false);
            },
        );
    }
    fn svc_discover(self: &Rc<Self>) {
        let svc = self.svc();
        let id = self.lib.request_id();
        self.lib.show(vec![], "Discover new music");
        self.lib.count.set_text(&format!("Picked for you by {}", NAMES[svc]));
        self.status(&format!("Loading {}…", NAMES[svc]));
        self.lib.nd_shelves.borrow_mut().clear();
        self.load_playlists();
        if svc == 1 {
            self.load_nd_account();
        }
        let services = self.services.clone();
        let a = self.clone();
        self.services.task(
            async move { services.dispatch(svc, "home", vec![]).await },
            move |result| {
                if !a.lib.is_current(id) || a.svc() != svc {
                    return;
                }
                match result {
                    Ok(Value::Array(list)) => {
                        let mut parsed: Vec<(String, Vec<Track>, Option<String>)> = list
                            .iter()
                            .filter_map(|s| {
                                let title = s["title"].as_str()?.to_owned();
                                let items = services::items(svc, &s["items"]);
                                let more = s
                                    .pointer("/more/id")
                                    .and_then(Value::as_str)
                                    .map(String::from);
                                (!items.is_empty()).then_some((title, items, more))
                            })
                            .collect();
                        if parsed.is_empty() {
                            let flat = services::items(svc, &Value::Array(list));
                            if !flat.is_empty() {
                                parsed.push(("Discover new music".into(), flat, None));
                            }
                        }
                        if parsed.is_empty() {
                            a.lib.show(vec![], "Discover new music");
                            a.status("No items available");
                            return;
                        }
                        a.lib.nd_shelves.replace(parsed);
                        a.show_nd_shelf(0);
                    }
                    Err(soranix_core::error::CoreError::Auth(_)) => {
                        a.status(&format!("Connect to {} first.", NAMES[svc]));
                    }
                    Err(_) => {
                        a.status("Unable to load. Check the server, credentials and network.");
                    }
                    _ => a.status("Unable to load Discover."),
                }
            },
        );
    }
    fn show_nd_shelf(self: &Rc<Self>, index: usize) {
        let svc = self.svc();
        let shelves = self.lib.nd_shelves.borrow().clone();
        let Some((_, rows, more_id)) = shelves.get(index).cloned() else {
            return;
        };
        self.lib.nd_shelf_idx.set(index);
        self.show_cards(
            rows,
            "Discover new music",
            &format!("Picked for you by {}", NAMES[svc]),
        );
        if let Some(m) = more_id {
            self.lib.next.replace(Some(format!("shelf:{m}")));
        }
        if shelves.len() > 1 {
            let a = self.clone();
            self.show_tabs(
                shelves.into_iter().map(|(t, _, _)| t).collect(),
                index,
                move |i| a.show_nd_shelf(i),
            );
        }
    }
    fn nd_load_more_shelf(self: &Rc<Self>, more_id: String) {
        let idx = self.lib.nd_shelf_idx.get();
        let services = self.services.clone();
        let a = self.clone();
        let id = self.lib.request_id();
        self.status("Loading more…");
        self.services.task(
            async move {
                services
                    .dispatch(1, "shelfMore", vec![json!(more_id)])
                    .await
            },
            move |res| {
                if !a.lib.is_current(id) || a.svc() != 1 {
                    return;
                }
                if let Ok(v) = res {
                    let extra = services::items(1, &v);
                    if !extra.is_empty() {
                        let mut shelves = a.lib.nd_shelves.borrow_mut();
                        if let Some((_, items, _)) = shelves.get_mut(idx) {
                            let seen: HashSet<String> =
                                items.iter().map(|t| t.id.clone()).collect();
                            items.extend(extra.into_iter().filter(|t| !seen.contains(&t.id)));
                        }
                    }
                    a.show_nd_shelf(idx);
                } else {
                    a.status("Could not load more items");
                }
            },
        );
    }
    pub(super) fn show_cards(self: &Rc<Self>, rows: Vec<Track>, heading: &str, sub: &str) {
        let l = &self.lib;
        let id = l.request_id();
        l.show(rows.clone(), heading);
        l.cards_mode.set(true);
        l.count.set_text(sub);
        self.status(&format!(
            "{} {}",
            rows.len(),
            if rows.len() == 1 { "item" } else { "items" }
        ));
        self.render_cards_grid(id, &rows);
    }
    fn render_cards_grid(self: &Rc<Self>, id: usize, rows: &[Track]) {
        let l = &self.lib;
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
            let a = self.clone();
            b.connect_button_press_event(move |_, e| {
                if e.button() == 3 {
                    a.lib.table.select(i);
                    a.more();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            b.set_widget_name("card");
            b.set_tooltip_text(Some(&t.label()));
            let box_ = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let art = gtk::Image::new();
            art.set_size_request(142, 142);
            box_.add(&art);
            let sub_text = if !t.artist.is_empty() {
                &t.artist
            } else {
                &t.album
            };
            for (value, name) in [(&t.title, "card-title"), (sub_text, "card-sub")] {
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
    fn yt_tabs(self: &Rc<Self>, labels: Vec<String>, active: usize, discover: bool) {
        let a = self.clone();
        self.show_tabs(labels, active, move |i| {
            if discover {
                a.show_shelf(i)
            } else {
                let q = a.lib.query.text().to_string();
                a.yt_find(q, i, false)
            }
        });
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
        let shelves = self.lib.shelves.borrow().clone();
        let Some((_, rows)) = shelves.get(index) else {
            return;
        };
        self.show_cards(rows.clone(), "Discover new music", "YouTube Music");
        self.yt_tabs(shelves.iter().map(|s| s.0.clone()).collect(), index, true);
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
                let raw_copy = bytes.clone();
                let rgb = tokio::task::spawn_blocking(move || {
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
                .ok()
                .flatten();
                Some((rgb, raw_copy))
            },
            move |decoded| {
                if !a.lib.is_current(id) {
                    return;
                }
                if let (Some(pic), Some((rgb, raw))) = (image.upgrade(), decoded) {
                    let pix = if let Some(data) = rgb {
                        Some(gtk::gdk_pixbuf::Pixbuf::from_mut_slice(
                            data,
                            gtk::gdk_pixbuf::Colorspace::Rgb,
                            false,
                            8,
                            142,
                            142,
                            426,
                        ))
                    } else {
                        skin::decode_square_fallback(&raw, 142)
                    };
                    if let Some(pix) = pix {
                        pic.set_from_pixbuf(Some(&pix));
                    }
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
        let fallback_cover = track.cover.clone();
        let is_album = track.kind == "album";
        self.lib.show(vec![], &title);
        self.status("Loading…");
        let a = self.clone();
        self.services.task(ytm::browse(track.id.clone()), move |r| {
            if !a.lib.is_current(id) {
                return;
            }
            match r {
                Ok(mut rows) => {
                    for row in &mut rows {
                        if row.cover.is_empty() && !fallback_cover.is_empty() {
                            row.cover = fallback_cover.clone();
                        }
                        if is_album && row.album.is_empty() {
                            row.album = title.clone();
                        }
                    }
                    a.lib.show(rows, &title)
                }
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
