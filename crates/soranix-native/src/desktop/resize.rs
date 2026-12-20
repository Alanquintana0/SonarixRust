use super::*;
use gtk::gdk;

pub struct Panel {
    pub(super) fixed: gtk::Fixed,
    initial: (i32, i32),
    children: Vec<(gtk::Widget, i32, i32, i32, i32)>,
    pub grip: gtk::EventBox,
}

pub fn draw_grip(p: &Player, c: &gtk::cairo::Context, width: i32, height: i32) {
    let (hi, lo) = if p.classic {
        ([0xa6, 0xa6, 0xc4], [0x14, 0x14, 0x22])
    } else {
        let pal = skin::palette(&p.art);
        let mix = |x: u8, y: u8| ((x as u16 * 2 + y as u16) / 3).min(255) as u8;
        let hi = [
            mix(pal.border_hi[0], pal.label[0]),
            mix(pal.border_hi[1], pal.label[1]),
            mix(pal.border_hi[2], pal.label[2]),
        ];
        (hi, pal.border_lo)
    };
    let _ = c.save();
    c.translate((width - 18) as f64, (height - 18) as f64);
    c.set_line_cap(gtk::cairo::LineCap::Round);
    for offset in [4.5, 9.0, 13.5] {
        c.set_source_rgba(
            lo[0] as f64 / 255.,
            lo[1] as f64 / 255.,
            lo[2] as f64 / 255.,
            0.65,
        );
        c.set_line_width(1.3);
        c.move_to(offset + 1., 17.);
        c.line_to(17., offset + 1.);
        let _ = c.stroke();

        c.set_source_rgba(
            hi[0] as f64 / 255.,
            hi[1] as f64 / 255.,
            hi[2] as f64 / 255.,
            0.88,
        );
        c.set_line_width(1.4);
        c.move_to(offset, 16.5);
        c.line_to(16.5, offset);
        let _ = c.stroke();
    }
    let _ = c.restore();
}

