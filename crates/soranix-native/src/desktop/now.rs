use super::*;
use gtk::gdk_pixbuf::Pixbuf;
use std::cell::OnceCell;

#[derive(Default)]
pub(super) struct Now {
    pub art: Cell<bool>,
    pub lyrics: Cell<bool>,
    video: Cell<bool>,
    serial: Cell<u64>,
    pub geometry: Cell<Option<(i32, i32, i32, i32)>>,
    pub comments: OnceCell<gtk::Window>,
    pub buttons: OnceCell<Vec<gtk::Button>>,
    pub picture: RefCell<Option<Pixbuf>>,
    frame: RefCell<Option<Pixbuf>>,
    player: RefCell<Option<gst::Element>>,
}
impl Now {
    pub fn stop_video(&self) {
        self.serial.set(self.serial.get() + 1);
        if let Some(p) = self.player.take() {
            let _ = p.set_state(State::Null);
        }
        self.frame.take();
    }
    pub fn media(&self) -> bool {
        self.art.get() || self.video.get()
    }
}
impl App {
    pub(super) fn build_now(self: &Rc<Self>, f: &gtk::Fixed) {
        let n = &self.now;
        n.geometry.set(self.cfg.borrow().comments_geometry);
        n.art.set(!self.cfg.borrow().hide_art);
        n.lyrics.set(!self.cfg.borrow().hide_lyrics);
        if !n.media() && !n.lyrics.get() {
            n.art.set(true);
            n.lyrics.set(true)
        }
        let weak = Rc::downgrade(self);
        self.cover.connect_draw(move |area, c| {
            c.set_source_rgb(0., 0., 0.);
            let _ = c.paint();
            if let Some(a) = weak.upgrade() {
                let img = if a.now.video.get() {
                    a.now.frame.borrow()
                } else {
                    a.now.picture.borrow()
                };
                if let Some(img) = img.as_ref() {
                    let (w, h) = (
                        area.allocated_width() as f64,
                        area.allocated_height() as f64,
                    );
                    let scale = (w / img.width() as f64).min(h / img.height() as f64);
                    c.translate(
                        (w - scale * img.width() as f64) / 2.,
                        (h - scale * img.height() as f64) / 2.,
                    );
                    c.scale(scale, scale);
                    c.set_source_pixbuf(img, 0., 0.);
                    let _ = c.paint();
                }
            }
            glib::Propagation::Stop
        });
        put(f, &self.cover, 6, 60, 468, 204);
        let mut buttons = vec![];
        for (i, label) in ["Cover art", "Lyrics", "Video", "Comments"]
            .iter()
            .enumerate()
        {
            let a = self.clone();
            let b = button(label, move || {
                let n = &a.now;
                match i {
                    0 => {
                        n.art.set(!n.art.get());
                        if n.art.get() {
                            n.video.set(false);
                            n.stop_video()
                        }
                    }
                    1 => n.lyrics.set(!n.lyrics.get()),
                    2 => {
                        n.video.set(!n.video.get());
                        n.art.set(!n.video.get());
                        if n.video.get() {
                            a.start_video()
                        } else {
                            n.stop_video()
                        }
                    }
                    _ => {
                        if let Some(w) = n.comments.get().filter(|w| w.is_visible()) {
                            w.hide()
                        } else {
                            a.comments(false)
                        }
                    }
                }
                if !n.media() && !n.lyrics.get() {
                    n.art.set(true);
                    n.lyrics.set(true);
                    a.windows[6].hide();
                }
                a.sync_now();
            });
            b.set_widget_name("now-switch");
            let caption = label.to_uppercase();
            b.connect_draw(move |b, c| {
                let w = b.allocated_width();
                let h = b.allocated_height();
                let down = b.state_flags().contains(gtk::StateFlags::ACTIVE);
                let lit = b.widget_name() == "now-lit";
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
                rect(2, 2, w - 4, h - 4, 0x8995aa);
                rect(
                    4,
                    4,
                    w - 8,
                    h - 8,
                    if b.state_flags().contains(gtk::StateFlags::PRELIGHT) {
                        0xe6f4ff
                    } else {
                        0xc6d2e1
                    },
                );
                let shift = if down { 2 } else { 0 };
                let y = (h - 8) / 2 + shift;
                rect(7 + shift, y, 8, 8, 0x4d5766);
                rect(
                    9 + shift,
                    y + 2,
                    6,
                    6,
                    if lit { 0x72ff39 } else { 0x323444 },
                );
                let scale =
                    ((w - 27) as f64 / skin::glyph_width(&caption).max(1) as f64).clamp(0.5, 2.);
                let _ = c.save();
                c.translate((18 + shift) as f64, ((h - 10) / 2 + shift) as f64);
                c.scale(scale, 2.);
                c.set_source_rgb(0.16, 0.21, 0.28);
                skin::display(c, &caption, 0, 0);
                let _ = c.restore();
                glib::Propagation::Stop
            });

            put(f, &b, 6 + i as i32 * 85, 30, 80, 25);
            buttons.push(b);
        }
        let _ = n.buttons.set(buttons);
        let weak = Rc::downgrade(self);
        let on_show = weak.clone();
        self.windows[6].connect_show(move |_| {
            if let Some(a) = on_show.upgrade() {
                a.resume_video()
            }
        });
        self.windows[6].connect_hide(move |_| {
            if let Some(a) = weak.upgrade() {
                a.now.stop_video()
            }
        });
    }
    pub(super) fn sync_now(&self) {
        let n = &self.now;
        let svc = self.svc();
        if svc != YT && n.video.replace(false) {
            n.stop_video();
            n.art.set(true)
        }
        if let Some(bs) = n.buttons.get() {
            for ((b, text), on) in bs
                .iter()
                .zip(["Cover art", "Lyrics", "Video", "Comments"])
                .zip([
                    n.art.get(),
                    n.lyrics.get(),
                    n.video.get(),
                    n.comments.get().is_some_and(|w| w.is_visible()),
                ])
            {
                b.set_tooltip_text(Some(text));
                b.queue_draw();
                b.set_widget_name(if on { "now-lit" } else { "now-switch" });
            }
        }
        self.reflow_now();
    }
    pub(super) fn reflow_now(&self) {
        if self.rolls.borrow().contains_key(&6) {
            return;
        }
        let v = &self.views[6];
        self.resize_panel(6, v.width_request(), v.height_request());
        self.cover.queue_draw();
    }
    pub(super) fn resume_video(self: &Rc<Self>) {
        if self.now.video.get() && self.windows[6].is_visible() {
            self.start_video()
        }
    }
    fn video_error(&self) {
        self.now.stop_video();
        self.now.video.set(false);
        self.now.art.set(true);
        self.sync_now();
        self.status("Video unavailable for this track. Audio is unchanged.");
    }
    fn start_video(self: &Rc<Self>) {
        self.now.stop_video();
        let Some(t) = self
            .p
            .borrow()
            .queue
            .current()
            .filter(|t| t.service == YT)
            .cloned()
        else {
            self.video_error();
            return;
        };
        let serial = self.now.serial.get();
        let a = self.clone();
        self.status("Loading video…");
        const FORMAT: &str = concat!(
            "bestvideo[height<=480][protocol=https][vcodec^=vp9]/",
            "bestvideo[height<=480][protocol=https]/best[height<=480][protocol=https]"
        );
        self.services.task(
            async move { ytm::resolve_format(&t, FORMAT).await },
            move |uri| {
                a.attach_video(serial, uri);
            },
        );
    }
    fn attach_video(self: &Rc<Self>, serial: u64, uri: Option<url::Url>) {
        let a = self;
        if a.now.serial.get() != serial {
            return;
        }
        let Some(uri) = uri else {
            a.video_error();
            return;
        };
        let Ok(player) = gst::ElementFactory::make("playbin").build() else {
            a.video_error();
            return;
        };
        let Ok(sink) = gst::ElementFactory::make("appsink").build() else {
            a.video_error();
            return;
        };
        sink.set_property(
            "caps",
            gst::Caps::builder("video/x-raw")
                .field("format", "RGB")
                .build(),
        );
        sink.set_property("max-buffers", 1u32);
        sink.set_property("drop", true);
        player.set_property_from_str("flags", "video");
        player.set_property("video-sink", &sink);
        player.set_property("uri", uri.as_str());
        a.now.player.replace(Some(player.clone()));
        if player.set_state(State::Paused).is_err() {
            a.video_error();
            return;
        }
        let bus = player.bus().unwrap();
        let weak = Rc::downgrade(a);
        let mut ticks = 0u32;
        let mut synced = false;
        let mut last_frame = None;
        glib::timeout_add_local(Duration::from_millis(40), move || {
            let Some(a) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if serial != a.now.serial.get() {
                return glib::ControlFlow::Break;
            }
            while let Some(msg) = bus.pop() {
                if matches!(
                    msg.view(),
                    gst::MessageView::Error(_) | gst::MessageView::Eos(_)
                ) {
                    a.video_error();
                    return glib::ControlFlow::Break;
                }
            }
            ticks = ticks.wrapping_add(1);
            if player.current_state() < State::Paused {
                if ticks > 500 {
                    a.video_error();
                    return glib::ControlFlow::Break;
                }
                return glib::ControlFlow::Continue;
            }
            let (state, pos) = {
                let p = a.p.borrow();
                (p.state(), p.time().0)
            };
            let state = if state == State::Playing && a.cover.is_mapped() {
                State::Playing
            } else {
                State::Paused
            };
            if !synced || ticks % 15 == 0 {
                let video = player
                    .query_position::<gst::ClockTime>()
                    .map_or(0, |t| t.nseconds());
                if pos.abs_diff(video) > 550_000_000 {
                    let _ = player.seek_simple(
                        gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
                        gst::ClockTime::from_nseconds(pos),
                    );
                }
                synced = true;
            }
            if player.current_state() != state {
                let _ = player.set_state(state);
            }
            if state == State::Playing {
                if let Some(sample) = sink.property::<Option<gst::Sample>>("last-sample") {
                    let pts = sample.buffer().and_then(|b| b.pts());
                    if pts.is_some() && pts == last_frame {
                        return glib::ControlFlow::Continue;
                    }
                    last_frame = pts;
                    if let Some(image) = video_frame(&sample) {
                        a.now.frame.replace(Some(image));
                        a.cover.queue_draw();
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }
}
fn video_frame(sample: &gst::Sample) -> Option<Pixbuf> {
    let caps = sample.caps()?.structure(0)?;
    let w = caps.get::<i32>("width").ok()?;
    let h = caps.get::<i32>("height").ok()?;
    if !(1..=4096).contains(&w) || !(1..=2160).contains(&h) {
        return None;
    }
    let stride = (w * 3 + 3) & !3;
    let data = sample.buffer()?.map_readable().ok()?;
    let bytes = data.as_slice().get(..(stride * h) as usize)?.to_vec();
    Some(Pixbuf::from_mut_slice(
        bytes,
        gtk::gdk_pixbuf::Colorspace::Rgb,
        false,
        8,
        w,
        h,
        stride,
    ))
}

#[test]
fn video_rejects_truncated_frames_and_respects_row_padding() {
    gst::init().unwrap();
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", "RGB")
        .field("width", 3i32)
        .field("height", 2i32)
        .build();
    let make = |size| {
        let buf = gst::Buffer::with_size(size).unwrap();
        gst::Sample::builder().caps(&caps).buffer(&buf).build()
    };
    assert!(video_frame(&make(18)).is_none());
    let image = video_frame(&make(24)).unwrap();
    assert_eq!(
        (image.width(), image.height(), image.rowstride()),
        (3, 2, 12)
    );
}
