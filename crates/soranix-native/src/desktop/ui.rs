use super::*;
use gtk::{cairo, CellRendererText, ListStore, ScrolledWindow, TreeView, TreeViewColumn};
pub struct Table {
    pub tree: TreeView,
    pub scroll: ScrolledWindow,
    pub(super) model: ListStore,
    full: bool,
}
pub fn duration(ms: u64) -> String {
    if ms == 0 {
        String::new()
    } else {
        format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
    }
}
impl Table {
    pub fn new(full: bool) -> Self {
        let mut types = vec![String::static_type(); 5];
        types.push(gtk::gdk_pixbuf::Pixbuf::static_type());
        types.push(String::static_type());
        let model = ListStore::new(&types);
        let tree = TreeView::with_model(&model);
        if !full {
            tree.set_widget_name("playlist");
        }
        tree.set_headers_visible(full);
        tree.set_enable_search(false);
        tree.selection().set_mode(gtk::SelectionMode::Multiple);
        let widths = if full {
            [72, 110, 112, 110, 65]
        } else {
            [22, 370, 0, 0, 60]
        };
        for (i, name) in ["#", "Title", "Artist", "Album", "Time"].iter().enumerate() {
            if widths[i] == 0 {
                continue;
            }
            let col = TreeViewColumn::new();
            if full && i == 0 {
                let image = gtk::CellRendererPixbuf::new();
                image.set_fixed_size(32, 21);
                gtk::prelude::TreeViewColumnExt::pack_start(&col, &image, false);
                gtk::prelude::TreeViewColumnExt::add_attribute(&col, &image, "pixbuf", 5);
            }
            let r = CellRendererText::new();
            r.set_ypad(1);
            r.set_ellipsize(gtk::pango::EllipsizeMode::End);
            if i == 0 || i == 4 {
                r.set_xalign(1.)
            }
            gtk::prelude::TreeViewColumnExt::pack_start(&col, &r, true);
            gtk::prelude::TreeViewColumnExt::add_attribute(&col, &r, "text", i as i32);
            if !full {
                gtk::prelude::TreeViewColumnExt::add_attribute(&col, &r, "foreground", 6);
            }
            col.set_title(name);
            col.set_sizing(gtk::TreeViewColumnSizing::Fixed);
            col.set_fixed_width(widths[i]);
            col.set_resizable(full);
            if i == 1 || (full && (i == 2 || i == 3)) {
                col.set_expand(true)
            }
            tree.append_column(&col);
        }
        let scroll = ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.add(&tree);
        Self {
            tree,
            scroll,
            model,
            full,
        }
    }
    pub fn fill(&self, ts: &[Track]) {
        self.fill_indices(ts, &(0..ts.len()).collect::<Vec<_>>())
    }
    pub fn fill_indices(&self, ts: &[Track], indices: &[usize]) {
        self.model.clear();
        for (row, i) in indices.iter().enumerate() {
            let t = &ts[*i];
            let name = if self.full {
                t.title.clone()
            } else {
                t.label()
            };
            let color = COLORS.get(t.service).copied().unwrap_or(COLORS[0]);
            self.model.insert_with_values(
                None,
                &[
                    (
                        0,
                        &format!("{}{}", row + 1, if self.full { "" } else { "." }),
                    ),
                    (1, &name),
                    (2, &t.artist),
                    (3, &t.album),
                    (4, &duration(t.dur)),
                    (6, &color),
                ],
            );
        }
    }
    pub fn selected(&self) -> Vec<usize> {
        self.tree
            .selection()
            .selected_rows()
            .0
            .iter()
            .filter_map(|p| p.indices().first().map(|i| *i as usize))
            .collect()
    }
    pub fn select(&self, i: usize) {
        self.tree.selection().unselect_all();
        let path = gtk::TreePath::from_indicesv(&[i as i32]);
        self.tree.selection().select_path(&path);
        self.tree
            .scroll_to_cell(Some(&path), TreeViewColumn::NONE, false, 0., 0.)
    }
}
pub fn button(label: &str, f: impl Fn() + 'static) -> gtk::Button {
    let b = plain_button(label, f);
    classic_button(&b);
    b
}
pub fn plain_button(label: &str, f: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.connect_clicked(move |_| f());
    b
}
pub fn put(container: &gtk::Fixed, widget: &impl IsA<gtk::Widget>, x: i32, y: i32, w: i32, h: i32) {
    widget.set_size_request(w, h);
    container.put(widget, x, y)
}
pub fn menu(actions: Vec<(String, Box<dyn Fn()>)>) {
    let m = popup::popup();
    for (name, cb) in actions {
        let item = gtk::MenuItem::with_label(&name);
        item.connect_activate(move |_| cb());
        m.append(&item)
    }

    m.show_all();
    m.popup_easy(0, gtk::current_event_time());
}
pub type Actions = Vec<(String, Box<dyn Fn()>)>;
pub fn frame(p: &Player, c: &cairo::Context, title: &str, w: i32, h: i32) {
    if p.classic && w > 275 {
        return super::classic::frame(p, c, title, w, h);
    }
    let pal = skin::palette(&p.art);
    let rgb = |[r, g, b]: [u8; 3]| (r as f64 / 255., g as f64 / 255., b as f64 / 255.);
    if p.art.contains_key("gen") {
        let b = skin::blitter(&p.art, c);
        for i in (0..w).step_by(25) {
            b("gen", 104, 0, 25, 20, i, 0);
            b("gen", 127, 72, 25, 14, i, h - 14)
        }
        for i in (20..h - 14).step_by(29) {
            b("gen", 127, 42, 11, 29, 0, i);
            b("gen", 139, 42, 8, 29, w - 8, i)
        }
        b("gen", 0, 0, 25, 20, 0, 0);
        b("gen", 130, 0, 25, 20, w - 25, 0);
        b("gen", 0, 42, 125, 14, 0, h - 14);
        b("gen", 0, 57, 125, 14, w - 125, h - 14);
        b("gen", 148, 42, 9, 9, w - 11, 3);
        c.select_font_face("Arial", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        c.set_font_size(if w > 275 { 14. } else { 9. });
        let width = c.text_extents(title).map(|t| t.width()).unwrap_or(100.);
        let x = (w as f64 - width) / 2.;
        let (pr, pg, pb) = rgb(pal.panel);
        c.set_source_rgb(pr * 0.72, pg * 0.72, pb * 0.72);
        c.rectangle(x - 6., 1., width + 12., if w > 275 { 20. } else { 12. });
        let _ = c.fill();
        let (lr, lg, lb) = rgb(pal.label);
        c.set_source_rgb(lr, lg, lb);
        c.move_to(x, if w > 275 { 16. } else { 12. });
        let _ = c.show_text(title);
        return;
    }
    // Skin has no gen.bmp: draw a matching beveled frame from its sampled palette.
    let (pr, pg, pb) = rgb(pal.panel);
    let (hr, hg, hb) = rgb(pal.head);
    let (hir, hig, hib) = rgb(pal.border_hi);
    let (lor, log, lob) = rgb(pal.border_lo);
    let (lr, lg, lb) = rgb(pal.label);
    let wf = w as f64;
    let hf = h as f64;
    // Outer body fill (titlebar + rails + bottom bar)
    c.set_source_rgb(pr, pg, pb);
    c.rectangle(0., 0., wf, 20.);
    c.rectangle(0., 20., 11., (hf - 34.).max(0.));
    c.rectangle(wf - 8., 20., 8., (hf - 34.).max(0.));
    c.rectangle(0., hf - 14., wf, 14.);
    let _ = c.fill();
    // Titlebar subtle gradient
    let grad = cairo::LinearGradient::new(0., 0., 0., 20.);
    grad.add_color_stop_rgb(0., hir * 0.85, hig * 0.85, hib * 0.85);
    grad.add_color_stop_rgb(0.45, hr, hg, hb);
    grad.add_color_stop_rgb(1., lor * 0.9, log * 0.9, lob * 0.9);
    let _ = c.set_source(&grad);
    c.rectangle(1., 1., wf - 2., 18.);
    let _ = c.fill();
    // Outer 3D bevel
    c.set_line_width(1.);
    c.set_source_rgb(hir, hig, hib);
    c.move_to(0.5, hf - 0.5);
    c.line_to(0.5, 0.5);
    c.line_to(wf - 0.5, 0.5);
    let _ = c.stroke();
    c.set_source_rgb(lor, log, lob);
    c.move_to(wf - 0.5, 0.5);
    c.line_to(wf - 0.5, hf - 0.5);
    c.line_to(0.5, hf - 0.5);
    let _ = c.stroke();
    // Title text + Winamp-style decorative horizontal bars
    c.select_font_face("Arial", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    c.set_font_size(if w > 275 { 13. } else { 9. });
    let width = c.text_extents(title).map(|t| t.width()).unwrap_or(100.);
    let tx = (wf - width) / 2.;
    for (x0, x1) in [(12., tx - 10.), (tx + width + 10., wf - 18.)] {
        if x1 > x0 + 6. {
            for dy in [6.5, 10.5, 14.5] {
                c.set_source_rgb(hir, hig, hib);
                c.move_to(x0, dy);
                c.line_to(x1, dy);
                let _ = c.stroke();
                c.set_source_rgb(lor, log, lob);
                c.move_to(x0, dy + 1.);
                c.line_to(x1, dy + 1.);
                let _ = c.stroke();
            }
        }
    }
    c.set_source_rgb(lr, lg, lb);
    c.move_to(tx, if w > 275 { 15. } else { 12. });
    let _ = c.show_text(title);
    // Beveled close button at (w - 11, 3, 9, 9)
    let bx = wf - 12.;
    c.set_source_rgb(pr, pg, pb);
    c.rectangle(bx, 4., 9., 9.);
    let _ = c.fill();
    c.set_source_rgb(hir, hig, hib);
    c.rectangle(bx + 0.5, 4.5, 8., 8.);
    let _ = c.stroke();
    c.set_source_rgb(lr, lg, lb);
    c.move_to(bx + 2.5, 6.5);
    c.line_to(bx + 6.5, 10.5);
    c.move_to(bx + 6.5, 6.5);
    c.line_to(bx + 2.5, 10.5);
    let _ = c.stroke();
}
pub fn workarea() -> gtk::gdk::Rectangle {
    gtk::gdk::Display::default()
        .and_then(|d| d.primary_monitor().or_else(|| d.monitor(0)))
        .map(|m| m.workarea())
        .unwrap_or_else(|| gtk::gdk::Rectangle::new(0, 0, 1366, 768))
}
impl App {
    pub fn apply_window_shapes(&self) {
        let p = self.p.borrow();
        let rolled = self.rolls.borrow();
        for (idx, polys, base_h) in [
            (
                0usize,
                if p.shaded {
                    &p.regions.windowshade
                } else {
                    &p.regions.normal
                },
                if p.shaded { 14 } else { 116 },
            ),
            (
                4usize,
                if rolled.contains_key(&4) {
                    &p.regions.equalizer_ws
                } else {
                    &p.regions.equalizer
                },
                if rolled.contains_key(&4) { 14 } else { 116 },
            ),
        ] {
            let Some(win) = self.windows.get(idx) else {
                continue;
            };
            let w = self.views[idx].width_request();
            let h = self.views[idx].height_request();
            let shape = skin::build_shape_region(polys, 275, base_h, w, h);
            win.shape_combine_region(shape.as_ref());
            win.input_shape_combine_region(shape.as_ref());
        }
    }
    pub fn theme(&self) {
        self.apply_lyrics_theme();
        let p = self.p.borrow();
        let pal = skin::palette(&p.art);
        let css = include_str!("player.css")
            .replace(
                "CLASSIC_PANEL",
                if p.classic {
                    "linear-gradient(#39394e,#242536)"
                } else {
                    "PANEL"
                },
            )
            .replace(
                "CLASSIC_BUTTON",
                if p.classic {
                    "linear-gradient(#c2c2d2,#8b8ca3)"
                } else {
                    "HEADBG"
                },
            )
            .replace("CLASSIC_INK", if p.classic { "#1b2031" } else { "LABEL" })
            .replace("ACCENT", COLORS[p.service])
            .replace("PANEL", &skin::hex(pal.panel))
            .replace("FIELD", &skin::hex(pal.field))
            .replace("HEADBG", &skin::hex(pal.head))
            .replace("LABEL", &skin::hex(pal.label))
            .replace("SELECTED", &skin::hex(pal.selected));
        drop(p);
        if let Err(e) = self.css.load_from_data(css.as_bytes()) {
            eprintln!("{e}")
        }
        self.apply_window_shapes();
        self.redraw();
    }
    pub fn layout(&self, restore: bool) {
        if !restore {
            self.rolls.borrow_mut().clear();
            self.p.borrow_mut().shaded = false;
            self.panels.borrow()[&0].grip.show();
        }
        let cfg = self.cfg.borrow();
        let screen = workarea();
        let (x, y) = (screen.x() + 10, screen.y() + 10);
        let right = x + 562;
        let defaults = [
            (x, y),
            (right, y + 480),
            (x, y + 476),
            (right, y),
            (x, y + 238),
            (right + 490, y + 480),
            (right, y + 480),
        ];
        let visible = [
            true,
            false,
            true,
            true,
            true,
            self.library_width >= 1020 && screen.height() >= 798,
            screen.height() >= 980,
        ];
        // Older previews stored six windows with Up Next in the equalizer slot.
        let restore = restore && cfg.positions.len() == self.windows.len();
        for (i, w) in self.windows.iter().enumerate() {
            let size = if restore {
                cfg.sizes.get(i).copied()
            } else {
                None
            };
            let (sw, sh) = size.unwrap_or(
                [
                    (550, 232),
                    (550, 232),
                    (550, self.playlist_height),
                    (self.library_width, 470),
                    (550, 232),
                    (550, 308),
                    (480, 500),
                ][i],
            );
            self.resize_panel(i, sw, sh);
            let (l, t) = if restore {
                cfg.positions[i]
            } else {
                defaults[i]
            };
            let (width, height) = (
                self.views[i].width_request(),
                self.views[i].height_request(),
            );
            let l = l.clamp(screen.x(), screen.x() + (screen.width() - width).max(0));
            let t = t.clamp(screen.y(), screen.y() + (screen.height() - height).max(0));
            self.hidden_pos.borrow_mut().insert(i, (l, t));
            w.move_(l, t);
            w.child().unwrap().show_all();
            if i == 3 && self.lib.sp_login.visible.get() {
                self.set_sp_login_visible(true);
            }
            if i == 6 {
                self.reflow_now();
            }
            w.set_visible(
                i == 0
                    || if restore {
                        cfg.visible.get(i).copied().unwrap_or(visible[i])
                    } else {
                        visible[i]
                    },
            );
            if restore && cfg.rolled.contains(&i) {
                self.shade(i);
            }
        }
        let mut p = self.p.borrow_mut();
        p.list_visible = self.windows[2].is_visible();
        p.eq_visible = self.windows[4].is_visible();
        drop(p);
        self.apply_window_shapes();
    }
    pub fn setup(self: &Rc<Self>) {
        self.connect_window_group();
        for (i, w) in self.windows.iter().enumerate() {
            let a = self.clone();
            let weak = Rc::downgrade(self);
            w.connect_configure_event(move |w, _| {
                if w.is_mapped() {
                    if let Some(a) = weak.upgrade() {
                        a.hidden_pos.borrow_mut().insert(i, w.position());
                    }
                }
                false
            });
            let weak = Rc::downgrade(self);
            w.connect_show(move |w| {
                if let Some(a) = weak.upgrade() {
                    if let Some((x, y)) = a.hidden_pos.borrow().get(&i).copied() {
                        w.move_(x, y)
                    }
                }
            });
            w.drag_dest_set(
                gtk::DestDefaults::ALL,
                &[gtk::TargetEntry::new(
                    "text/uri-list",
                    gtk::TargetFlags::OTHER_APP,
                    0,
                )],
                gtk::gdk::DragAction::COPY,
            );
            w.connect_drag_data_received(move |_, _, _, _, data, _, _| {
                let mut files = vec![];
                let mut folders = vec![];
                for uri in data.uris() {
                    if let Some(t) = catalog::link(&uri) {
                        a.show_link(t);
                        return;
                    }
                    let Some(path) = url::Url::parse(&uri)
                        .ok()
                        .and_then(|url| url.to_file_path().ok())
                    else {
                        continue;
                    };
                    if path.is_dir() {
                        folders.push(path)
                    } else if path.is_file() {
                        if path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("wsz"))
                        {
                            a.import_skin(&path)
                        } else {
                            files.push(path)
                        }
                    }
                }
                if !folders.is_empty() {
                    let mut cfg = a.cfg.borrow_mut();
                    for folder in folders {
                        if !cfg.folders.contains(&folder) {
                            cfg.folders.push(folder)
                        }
                    }
                    drop(cfg);
                    if files.is_empty() {
                        a.service(0)
                    }
                }
                if !files.is_empty() {
                    a.add_files(files, true)
                }
            });
            let a = self.clone();
            w.connect_delete_event(move |_, _| {
                if i == 0 {
                    a.close_player()
                } else {
                    a.toggle(i)
                }
                glib::Propagation::Stop
            });
            let a = self.clone();
            w.connect_key_press_event(move |_, e| {
                use gtk::gdk::keys::constants as key;
                if e.state().contains(gtk::gdk::ModifierType::CONTROL_MASK) {
                    match e.keyval() {
                        key::p => {
                            a.settings_menu();
                            return glib::Propagation::Stop;
                        }
                        key::m => {
                            a.mini_mode();
                            return glib::Propagation::Stop;
                        }
                        _ => {}
                    }
                }
                if e.state().contains(gtk::gdk::ModifierType::MOD1_MASK) && e.keyval() == key::g {
                    a.toggle(4);
                    return glib::Propagation::Stop;
                }

                if i == 2 && matches!(e.keyval(), key::Delete | key::BackSpace) {
                    a.remove_selected();
                    return glib::Propagation::Stop;
                }
                if i == 3 && !e.state().contains(gtk::gdk::ModifierType::CONTROL_MASK) {
                    return glib::Propagation::Proceed;
                }
                if i != 3
                    && !e.state().intersects(
                        gtk::gdk::ModifierType::CONTROL_MASK
                            | gtk::gdk::ModifierType::MOD1_MASK
                            | gtk::gdk::ModifierType::SUPER_MASK,
                    )
                {
                    let op = match e.keyval() {
                        key::z => Some(0),
                        key::x => Some(1),
                        key::c => Some(2),
                        key::v => Some(3),
                        key::b => Some(4),
                        key::l => Some(5),
                        _ => None,
                    };
                    if let Some(op) = op {
                        a.transport(op);
                        return glib::Propagation::Stop;
                    }
                    match e.keyval() {
                        key::s => a.click(0, 181, 96, false),
                        key::r => a.click(0, 219, 96, false),
                        key::Left | key::Right => {
                            let (pos, len) = a.p.borrow().time();
                            if len > 1 {
                                a.seek_to(
                                    (pos as f64
                                        + if e.keyval() == key::Right { 5e9 } else { -5e9 })
                                        / len as f64,
                                );
                            }
                        }
                        key::Up | key::Down => {
                            let vol = a.p.borrow().vol;
                            a.set_volume(vol + if e.keyval() == key::Up { 0.05 } else { -0.05 });
                        }
                        _ => {
                            return if e.keyval() == key::space {
                                let idle = a.p.borrow().state() == State::Null;
                                a.transport(if idle { 1 } else { 2 });
                                glib::Propagation::Stop
                            } else if e.keyval() == key::Escape && i > 0 {
                                a.toggle(i);
                                glib::Propagation::Stop
                            } else {
                                glib::Propagation::Proceed
                            }
                        }
                    }
                    return glib::Propagation::Stop;
                }
                match e.keyval() {
                    gtk::gdk::keys::constants::space => a.transport(2),
                    gtk::gdk::keys::constants::l => a.toggle(3),
                    gtk::gdk::keys::constants::p => a.toggle(2),
                    gtk::gdk::keys::constants::e => a.toggle(4),
                    gtk::gdk::keys::constants::Escape if i > 0 => a.toggle(i),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            });
            let v = &self.views[i];
            let fixed = gtk::Fixed::new();
            let mut input = v.clone();
            if i == 6 {
                // Only the skinned frame sets the window size. Long titles and lyrics
                // must never increase the top-level requisition beyond the drawn frame.
                let overlay = gtk::Overlay::new();
                overlay.add(v);
                overlay.add_overlay(&fixed);
                // The controls overlay owns the input window above the frame.
                // Put a transparent title strip above it for the shared drag/X handlers.
                input = gtk::DrawingArea::new();
                input.set_valign(gtk::Align::Start);
                input.set_height_request(26);
                input.set_app_paintable(true);
                overlay.add_overlay(&input);
                w.add(&overlay);
            } else {
                fixed.put(v, 0, 0);
                w.add(&fixed);
            }
            let a = self.clone();
            v.connect_draw(move |view, c| {
                let (width, height) = (view.width_request(), view.height_request());
                let p = a.p.borrow();
                let _ = c.save();
                match i {
                    0 => {
                        let z = width as f64 / 550.;
                        c.scale(z, z);
                        p.draw(c);
                        if !p.shaded {
                            skin::options(c, a.cfg.borrow().on_top, width >= 550)
                        }
                    }
                    1 => {
                        c.scale(2., 2.);
                        frame(&p, c, "SORANIX UP NEXT", 275, 116)
                    }
                    2 => skin::playlist(&p, c, width / 2, height.max(222) / 2 - 38),
                    3 => frame(&p, c, "SORANIX LIBRARY", width, height),
                    4 => skin::equalizer(&p, c),
                    6 => frame(&p, c, "SORANIX NOW PLAYING", width, height),
                    _ => {
                        frame(&p, c, "VISUALIZER", width, height);
                        a.draw_visual(&p, c, width, height);
                    }
                }
                let _ = c.restore();
                if matches!(i, 0 | 2 | 3 | 5 | 6)
                    && !(i == 0 && p.shaded)
                    && !a.rolls.borrow().contains_key(&i)
                {
                    resize::draw_grip(&p, c, width, height);
                }
                glib::Propagation::Stop
            });
            match i {
                1 => {
                    put(&fixed, &self.next.scroll, 25, 40, 503, 138);
                    let a = self.clone();
                    put(
                        &fixed,
                        &button("RELOAD", move || a.refresh_queue()),
                        25,
                        182,
                        88,
                        24,
                    );
                    let a = self.clone();
                    put(
                        &fixed,
                        &button("ADD", move || a.windows[3].present()),
                        119,
                        182,
                        56,
                        24,
                    );
                    let a = self.clone();
                    put(
                        &fixed,
                        &button("QUEUE", move || a.windows[2].present()),
                        181,
                        182,
                        76,
                        24,
                    );
                }
                2 => put(
                    &fixed,
                    &self.playlist.scroll,
                    24,
                    30,
                    512,
                    self.playlist_height - 106,
                ),
                3 => self.library_layout(&fixed),
                6 => self.song_layout(&fixed),
                5 => {
                    for (j, label) in ["PREV", "NEXT", "RANDOM"].iter().enumerate() {
                        let a = self.clone();
                        put(
                            &fixed,
                            &button(label, move || {
                                a.cycle_visual(j);
                            }),
                            14 + j as i32 * 61,
                            276,
                            if j == 2 { 80 } else { 56 },
                            22,
                        );
                    }
                }
                _ => {}
            }
            if matches!(i, 0 | 2 | 3 | 5 | 6) {
                self.install_grip(i, &fixed);
            }
            let v = &input;
            v.add_events(
                gtk::gdk::EventMask::BUTTON_PRESS_MASK
                    | gtk::gdk::EventMask::BUTTON_RELEASE_MASK
                    | gtk::gdk::EventMask::BUTTON1_MOTION_MASK,
            );
            let a = self.clone();
            v.connect_button_press_event(move |_, e| {
                let (x, y) = e.position();
                let scale = if i == 0 {
                    550. / a.views[0].width_request() as f64
                } else {
                    1.
                };
                let (x, y) = ((x * scale) as i32, (y * scale) as i32);
                let w = &a.windows[i];
                if i == 0
                    && !a.p.borrow().shaded
                    && (20..38).contains(&x)
                    && (48..124).contains(&y)
                    && e.button() == 1
                {
                    if e.event_type() == gtk::gdk::EventType::ButtonPress {
                        a.player_option((y - 48) * 5 / 76)
                    }
                    return glib::Propagation::Stop;
                }
                if e.button() == 3 {
                    if i == 0 && (48..=196).contains(&x) && (86..=126).contains(&y) {
                        a.mini_menu()
                    } else if i == 5 {
                        a.visual_menu()
                    } else {
                        a.menu();
                    }
                    return glib::Propagation::Stop;
                }
                if i == 0 && e.button() == 1 && (48..=196).contains(&x) && (86..=126).contains(&y) {
                    let serial = a.mini_click.get().wrapping_add(1);
                    a.mini_click.set(serial);
                    if e.event_type() == gtk::gdk::EventType::DoubleButtonPress {
                        a.toggle(5)
                    } else if e.event_type() == gtk::gdk::EventType::ButtonPress {
                        let app = a.clone();
                        glib::timeout_add_local_once(Duration::from_millis(260), move || {
                            if app.mini_click.get() == serial {
                                let mut p = app.p.borrow_mut();
                                p.mini_vis = (p.mini_vis + 1) % 3;
                                drop(p);
                                app.views[0].queue_draw();
                            }
                        });
                    }
                    return glib::Propagation::Stop;
                }
                if y < [28, 40, 30, 26, 28, 26, 26][i] {
                    if x > (if i == 0 { 550 } else { w.size().0 })
                        - if matches!(i, 3 | 5 | 6) { 22 } else { 24 }
                    {
                        if i == 0 {
                            a.close_player()
                        } else {
                            a.toggle(i)
                        }
                    } else if i == 0 && x < 36 {
                        a.menu()
                    } else if i == 0 && x >= 506
                        || matches!(i, 2 | 4) && x > w.size().0 - 50
                        || e.event_type() == gtk::gdk::EventType::DoubleButtonPress
                    {
                        a.drag.take();
                        a.shade(i);
                    } else if i == 0 && x >= 486 {
                        a.minimize_group();
                    } else if e.button() == 1 {
                        a.begin_drag(i, e);
                    }
                } else {
                    // GTK also sends synthetic double/triple presses after the physical press.
                    if e.event_type() != gtk::gdk::EventType::ButtonPress {
                        return glib::Propagation::Stop;
                    }
                    a.click(i, x / 2, y / 2, false)
                }
                glib::Propagation::Stop
            });
            let a = self.clone();
            v.add_events(gtk::gdk::EventMask::SCROLL_MASK);
            v.connect_scroll_event(move |_, e| {
                let sign = match e.direction() {
                    gtk::gdk::ScrollDirection::Up => 1.,
                    gtk::gdk::ScrollDirection::Down => -1.,
                    _ => return glib::Propagation::Proceed,
                };
                let mut p = a.p.borrow_mut();
                if i == 4 {
                    let x = e.position().0 as i32 / 2;
                    if let Some((idx, _)) = skin::sliders()
                        .enumerate()
                        .find(|(_, xx)| x >= *xx && x < *xx + 14)
                    {
                        p.gains[idx] = (p.gains[idx] + sign).clamp(-12., 12.);
                        a.remember_eq(&p)
                    }
                } else if i == 0 {
                    let v = p.vol;
                    drop(p);
                    a.set_volume(v + sign * 0.03);
                    return glib::Propagation::Stop;
                }
                p.apply();
                a.redraw();
                glib::Propagation::Stop
            });
            let a = self.clone();
            v.connect_button_release_event(move |_, _| {
                a.drag.take();
                glib::Propagation::Proceed
            });
            let a = self.clone();
            v.connect_motion_notify_event(move |_, e| {
                if !e.state().contains(gtk::gdk::ModifierType::BUTTON1_MASK) {
                    return glib::Propagation::Proceed;
                }
                if a.move_drag(e.root()) {
                    return glib::Propagation::Stop;
                }
                let (x, y) = e.position();
                let z = if i == 0 {
                    275. / a.views[0].width_request() as f64
                } else {
                    0.5
                };
                a.click(i, (x * z) as i32, (y * z) as i32, true);
                glib::Propagation::Stop
            });
        }
        for (i, t) in [&self.playlist, &self.next].iter().enumerate() {
            let a = self.clone();
            t.tree.connect_row_activated(move |_, path, _| {
                let row = path.indices()[0] as usize;
                let mut p = a.p.borrow_mut();
                let index = if i == 0 {
                    row
                } else {
                    let Some(&idx) = p.queue.upcoming().get(row) else {
                        return;
                    };
                    idx
                };
                p.queue.select(index);
                drop(p);
                a.play()
            });
        }
    }
    pub(super) fn set_volume(self: &Rc<Self>, v: f64) {
        let v = v.clamp(0., 1.);
        let mut p = self.p.borrow_mut();
        p.vol = v;
        p.apply();
        drop(p);
        if !self.external_command("Volume", Some(v)) {
            self.spotify_web_command("Volume", Some(v));
        }
        self.redraw();
    }
    fn seek_to(self: &Rc<Self>, f: f64) {
        let f = f.clamp(0., 1.);
        if !self.librespot_command("Seek", Some(f))
            && !self.external_command("Seek", Some(f))
            && !self.spotify_web_command("Seek", Some(f))
        {
            self.p.borrow().a.seek(f);
        }
    }
    pub(super) fn transport(self: &Rc<Self>, n: i32) {
        let (state, external, sp_connect, solo, pos) = {
            let p = self.p.borrow();
            (
                p.state(),
                p.external.is_some(),
                self.catalog.has_connect_device(),
                p.queue.tracks.len() == 1,
                p.time().0,
            )
        };
        match n {
            0 if pos > 3_000_000_000 => self.seek_to(0.),
            0 | 4 if (external || sp_connect) && solo => {
                let act = if n == 0 { "Previous" } else { "Next" };
                if !self.external_command(act, None) {
                    self.spotify_web_command(act, None);
                }
            }
            0 | 4 => self.advance(n == 0, false),
            1 if state == State::Playing => self.seek_to(0.),
            1 if external || sp_connect => {
                if !self.external_command("Play", None) {
                    self.spotify_web_command("Play", None);
                }
            }
            1 if state == State::Paused => self.pause(),
            1 if self.librespot_command("Play", None) => {}
            1 => {
                if self.p.borrow().queue.current().is_none() && self.svc() == 0 {
                    let resume = self.cfg.borrow_mut().cue.take();
                    if let Some((file, pos)) = resume {
                        if let Some(t) = Track::file(&file) {
                            self.replace(vec![t], Some(0));
                            let id = self.play_id.get();
                            let a = self.clone();
                            glib::timeout_add_local_once(Duration::from_millis(400), move || {
                                if a.play_id.get() == id {
                                    let len = a.p.borrow().time().1;
                                    if len > pos {
                                        a.seek_to(pos as f64 / len as f64);
                                    }
                                }
                            });
                            return;
                        }
                    }
                }
                let start = self.playlist.selected().first().copied().unwrap_or(0);
                let svc = self.svc();
                let row = self
                    .p
                    .borrow()
                    .queue
                    .tracks
                    .iter()
                    .enumerate()
                    .skip(start)
                    .find(|(_, t)| t.service == svc)
                    .map(|(i, _)| i);
                if let Some(row) = row {
                    self.p.borrow_mut().queue.select(row);
                    self.play();
                } else {
                    self.status(&format!("No {} songs in the playlist", NAMES[svc]));
                }
            }
            2 => self.pause(),
            3 => {
                if !self.external_command("Stop", None) {
                    self.spotify_web_command("Stop", None);
                }
                self.stop();
            }
            _ => self.toggle(3),
        }
    }
    fn mini_menu(self: &Rc<Self>) {
        let a = self;
        let mut actions: Vec<(String, Box<dyn Fn()>)> = vec![];
        for (k, label) in ["Spectrum analyzer (bars)", "Oscilloscope", "Off"]
            .iter()
            .enumerate()
        {
            let app = a.clone();
            let prefix = if a.p.borrow().mini_vis as usize == k {
                "✓ "
            } else {
                ""
            };
            actions.push((
                format!("{prefix}{label}"),
                Box::new(move || {
                    app.p.borrow_mut().mini_vis = k as u8;
                    app.views[0].queue_draw()
                }),
            ));
        }
        menu(actions)
    }
    fn player_option(self: &Rc<Self>, index: i32) {
        match index {
            0 => self.settings_menu(),
            1 => self.toggle_top(),
            2 => {
                let info = {
                    let p = self.p.borrow();
                    p.queue.current().map(|t| {
                        format!(
                            "{}\n{}\n{}\n{}    {}",
                            t.title,
                            t.artist,
                            t.album,
                            duration(t.dur),
                            NAMES[t.service]
                        )
                    })
                };
                self.info(
                    "Song information",
                    info.as_deref().unwrap_or("No song selected"),
                )
            }
            3 => self.size(if self.views[0].width_request() >= 550 {
                275
            } else {
                550
            }),
            _ => self.mini_menu(),
        }
    }
    fn click(self: &Rc<Self>, i: usize, x: i32, y: i32, drag: bool) {
        if i == 5 && !drag {
            self.cycle_visual(1);
            return;
        }
        if i == 4 {
            if y >= 37 && y <= 103 {
                if let Some((idx, _)) = skin::sliders()
                    .enumerate()
                    .find(|(_, xx)| x >= *xx && x < *xx + 14)
                {
                    let mut p = self.p.borrow_mut();
                    p.gains[idx] = ((69 - y) as f64 * 12. / 26.).clamp(-12., 12.);
                    p.apply();
                    self.remember_eq(&p);
                    self.redraw()
                }
            } else if !drag && (17..=31).contains(&y) {
                if x >= 215 {
                    self.presets()
                } else {
                    let mut p = self.p.borrow_mut();
                    if (14..40).contains(&x) {
                        p.enabled = !p.enabled
                    } else if (40..73).contains(&x) {
                        p.auto = !p.auto;
                        if !p.auto {
                            p.gains = self.cfg.borrow().base_eq;
                        } else {
                            self.cfg.borrow_mut().base_eq = p.gains;
                        }
                        self.status(if p.auto {
                            "EQ Auto stores settings per song"
                        } else {
                            "EQ Auto off"
                        })
                    }
                    p.apply();
                    self.remember_eq(&p);
                    self.redraw()
                }
            }
            return;
        }
        if i == 2 && !drag && y >= self.views[2].height_request() / 2 - 38 {
            if self.p.borrow().classic {
                let w = self.views[2].width_request() / 2;
                let dy = y - (self.views[2].height_request() / 2 - 38);
                if (10..=27).contains(&dy) {
                    match x {
                        13..=33 => self.files(false),
                        38..=58 => self.remove_selected(),
                        63..=83 => self.playlist.tree.selection().select_all(),
                        88..=108 => self.menu(),
                        x if (w - 53..=w - 33).contains(&x) => self.open_list(),
                        x if (w - 28..=w - 8).contains(&x) => self.menu(),
                        x if dy >= 20 && (w - 150..w - 90).contains(&x) => {
                            self.transport((x - w + 150) / 10)
                        }
                        _ => {}
                    }
                }
                return;
            }
            let x = if x >= 125 {
                x - (self.views[2].width_request() / 2 - 275)
            } else {
                x
            };
            match x {
                14..=37 => self.files(false),
                43..=66 => self.remove_selected(),
                72..=95 => self.playlist.tree.selection().select_all(),
                101..=125 | 230..=255 => self.menu(),
                128..=187 => self.transport((x - 128) / 10),
                _ => {}
            }
            return;
        }
        if i != 0 {
            return;
        }
        match (x, y) {
            (18..=130, 90..=105) if !drag && self.p.borrow().classic => {
                self.transport((x - 18) / 23)
            }
            (107..=175, 57..=70) => {
                self.set_volume((x - 114) as f64 / 54.);
            }
            (177..=215, 57..=70) => {
                let mut p = self.p.borrow_mut();
                p.balance = ((x - 196) as f32 / 12.).clamp(-1., 1.);
                p.apply()
            }
            (16..=264, 72..=82) => {
                let f = (x - 30) as f64 / 219.;
                self.seek_to(f);
            }
            _ if drag => return,
            (38..=100, 25..=42) => {
                let mut p = self.p.borrow_mut();
                p.remaining = !p.remaining;
            }
            (16..=130, 88..=106) => self.transport((x - 16) / 23),
            (136..=158, 88..=106) => self.transport(5),
            (164..=209, 89..=104) => {
                self.p.borrow_mut().queue.toggle_shuffle();
                self.refresh_queue()
            }
            (210..=238, 89..=104) => {
                let mut p = self.p.borrow_mut();
                p.queue.repeat = !p.queue.repeat
            }
            (219..=241, 58..=70) => self.toggle(4),
            (242..=264, 58..=70) => self.toggle(2),
            (244..=274, 83..=115) => self.services_menu(),
            (107..=266, 21..=39) => self.windows[3].present(),
            (10..=104, 22..=64) => self.toggle(5),
            _ => {}
        }
        self.redraw()
    }
    fn remove_selected(&self) {
        let rows = self.playlist.selected();
        if rows.is_empty() {
            return;
        }
        let mut p = self.p.borrow_mut();
        let i = p.queue.index().unwrap_or(0);
        let mut tracks = p.queue.tracks.clone();
        for &r in rows.iter().rev() {
            tracks.remove(r);
        }
        p.queue.replace(tracks);
        p.queue.select(i - rows.iter().filter(|r| **r < i).count());
        drop(p);
        if rows.contains(&i) {
            self.stop()
        }
        self.refresh_queue()
    }
}

// Share the Now Playing face while keeping GTK's button, accelerator and accessibility behavior.
pub fn classic_button(b: &gtk::Button) {
    b.style_context().add_class("silver");
    b.connect_draw(|b, c| {
        let w = b.allocated_width();
        let h = b.allocated_height();
        let flags = b.state_flags();
        let down = flags.contains(gtk::StateFlags::ACTIVE);
        let lit = matches!(b.widget_name().as_str(), "now-lit" | "active") || down;
        let rect = |x: i32, y: i32, width: i32, height: i32, rgb: u32| {
            c.set_source_rgb(
                (rgb >> 16) as f64 / 255.,
                ((rgb >> 8) & 255) as f64 / 255.,
                (rgb & 255) as f64 / 255.,
            );
            c.rectangle(x as f64, y as f64, width as f64, height as f64);
            let _ = c.fill();
        };
        let (hi, lo) = if down {
            (0x525868, 0xf7fdff)
        } else {
            (0xf7fdff, 0x525868)
        };
        rect(0, 0, w, h, lo);
        rect(0, 0, w - 2, h - 2, hi);
        rect(
            2,
            2,
            w - 4,
            h - 4,
            if b.has_visible_focus() {
                0x334577
            } else {
                0x8995aa
            },
        );
        rect(
            4,
            4,
            w - 8,
            h - 8,
            if flags.contains(gtk::StateFlags::PRELIGHT) {
                0xe6f4ff
            } else {
                0xc6d2e1
            },
        );
        let caption = b
            .label()
            .unwrap_or_default()
            .trim_start_matches('_')
            .to_uppercase();
        let shift = if down { 1 } else { 0 };
        let icon = caption.chars().count() == 1;
        let left = if icon {
            5
        } else {
            if w < 60 {
                14
            } else {
                18
            }
        };
        if !icon {
            let size = if w < 60 { 6 } else { 8 };
            let y = (h - size) / 2 + shift;
            let x = left - size - 3 + shift;
            rect(x, y, size, size, 0x4d5766);
            rect(
                x + 2,
                y + 2,
                size - 2,
                size - 2,
                if lit { 0x72ff39 } else { 0x323444 },
            );
        }
        let available = (w - left - if icon { 5 } else { 8 }).max(1) as f64;
        let _ = c.save();
        c.rectangle(4., 4., (w - 8) as f64, (h - 8) as f64);
        c.clip();
        if b.is_sensitive() {
            c.set_source_rgb(0.16, 0.21, 0.28)
        } else {
            c.set_source_rgb(0.49, 0.53, 0.58)
        }
        if caption.chars().all(|ch| font::glyph(ch).is_some()) {
            let width = skin::glyph_width(&caption).max(1) as f64;
            let sx = (available / width).min(2.);
            let sy = if h >= 18 { 2. } else { 1. };
            let pad = if icon {
                ((available - width * sx) / 2.).round()
            } else {
                0.
            };
            c.translate(
                (left + shift) as f64 + pad,
                ((h as f64 - 5. * sy) / 2.).floor() + shift as f64,
            );
            c.scale(sx, sy);
            skin::display(c, &caption, 0, 0);
        } else {
            c.set_font_size(11.);
            if let Ok(ext) = c.text_extents(&caption) {
                c.translate((left + shift) as f64, ((h + 8) / 2 + shift) as f64);
                c.scale((available / ext.x_advance().max(1.)).min(1.), 1.);
                c.move_to(0., 0.);
                let _ = c.show_text(&caption);
            }
        }
        let _ = c.restore();
        glib::Propagation::Stop
    });
}

pub(super) fn classic_responses(dialog: &gtk::Dialog) {
    for id in [
        gtk::ResponseType::Close,
        gtk::ResponseType::Accept,
        gtk::ResponseType::Cancel,
    ] {
        if let Some(b) = dialog
            .widget_for_response(id)
            .and_then(|w| w.downcast::<gtk::Button>().ok())
        {
            classic_button(&b);
        }
    }
}
