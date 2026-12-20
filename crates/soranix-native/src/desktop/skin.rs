use super::{font, services, Player};
use gstreamer::State;
use gtk::{cairo, gdk::prelude::GdkContextExt, gdk_pixbuf::Pixbuf};
use std::{collections::HashMap, io::Read};
pub const SKINS: &[(&str, &[u8])] = &[
    ("Classic", include_bytes!("../../assets/skins/Classic.wsz")),
    (
        "Classic Amber",
        include_bytes!("../../assets/skins/Classic Amber.wsz"),
    ),
    (
        "Classic Cherry",
        include_bytes!("../../assets/skins/Classic Cherry.wsz"),
    ),
    (
        "Classic Emerald",
        include_bytes!("../../assets/skins/Classic Emerald.wsz"),
    ),
    (
        "Bento Classified",
        include_bytes!("../../assets/skins/Bento Classified.wsz"),
    ),
    (
        "Nucleo NLog",
        include_bytes!("../../assets/skins/Nucleo NLog.wsz"),
    ),
];
pub type Sheets = HashMap<String, Pixbuf>;
pub fn skin(bytes: &[u8]) -> Result<Sheets, String> {
    if bytes.len() > 20_000_000 {
        return Err("Skin exceeds 20 MB".into());
    }
    let mut z =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "Invalid WSZ archive")?;
    if z.len() > 512 {
        return Err("Too many skin entries".into());
    }
    let mut map = Sheets::new();
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(|_| "Invalid skin file")?;
        let name = f
            .name()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(key) = name
            .strip_suffix(".bmp")
            .or_else(|| name.strip_suffix(".png"))
        else {
            continue;
        };
        let key = if key == "nums_ex" { "numbers" } else { key };
        if ![
            "main", "titlebar", "numbers", "volume", "posbar", "balance", "cbuttons", "shufrep",
            "monoster", "playpaus", "text", "gen", "genex", "pledit", "eqmain",
        ]
        .contains(&key)
            || map.contains_key(key)
        {
            continue;
        }
        let mut buf = vec![];
        f.take(4_000_001)
            .read_to_end(&mut buf)
            .map_err(|_| "Unreadable skin")?;
        if buf.len() > 4_000_000 {
            return Err("Oversized skin sheet".into());
        }
        let pix = decode(&buf, 1024).ok_or("Invalid bitmap")?;
        map.insert(key.into(), pix);
    }
    if !map
        .get("main")
        .is_some_and(|p| p.width() >= 275 && p.height() >= 116)
    {
        return Err("Expected a classic Winamp skin".into());
    }
    Ok(map)
}
pub fn decode_pixbuf_fallback(data: &[u8], max_size: i32) -> Option<Pixbuf> {
    use gtk::gdk_pixbuf::prelude::PixbufLoaderExt;
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    loader.write(data).ok()?;
    loader.close().ok()?;
    let pix = loader.pixbuf()?;
    if pix.width() > max_size || pix.height() > max_size {
        let scale = max_size as f64 / pix.width().max(pix.height()) as f64;
        let nw = (pix.width() as f64 * scale).round().max(1.) as i32;
        let nh = (pix.height() as f64 * scale).round().max(1.) as i32;
        return pix.scale_simple(nw, nh, gtk::gdk_pixbuf::InterpType::Bilinear);
    }
    Some(pix)
}
pub fn decode_square_fallback(data: &[u8], side: i32) -> Option<Pixbuf> {
    use gtk::gdk_pixbuf::prelude::PixbufLoaderExt;
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    loader.write(data).ok()?;
    loader.close().ok()?;
    let pix = loader.pixbuf()?;
    pix.scale_simple(side, side, gtk::gdk_pixbuf::InterpType::Bilinear)
}
pub fn decode(data: &[u8], size: u32) -> Option<Pixbuf> {
    if let Ok(mut reader) = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()
    {
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(size);
        limits.max_image_height = Some(size);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        if let Ok(decoded) = reader.decode() {
            let img = decoded.into_rgb8();
            let (w, h) = img.dimensions();
            return Some(Pixbuf::from_mut_slice(
                img.into_raw(),
                gtk::gdk_pixbuf::Colorspace::Rgb,
                false,
                8,
                w as i32,
                h as i32,
                (w * 3) as i32,
            ));
        }
    }
    decode_pixbuf_fallback(data, size as i32)
}
pub fn pixel(art: &Sheets, key: &str, x: i32, y: i32) -> Option<[u8; 3]> {
    let p = art.get(key)?;
    if p.width() <= x || p.height() <= y {
        return None;
    }
    let i = (p.rowstride() * y + p.n_channels() * x) as usize;
    p.read_pixel_bytes()[i..i + 3].try_into().ok()
}
pub fn accent(c: &cairo::Context, service: usize) {
    let v = u32::from_str_radix(&services::COLORS[service][1..], 16).unwrap();
    c.set_source_rgb(
        (v >> 16) as f64 / 255.,
        ((v >> 8) & 255) as f64 / 255.,
        (v & 255) as f64 / 255.,
    );
}
pub(super) fn display(c: &cairo::Context, text: &str, mut x: i32, y: i32) {
    if text
        .chars()
        .any(|ch| font::glyph(ch.to_ascii_uppercase()).is_none())
    {
        c.set_font_size(8.);
        c.move_to(x as f64, y as f64 + 5.);
        let _ = c.show_text(text);
        return;
    }
    for ch in text.chars() {
        let rows = font::glyph(ch.to_ascii_uppercase()).unwrap();
        for (j, row) in rows.split('|').enumerate() {
            for (i, b) in row.bytes().enumerate() {
                if b == b'#' {
                    c.rectangle(x as f64 + i as f64, y as f64 + j as f64, 1., 1.)
                }
            }
        }
        x += rows.find('|').unwrap_or(3) as i32 + 1;
    }
    let _ = c.fill();
}
pub fn blitter<'a>(
    art: &'a Sheets,
    c: &'a cairo::Context,
) -> impl Fn(&str, i32, i32, i32, i32, i32, i32) + 'a {
    move |key, sx, sy, w, h, x, y| {
        if let Some(p) = art.get(key) {
            c.set_source_pixbuf(p, (x - sx) as f64, (y - sy) as f64);
            c.source().set_filter(cairo::Filter::Nearest);
            c.rectangle(x as f64, y as f64, w as f64, h as f64);
            let _ = c.fill();
        }
    }
}
impl Player {
    pub fn draw(&self, c: &cairo::Context) {
        c.scale(2., 2.);
        let blit = blitter(&self.art, c);
        if self.shaded {
            blit("titlebar", 27, 29, 275, 14, 0, 0);
            accent(c, self.service);
            self.marquee(c, 80, 4, 154);
            return;
        }
        if self.classic {
            return super::classic::player(self, c);
        }
        blit("main", 0, 0, 275, 116, 0, 0);
        blit("titlebar", 27, 0, 275, 14, 0, 0);

        blit("cbuttons", 0, 0, 114, 18, 16, 88);
        blit("cbuttons", 114, 0, 22, 16, 136, 89);
        blit(
            "shufrep",
            28,
            if self.queue.shuffle { 30 } else { 0 },
            46,
            15,
            164,
            89,
        );
        blit(
            "shufrep",
            0,
            if self.queue.repeat { 30 } else { 0 },
            28,
            15,
            210,
            89,
        );
        blit(
            "shufrep",
            0,
            if self.eq_visible { 73 } else { 61 },
            23,
            12,
            219,
            58,
        );
        blit(
            "shufrep",
            23,
            if self.list_visible { 73 } else { 61 },
            23,
            12,
            242,
            58,
        );
        blit(
            "monoster",
            29,
            if self.mono && self.state() != State::Null {
                0
            } else {
                12
            },
            27,
            12,
            212,
            41,
        );
        blit(
            "monoster",
            0,
            if !self.mono && self.state() != State::Null {
                0
            } else {
                12
            },
            29,
            12,
            239,
            41,
        );
        if self.state() != State::Null {
            let x = if self.mono { 225. } else { 253. };
            let glow = cairo::RadialGradient::new(0., 0., 0., 0., 0., 1.);
            glow.add_color_stop_rgba(0., 0.3, 1., 0.2, 0.24);
            glow.add_color_stop_rgba(1., 0., 1., 0., 0.);
            let _ = c.save();
            c.translate(x, 47.);
            c.scale(17., 7.);
            let _ = c.set_source(&glow);
            c.rectangle(-1., -1., 2., 2.);
            let _ = c.fill();
            let _ = c.restore();
        }
        blit(
            "volume",
            0,
            (self.vol * 27.).round() as i32 * 15,
            68,
            13,
            107,
            57,
        );
        blit("volume", 15, 422, 14, 11, 107 + (self.vol * 54.) as i32, 58);
        blit(
            "balance",
            9,
            (self.balance.abs() * 27.) as i32 * 15,
            38,
            13,
            177,
            57,
        );
        blit(
            "balance",
            15,
            422,
            14,
            11,
            189 + (12. * self.balance) as i32,
            58,
        );
        if self.logo {
            accent(c, self.service);
            for (x, y) in [
                (251., 108.),
                (258., 99.),
                (253., 99.),
                (269., 87.),
                (262., 96.),
                (267., 96.),
            ] {
                c.line_to(x, y);
            }
            c.close_path();
            let _ = c.fill();
        }
        let (pos, len) = self.time();
        let s = ((if self.remaining && len > 1 {
            len.saturating_sub(pos)
        } else {
            pos
        }) / 1000000000) as i32;
        if self.queue.current().is_some() {
            blit("posbar", 0, 0, 248, 10, 16, 72);
            blit(
                "posbar",
                248,
                0,
                29,
                10,
                16 + (219. * pos as f64 / len as f64).min(219.) as i32,
                72,
            );
        }
        blit(
            "playpaus",
            match self.state() {
                State::Playing => 0,
                State::Paused => 9,
                _ => 18,
            },
            0,
            9,
            9,
            24,
            28,
        );
        if self.state() != State::Null {
            for (x, d) in [
                (48, s / 600 % 10),
                (60, s / 60 % 10),
                (78, s / 10 % 6),
                (90, s % 10),
            ] {
                blit("numbers", d * 9, 0, 9, 13, x, 26);
            }
        }
        accent(c, self.service);
        if self.kbps > 0 {
            display(c, &self.kbps.to_string(), 112, 44)
        }
        if self.khz > 0 {
            display(c, &self.khz.to_string(), 157, 44)
        }
        self.mini_spectrum(c);
        self.marquee(c, 112, 27, 150);
    }
}
#[test]
fn embedded_skins_have_a_face_clock_and_controls() {
    for (name, data) in SKINS {
        let art = skin(data).unwrap();
        for key in ["main", "cbuttons", "numbers", "shufrep", "volume", "posbar"] {
            assert!(art.contains_key(key), "{name}: {key}");
        }
        assert_eq!((art["main"].width(), art["main"].height()), (275, 116));
        assert!(art.contains_key("eqmain"));
    }
}

