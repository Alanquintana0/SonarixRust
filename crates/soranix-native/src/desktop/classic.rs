// The original Soranix face uses a 275-unit grid. Keep the geometry independent
// of the display scale so the bitmap font and the pointer targets stay aligned.
use super::{
    skin::{accent, display, sliders},
    Player, State,
};
use gtk::cairo::{Context, LinearGradient};
const INK: u32 = 0x292a41;
const TEXT: u32 = 0xd4d4e6;
const MUTED: u32 = 0x85859e;
fn rgb(n: u32) -> (f64, f64, f64) {
    (
        (n >> 16) as f64 / 255.,
        ((n >> 8) & 255) as f64 / 255.,
        (n & 255) as f64 / 255.,
    )
}
struct Face<'a>(&'a Context, &'a Player);
impl Face<'_> {
    fn color(&self, n: u32) {
        let (r, g, b) = rgb(n);
        self.0.set_source_rgb(r, g, b)
    }
    fn rect(&self, x: i32, y: i32, w: i32, h: i32) {
        self.0.rectangle(x as f64, y as f64, w as f64, h as f64);
        let _ = self.0.fill();
    }
    fn fill(&self, x: i32, y: i32, w: i32, h: i32, n: u32) {
        self.color(n);
        self.rect(x, y, w, h)
    }
    fn gradient(&self, x: i32, y: i32, w: i32, h: i32, a: u32, b: u32) {
        let g = LinearGradient::new(0., y as f64, 0., (y + h) as f64);
        for (at, col) in [(0., a), (1., b)] {
            let (r, gc, b) = rgb(col);
            g.add_color_stop_rgb(at, r, gc, b);
        }
        let _ = self.0.set_source(&g);
        self.rect(x, y, w, h);
    }
    fn label(&self, x: i32, y: i32, s: &str, n: u32) {
        self.color(n);
        display(self.0, s, x, y)
    }
    fn lit(&self) {
        accent(self.0, self.1.service)
    }
    fn inset(&self, x: i32, y: i32, w: i32, h: i32, n: u32) {
        self.fill(x, y, w, h, 0x686982);
        self.fill(x, y, w - 1, h - 1, 0x10101d);
        self.fill(x + 1, y + 1, w - 2, h - 2, n)
    }
    fn key(&self, x: i32, y: i32, w: i32, h: i32) {
        self.fill(x, y, w, h, 0x62637b);
        self.fill(x, y, w - 1, h - 1, 0xf1f1fa);
        self.gradient(x + 1, y + 1, w - 2, h - 2, 0xe1e1ed, 0xb7b8cb);
    }
    fn toggle(&self, x: i32, y: i32, w: i32, h: i32, s: &str, on: bool) {
        self.key(x, y, w, h);
        self.fill(x + 2, y + h / 2 - 2, 4, 4, 0x171723);
        if on {
            self.lit();
            self.rect(x + 3, y + h / 2 - 1, 2, 2);
        }
        self.label(x + 8, y + (h - 5) / 2, s, INK)
    }
    fn bar(&self, title: &str, w: i32, h: i32, main: bool) {
        self.inset(0, 0, w, h, 0x242536);
        self.gradient(2, 2, w - 4, h - 4, 0x39394f, 0x252637);
        self.gradient(1, 1, w - 2, 14, 0x4b4b60, 0x2d2e41);
        let (left, right) = if main { (19, w - 52) } else { (8, w - 29) };
        let x = (left + right - title.len() as i32 * 4) / 2;
        for y in [4, 6, 8, 10] {
            let col = if main { 0xd5c88b } else { 0x808078 };
            self.fill(left, y, x - left - 7, 1, col);
            self.fill(left + right - x + 7, y, x - left - 7, 1, col);
        }
        self.label(x, 5, title, if main { TEXT } else { MUTED });
        if main {
            self.inset(5, 3, 9, 9, 0x313447);
            for y in [5, 7, 9] {
                self.fill(7, y, 5, 1, TEXT)
            }
        }
        for j in 0..if main { 4 } else { 2 } {
            let x = w - 14 - j * 11;
            self.inset(x, 3, 9, 9, 0x303143);
            self.label(x + 3, 5, ["X", "O", "-", "_"][j as usize], TEXT)
        }
    }
    fn clock(&self, seconds: u64, left: bool) {
        let m = (seconds / 60).min(99);
        let s = seconds % 60;
        let active = self.1.state() != State::Null;
        for (x, d) in [(46, m / 10), (58, m % 10), (73, s / 10), (85, s % 10)] {
            let bits = [0x3f, 6, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 7, 0x7f, 0x6f][d as usize];
            for (j, (dx, y, w, h)) in [
                (1, 28, 7, 2),
                (7, 29, 2, 6),
                (7, 35, 2, 5),
                (1, 39, 7, 2),
                (0, 35, 2, 5),
                (0, 29, 2, 6),
                (1, 34, 7, 2),
            ]
            .into_iter()
            .enumerate()
            {
                if active && bits & (1 << j) != 0 {
                    self.lit()
                } else {
                    self.color(0x241e38)
                }
                self.rect(x + dx, y, w, h)
            }
        }
        if active {
            self.lit()
        } else {
            self.color(0x241e38)
        }
        self.rect(69, 31, 2, 2);
        self.rect(69, 37, 2, 2);
        if !left {
            self.color(0x241e38)
        }
        self.rect(39, 34, 5, 2);
    }
    fn icon(&self, x: i32, y: i32, i: i32) {
        let c = self.0;
        self.color(INK);
        c.set_line_width(1.);
        let _ = c.save();
        c.translate(x as f64 + 0.5, y as f64 + 0.5);
        match i {
            0 | 1 | 4 => {
                if i == 0 {
                    c.translate(10., 0.);
                    c.scale(-1., 1.);
                }
                if i != 1 {
                    c.rectangle(9., 0., 0.5, 8.);
                }
                for start in if i == 1 { vec![1.] } else { vec![0., 4.] } {
                    c.move_to(start, 0.);
                    c.line_to(start + if i == 1 { 7. } else { 4. }, 4.);
                    c.line_to(start, 8.);
                    c.close_path();
                }
            }
            2 => {
                c.rectangle(2., 0., 2., 8.);
                c.rectangle(6., 0., 2., 8.)
            }
            3 => c.rectangle(1., 0., 8., 8.),
            _ => {
                c.move_to(0., 5.);
                c.line_to(5., 0.);
                c.line_to(10., 5.);
                c.close_path();
                c.rectangle(0., 7., 10., 1.)
            }
        }
        let _ = c.stroke();
        let _ = c.restore();
    }
}
pub fn player(p: &Player, c: &Context) {
    let f = Face(c, p);
    f.bar("SORANIX", 275, 116, true);
    f.inset(9, 22, 96, 42, 0x05050b);
    for (i, ch) in ["O", "A", "I", "D", "V"].iter().enumerate() {
        f.label(13, 26 + i as i32 * 7, ch, MUTED);
    }
    let (pos, len) = p.time();
    let left = p.remaining && len > 1;
    f.clock(
        if left { len.saturating_sub(pos) } else { pos } / 1_000_000_000,
        left,
    );
    f.lit();
    match p.state() {
        State::Playing => {
            c.move_to(27., 30.);
            c.line_to(34., 34.);
            c.line_to(27., 38.);
            let _ = c.fill();
        }
        State::Paused => {
            f.rect(27, 30, 2, 8);
            f.rect(31, 30, 2, 8);
        }
        _ => f.rect(27, 31, 6, 6),
    }
    for (i, v) in p.spectrum.chunks(2).enumerate() {
        let h = (v[0].max(v[1]) * 16.).round() as i32;
        let x = 25 + i as i32 * 4;
        f.lit();
        f.rect(x, 62 - h, 3, h.max(1));
        if h > 1 {
            f.fill(x, 61 - h, 3, 1, 0x65f5ce);
            f.fill(x, 59 - h, 3, 1, 0xdcb894);
        }
    }
    f.inset(111, 25, 156, 14, 0x070710);
    f.lit();
    let _ = c.save();
    c.rectangle(112., 26., 154., 12.);
    c.clip();
    let caption = p.caption();
    let title = if let Some(i) = p.queue.index() {
        format!("{}. {}", i + 1, caption)
    } else {
        caption
    };
    display(c, &title, 113, 29);
    let _ = c.restore();
    for (x, v, s) in [(111, p.kbps, "KBPS"), (150, p.khz, "KHZ")] {
        f.inset(x, 42, 18, 11, 0x080811);
        f.label(x + 19, 43, s, TEXT);
        if v > 0 {
            f.lit();
            display(c, &v.to_string(), x + 3, 44);
        }
    }
    f.label(213, 43, "MONO", 0x696981);
    f.lit();
    display(c, "STEREO", 237, 43);
    for (x, w, t) in [(109, 66, p.vol), (179, 28, (p.balance as f64 + 1.) * 0.5)] {
        f.fill(x, 61, w, 5, 0x080815);
        f.lit();
        f.rect(x + 1, 62, w - 2, 3);
        let thumb = x + ((w - 14) as f64 * t).round() as i32;
        f.fill(thumb - 1, 58, 15, 11, 0x0c0d18);
        f.key(thumb, 59, 13, 9);
        for j in [4, 7] {
            f.fill(thumb + j, 61, 1, 5, INK)
        }
    }
    f.toggle(221, 60, 21, 10, "EQ", p.eq_visible);
    f.toggle(244, 60, 21, 10, "PL", p.list_visible);
    f.inset(17, 73, 249, 11, 0x151623);
    let tx = 19 + (218. * (pos as f64 / len as f64).min(1.)) as i32;
    f.key(tx, 75, 28, 7);
    for j in [11, 13, 15] {
        f.fill(tx + j, 76, 1, 5, 0x575871)
    }
    for i in 0..6 {
        let x = if i == 5 { 138 } else { 18 + i * 23 };
        f.key(x, 90, 21, 16);
        f.icon(x + 5, 94, i);
    }
    f.toggle(166, 92, 42, 12, "SHUFFLE", p.queue.shuffle);
    f.toggle(212, 92, 25, 12, "", p.queue.repeat);
    f.color(INK);
    c.set_line_width(1.);
    c.arc(224., 98., 3., -1., 4.35);
    let _ = c.stroke();
    f.fill(221, 94, 3, 1, INK);
    f.fill(221, 94, 1, 3, INK);
    let polygon = |points: &[(f64, f64)]| {
        for &(x, y) in points {
            c.line_to(x, y);
        }
        c.close_path();
        let _ = c.fill_preserve();
        f.color(0x0e0e19);
        c.set_line_width(1.);
        let _ = c.stroke();
    };
    f.color(0xe6e6fa);
    polygon(&[(249., 98.), (260., 87.), (272., 99.), (261., 110.)]);
    f.lit();
    polygon(&[
        (251., 109.),
        (258., 100.),
        (253., 100.),
        (269., 88.),
        (262., 97.),
        (267., 97.),
    ]);
}
pub fn equalizer(p: &Player, c: &Context) {
    let f = Face(c, p);
    f.bar("SORANIX EQUALIZER", 275, 116, false);
    f.toggle(16, 20, 23, 10, "ON", p.enabled);
    f.toggle(42, 20, 28, 10, "AUTO", p.auto);
    f.key(219, 20, 42, 10);
    f.label(226, 22, "PRESETS", INK);
    for x in (89..200).step_by(12) {
        f.fill(x, 18, 1, 19, 0x73748f)
    }
    f.color(0xd3b94f);
    c.set_line_width(1.);
    for i in 1..11 {
        c.line_to(87. + (i - 1) as f64 * 12.4, 28. - p.gains[i] * 0.72)
    }
    let _ = c.stroke();
    for (y, s) in [(44, "+12DB"), (70, "+0DB"), (97, "-12DB")] {
        f.label(42, y - 2, s, 0xf1dd90);
        for x in [17, 33, 63, 74] {
            f.fill(x, y, 4, 1, MUTED)
        }
    }
    for (i, x) in sliders().enumerate() {
        let h = 70 - (p.gains[i] * 26. / 12.).round() as i32;
        let color = if p.gains[i].abs() > 3. {
            0xe2a33a
        } else {
            0xe1ee4c
        };
        f.fill(x + 5, 38, 5, 65, 0x0c0c18);
        f.fill(x + 6, 39, 3, 63, color);
        f.fill(x + 2, h - 5, 11, 11, 0x171727);
        f.key(x + 3, h - 4, 9, 9);
        f.fill(x + 4, h - 3, 7, 7, 0x535673);
        for j in [-2, 0, 2] {
            f.fill(x + 6, h + j, 3, 1, TEXT)
        }
        let s = [
            "PREAMP", "70", "180", "320", "600", "1K", "3K", "6K", "12K", "14K", "16K",
        ][i];
        f.label(x + 8 - s.len() as i32 * 2, 104, s, TEXT);
    }
}
pub fn playlist(p: &Player, c: &Context, w: i32, footer: i32) {
    let f = Face(c, p);
    f.bar("SORANIX PLAYLIST", w, footer + 38, false);
    f.fill(1, footer - 1, w - 2, 1, 0x070712);
    for (x, s) in [
        (13, "ADD"),
        (38, "REM"),
        (63, "SEL"),
        (88, "MISC"),
        (w - 53, "MY"),
        (w - 28, "LIST"),
    ] {
        f.key(x, footer + 10, 21, 17);
        if x >= w - 53 {
            f.label(x + 3, footer + 13, s, INK);
            f.label(
                x + 3,
                footer + 20,
                if s == "MY" { "LIST" } else { "OPTS" },
                INK,
            );
        } else {
            f.label(x + 11 - s.len() as i32 * 2, footer + 16, s, INK);
        }
    }
    let seconds = p.queue.tracks.iter().map(|t| t.dur / 1000).sum::<u64>();
    let now = p.time().0 / 1_000_000_000;
    for (x, y, width, s) in [
        (
            w - 155,
            footer + 11,
            63,
            format!("0:00/{}:{:02}", seconds / 60, seconds % 60),
        ),
        (
            w - 90,
            footer + 16,
            31,
            format!("{}:{:02}", now / 60, now % 60),
        ),
    ] {
        f.inset(x, y, width, 8, 0x080812);
        f.lit();
        display(c, &s, x + width / 2 - s.len() as i32 * 2, y + 1);
    }
    f.label(w - 150, footer + 21, "<<  >  II  #  >>  ^", TEXT);
}

pub fn frame(p: &Player, c: &Context, title: &str, w: i32, h: i32) {
    let f = Face(c, p);
    f.inset(0, 0, w, h, 0x252638);
    f.gradient(2, 2, w - 4, h - 4, 0x39394f, 0x252637);
    f.gradient(1, 1, w - 2, 25, 0x4a4b60, 0x2d2d40);
    c.select_font_face(
        "Arial",
        gtk::cairo::FontSlant::Normal,
        gtk::cairo::FontWeight::Bold,
    );
    c.set_font_size(14.);
    let width = c
        .text_extents(title)
        .map(|t| t.width() as i32)
        .unwrap_or(132);
    let x = (w - width - 16) / 2;
    for y in (7..21).step_by(2) {
        f.fill(10, y, x - 20, 1, 0x878578);
        f.fill(x + width + 10, y, w - x - width - 38, 1, 0x878578);
    }
    f.color(0x999bb4);
    c.move_to(x as f64, 17.);
    let _ = c.show_text(title);
    f.inset(w - 21, 5, 16, 16, 0x292a41);
    f.color(TEXT);
    c.move_to((w - 17) as f64, 17.);
    let _ = c.show_text("×");
}