impl App {
    pub fn install_grip(self: &Rc<Self>, i: usize, f: &gtk::Fixed) {
        let view = &self.views[i];
        let initial = (view.width_request(), view.height_request());
        let children = f
            .children()
            .into_iter()
            .filter(|w| w != view)
            .map(|w| {
                let x = f.child_property(&w, "x");
                let y = f.child_property(&w, "y");
                let (width, height) = (w.width_request(), w.height_request());
                (w, x, y, width, height)
            })
            .collect();
        let grip = gtk::EventBox::new();
        grip.set_visible_window(false);
        grip.set_above_child(true);
        grip.set_tooltip_text(Some(if i == 0 {
            "Drag to scale player"
        } else {
            "Drag to resize"
        }));
        put(f, &grip, initial.0 - 18, initial.1 - 18, 18, 18);
        grip.add_events(
            gdk::EventMask::BUTTON_PRESS_MASK
                | gdk::EventMask::BUTTON1_MOTION_MASK
                | gdk::EventMask::ENTER_NOTIFY_MASK,
        );
        grip.connect_enter_notify_event(|_, e| {
            if let Some(w) = e.window() {
                w.set_cursor(gdk::Cursor::from_name(&w.display(), "se-resize").as_ref());
            }
            glib::Propagation::Proceed
        });
        let origin = Rc::new(Cell::new((0, 0)));
        let start = origin.clone();
        let v = view.clone();
        grip.connect_button_press_event(move |_, e| {
            let (x, y) = e.root();
            start.set((v.width_request() - x as i32, v.height_request() - y as i32));
            glib::Propagation::Stop
        });
        let v0 = view.clone();
        let weak = Rc::downgrade(self);
        grip.connect_motion_notify_event(move |_, e| {
            if !e.state().contains(gdk::ModifierType::BUTTON1_MASK) {
                return glib::Propagation::Proceed;
            }
            let (x, y) = e.root();
            let (dx, dy) = origin.get();
            if let Some(a) = weak.upgrade() {
                let mut width = x as i32 + dx;
                let height = y as i32 + dy;
                if i == 0
                    && (width - v0.width_request()).abs() < (height - v0.height_request()).abs()
                {
                    width = height * 275 / 116;
                }
                let (width, height) = a.snap_size(i, width, height);
                a.resize_panel(i, width, height);
            }
            glib::Propagation::Stop
        });
        self.panels.borrow_mut().insert(
            i,
            Panel {
                fixed: f.clone(),
                initial,
                children,
                grip,
            },
        );
    }
    pub fn resize_panel(&self, i: usize, width: i32, height: i32) {
        let panels = self.panels.borrow();
        let Some(panel) = panels.get(&i) else { return };
        let screen = workarea();
        let (bw, bh) = panel.initial;
        let (mw, mh) = match i {
            0 => (275, 116),
            2 => (550, 222),
            3 => (720, 320),
            5 => (320, 240),
            _ => (300, 420),
        };
        let mut w = width.clamp(mw, screen.width().max(mw));
        let mut h = height.clamp(mh, screen.height().max(mh));
        if i == 0 {
            w = w.min(1375);
            h = (w * 116 + 137) / 275;
        }
        let (dx, dy) = (w - bw, h - bh);
        for (child, x, y, cw, ch) in &panel.children {
            let (mut x, mut y, mut cw, mut ch) = (*x, *y, *cw, *ch);
            match i {
                2 => {
                    cw += dx;
                    ch += dy;
                }
                3 => {
                    if child.widget_name() == "sp-login-scroll" {
                        cw += dx;
                        ch += dy;
                    } else {
                        if x > bw - 115 || (y == 66 && x >= bw - 220) {
                            x += dx;
                        } else if x + cw >= bw - 230 && x > 190 {
                            cw += dx;
                        }
                        if y >= 435 {
                            y += dy;
                        } else if ch > 300 {
                            ch += dy;
                        }
                    }
                }
                5 => y += dy,
                6 => {
                    // GEN draws 11 pixels on the left and 8 on the right.
                    // Keep both toolbars and the content inside the wider rail.
                    const INSET: i32 = 15;
                    let inner = w - 2 * INSET;
                    let media = self.now.media();
                    let lyrics = self.now.lyrics.get();
                    let art_height = if !media {
                        0
                    } else if lyrics {
                        (h - 108) / 2
                    } else {
                        h - 132
                    };
                    let top = 60 + art_height;
                    let show = match y {
                        30 => {
                            let index = (x - 6) / 85;
                            let count = if self.svc() == YT {
                                4
                            } else if self.svc() == 5 {
                                3
                            } else {
                                2
                            };
                            let slot = if index == 3 && count == 3 { 2 } else { index };
                            let step = ((inner - if w >= 460 { 72 } else { 0 }) / count).min(94);
                            x = INSET + step * slot;
                            cw = step - 3;
                            index < 2 || index == 2 && count == 4 || index == 3 && count > 2
                        }
                        31 => {
                            x = w - INSET - cw;
                            lyrics && w >= 460
                        }
                        60 => {
                            x = INSET;
                            cw = inner;
                            ch = art_height;
                            media
                        }
                        269 | 295 => {
                            y = top + 4 + (y - 269);
                            x = INSET + 2;
                            cw = inner - 4;
                            true
                        }
                        320 => {
                            y = top + 56;
                            ch = h - 46 - y;
                            x = INSET;
                            cw = inner;
                            lyrics
                        }
                        468 => {
                            y = h - 42;
                            ch = 23;
                            let (offset, width) = if inner < 334 {
                                match x {
                                    6 => (0, 26),
                                    41 => (29, 48),
                                    101 => (80, 44),
                                    160 => (127, 26),
                                    196 => (156, 54),
                                    _ => (213, 55),
                                }
                            } else {
                                (x - 6, cw)
                            };
                            x = INSET + offset;
                            cw = width;
                            lyrics
                        }
                        _ => true,
                    };
                    child.set_visible(show);
                }
                _ => {}
            }
            child.set_size_request(cw.max(1), ch.max(1));
            panel.fixed.move_(child, x, y);
        }
        panel.fixed.move_(&panel.grip, w - 18, h - 18);
        self.views[i].set_size_request(w, h);
        self.windows[i].resize(w, h);
        self.views[i].queue_draw();
        if matches!(i, 0 | 4) {
            self.apply_window_shapes();
        }
    }
}