pub fn playlist(p: &Player, c: &cairo::Context, width: i32, footer: i32) {
    c.scale(2., 2.);
    if p.classic {
        return super::classic::playlist(p, c, width, footer);
    }
    let b = blitter(&p.art, c);
    for x in (0..width).step_by(25) {
        b("pledit", 127, 0, 25, 20, x, 0)
    }
    b("pledit", 0, 0, 25, 20, 0, 0);
    b("pledit", 153, 0, 25, 20, width - 25, 0);
    b("pledit", 26, 0, 100, 20, (width - 100) / 2, 0);

    for y in (20..footer).step_by(29) {
        b("pledit", 0, 42, 12, 29, 0, y);
        b("pledit", 31, 42, 20, 29, width - 20, y)
    }
    b("pledit", 0, 72, 125, 38, 0, footer);
    b("pledit", 126, 72, 150, 38, width - 150, footer);
    accent(c, p.service);
    let seconds = p.queue.tracks.iter().map(|t| t.dur / 1000).sum::<u64>();
    center_display(
        c,
        &format!(
            "{} / {}:{:02}",
            p.queue.tracks.len(),
            seconds / 60,
            seconds % 60
        ),
        width - 145,
        footer + 8,
        92,
        10,
    );
    let now = p.time().0 / 1_000_000_000;
    // The skin embeds its own colon. Clear it before drawing the complete clock.
    c.set_source_rgb(0., 0., 0.);
    c.rectangle((width - 87) as f64, (footer + 22) as f64, 34., 8.);
    let _ = c.fill();
    accent(c, p.service);
    center_display(
        c,
        &format!("{:02}:{:02}", now / 60, now % 60),
        width - 87,
        footer + 22,
        34,
        8,
    );
}
pub fn equalizer(p: &Player, c: &cairo::Context) {
    c.scale(2., 2.);
    if p.classic {
        return super::classic::equalizer(p, c);
    }
    let b = blitter(&p.art, c);
    b("eqmain", 0, 0, 275, 116, 0, 0);
    b("eqmain", 0, 134, 275, 14, 0, 0);

    b(
        "eqmain",
        if p.enabled { 69 } else { 10 },
        119,
        26,
        12,
        14,
        18,
    );
    b("eqmain", if p.auto { 95 } else { 36 }, 119, 32, 12, 40, 18);
    b("eqmain", 224, 164, 44, 12, 217, 18);
    b("eqmain", 0, 294, 113, 19, 86, 17);
    for (i, x) in sliders().enumerate() {
        let v = p.gains[i];
        let slot = ((12. - v) * 27. / 24.).round() as i32;
        b(
            "eqmain",
            13 + 15 * (slot % 14),
            164 + 65 * (slot / 14),
            14,
            63,
            x,
            38,
        );
        b(
            "eqmain",
            0,
            164,
            11,
            11,
            x + 1,
            38 + ((12. - v) * 52. / 24.) as i32,
        );
    }
    accent(c, p.service);
    c.set_line_width(1.);
    for i in 1..11 {
        c.line_to(86. + (i - 1) as f64 * 12.4, 26. - p.gains[i] * 0.7)
    }
    let _ = c.stroke();
}
pub fn sliders() -> impl Iterator<Item = i32> {
    std::iter::once(21).chain((0..10).map(|i| 78 + i * 18))
}
pub fn load(name: &str) -> Result<Sheets, String> {
    if name == "Soranix" {
        return skin(SKINS[0].1);
    }
    if let Some((_, data)) = SKINS.iter().find(|(n, _)| *n == name) {
        return skin(data);
    }
    if !name.to_lowercase().ends_with(".wsz") || name.contains(['/', '\\']) {
        return Err("Invalid skin name".into());
    }
    let path = super::root().join("skins").join(name);
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 20_000_000)
    {
        return Err("Choose a skin up to 20 MB".into());
    }
    let bytes = std::fs::read(path).map_err(|_| "Cannot read skin")?;
    skin(&bytes)
}

impl Player {
    pub fn marquee(&self, c: &cairo::Context, x: i32, y: i32, width: i32) {
        let mut title = self.caption().replace('–', "-").to_uppercase();
        if let Some(i) = self.queue.index() {
            title = format!("{}. {}", i + 1, title);
            let dur = self.queue.current().map_or(0, |t| t.dur);
            if dur > 0 {
                title.push_str(&format!(" ({})", super::ui::duration(dur)))
            }
        }
        let _ = c.save();
        c.rectangle(x as f64, (y - 2) as f64, width as f64, 10.);
        c.clip();
        c.set_font_size(8.);
        let measure = |s: &str| -> i32 {
            if s.chars().all(|ch| font::glyph(ch).is_some()) {
                s.chars()
                    .map(|ch| font::glyph(ch).unwrap().find('|').unwrap_or(3) as i32 + 1)
                    .sum()
            } else {
                c.text_extents(s).map_or(1, |e| e.x_advance().ceil() as i32)
            }
        };
        if measure(&title) > width {
            title.push_str("  ***  ");
            let len = measure(&title).max(1);
            let start = x - (self.scroll_start.elapsed().as_millis() / 140 % len as u128) as i32;
            for pos in [start, start + len] {
                display(c, &title, pos, y);
            }
        } else {
            display(c, &title, x, y)
        }
        let _ = c.restore();
    }
    pub fn mini_spectrum(&self, c: &cairo::Context) {
        if self.mini_vis == 2 || self.state() == State::Null {
            return;
        }
        let _ = c.save();
        c.rectangle(24., 43., 76., 18.);
        c.clip();
        if self.mini_vis == 1 {
            let wave = self.a.wave.lock().unwrap();
            for x in 0..75 {
                let v = wave.get(x * wave.len() / 75).copied().unwrap_or_default();
                c.rectangle((24 + x) as f64, 52. - (v * 13.).round() as f64, 1., 1.);
            }
            let _ = c.fill();
        } else {
            let grad = cairo::LinearGradient::new(0., 44., 0., 61.);
            for (t, r, g, b) in [
                (0., 0.25, 0.35, 1.),
                (0.4, 0.95, 0.6, 1.),
                (1., 1., 0.05, 0.22),
            ] {
                grad.add_color_stop_rgb(t, r, g, b)
            }
            let _ = c.set_source(&grad);
            for (i, b) in self.meter.bars.iter().enumerate() {
                let h = (b * 17.).round() as f64;
                c.rectangle(24. + i as f64 * 4., 61. - h, 3., h);
            }
            let _ = c.fill();
            c.set_source_rgb(0.98, 0.85, 0.75);
            for (i, peak) in self.meter.peaks.iter().enumerate() {
                if *peak > 0.02 {
                    c.rectangle(
                        24. + i as f64 * 4.,
                        60. - (peak * 17.).round() as f64,
                        3.,
                        1.,
                    );
                }
            }
            let _ = c.fill();
        }
        let _ = c.restore();
    }
}

pub(super) fn center_display(
    c: &cairo::Context,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    let len = glyph_width(text);
    let _ = c.save();
    c.rectangle(x as f64, y as f64, width as f64, height as f64);
    c.clip();
    display(c, text, x + (width - len) / 2, y + (height - 5) / 2);
    let _ = c.restore();
}
pub(super) fn options(c: &cairo::Context, top: bool, double: bool) {
    c.set_source_rgb(0.18, 0.19, 0.26);
    c.rectangle(10., 24., 9., 38.);
    let _ = c.fill();
    for (i, letter) in ["O", "A", "I", "D", "V"].iter().enumerate() {
        if (i == 1 && top) || (i == 3 && double) {
            c.set_source_rgb(0.3, 1., 0.25)
        } else {
            c.set_source_rgb(0.74, 0.76, 0.87)
        }
        center_display(c, letter, 10, 24 + i as i32 * 38 / 5, 9, 8)
    }
}

pub(super) fn glyph_width(text: &str) -> i32 {
    text.chars()
        .filter_map(font::glyph)
        .map(|g| g.find('|').unwrap_or(3) as i32 + 1)
        .sum::<i32>()
        .saturating_sub(1)
        .max(0)
}

#[test]
fn bitmap_width_uses_variable_glyphs_and_excludes_trailing_spacing() {
    assert_eq!(glyph_width(""), 0);
    assert_eq!(glyph_width("00"), 7);
    assert!(glyph_width("COMMENTS") > glyph_width("LYRICS"));
}
